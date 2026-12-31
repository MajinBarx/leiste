//! Being the shell without Explorer, for as long as a trial lasts.
//!
//! Before Explorer is asked to end, a file is written. As long as it exists, Explorer is ours to bring back: on exit,
//! by the guard process, or on the next start. Nothing is registered anywhere, so signing in again always starts it.
use crate::image::Pixels;
use crate::taskbar::explorer_bars;
use crate::util::{data_dir, hwnd, monitors, Monitor};
use crate::{wallpaper, wins};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

static ON: AtomicBool = AtomicBool::new(false);

/// Whether this process is the shell.
pub fn on() -> bool {
    ON.load(SeqCst)
}
fn note() -> PathBuf {
    data_dir().join("explorer.txt")
}
fn until(time: Duration, done: impl Fn() -> bool) -> bool {
    let since = Instant::now();
    while !done() {
        if since.elapsed() > time {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}
fn nobody() -> bool {
    explorer_bars().is_empty() && unsafe { GetShellWindow() }.is_invalid()
}

/// Ask Explorer to end and take its place. Only call this once the guard is there. After an error call `bring_back`.
pub fn begin() -> std::result::Result<(), &'static str> {
    // What "Exit Explorer" posts, the hidden entry in the menu of the taskbar. Ended like this Windows does not start it again.
    const EXIT: u32 = WM_USER + 436;
    let Some(bar) = explorer_bars().first().copied() else { return Err("Explorer is not running") };
    // The picture first: Windows asks Explorer for it.
    let Some(show) = desktop() else { return Err("The desktop could not be prepared") };
    if std::fs::write(note(), "").is_err() {
        return Err("The data folder cannot be written to");
    }
    if unsafe { PostMessageW(Some(bar), EXIT, WPARAM(0), LPARAM(0)) }.is_err() || !until(Duration::from_secs(10), nobody) {
        return Err("Explorer did not end");
    }
    std::thread::sleep(Duration::from_millis(1500));
    if !nobody() {
        return Err("Windows started Explorer again");
    }
    let (tx, rx) = channel();
    if show.send(tx).is_err() || rx.recv_timeout(Duration::from_secs(5)) != Ok(true) {
        return Err("Windows did not accept another desktop");
    }
    unsafe {
        // Explorer sets this too: minimised windows vanish, and Windows reports what happens to windows.
        let mut m = MINIMIZEDMETRICS { cbSize: size_of::<MINIMIZEDMETRICS>() as u32, ..Default::default() };
        if SystemParametersInfoW(SPI_GETMINIMIZEDMETRICS, m.cbSize, Some(&mut m as *mut _ as _), Default::default()).is_ok() {
            m.iArrange = MINIMIZEDMETRICS_ARRANGE(ARW_HIDE);
            let _ = SystemParametersInfoW(SPI_SETMINIMIZEDMETRICS, m.cbSize, Some(&mut m as *mut _ as _), Default::default());
        }
    }
    ON.store(true, SeqCst);
    Ok(())
}

/// See to it that Explorer comes back, if it is ours to bring back. Not from the process that has the desktop: as long
/// as there is one, Explorer would only open a folder.
pub fn bring_back() {
    unsafe {
        if !note().exists() || GetSystemMetrics(SM_SHUTTINGDOWN) != 0 {
            return;
        }
        // Another copy may be doing the same. A second Explorer would open a folder.
        let Ok(turn) = CreateMutexW(None, false, w!("Local\\LeisteExplorer")) else { return };
        WaitForSingleObject(turn, 45_000);
        let back = || !explorer_bars().is_empty();
        // Windows starts it by itself when the process with the desktop ends, and after somebody has signed in.
        let mut there = !note().exists() || until(Duration::from_secs(4), back);
        for _ in 0..3 {
            if there {
                break;
            }
            if GetShellWindow().is_invalid() {
                let mut c = std::process::Command::new(explorer());
                // Every program it starts would inherit these.
                std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("SMOOTH_")).for_each(|(k, _)| {
                    c.env_remove(k);
                });
                let _ = c.spawn();
            }
            there = until(Duration::from_secs(12), back);
        }
        if there {
            let _ = std::fs::remove_file(note());
        }
        let _ = ReleaseMutex(turn);
        let _ = CloseHandle(turn);
    }
}
fn explorer() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into())).join("explorer.exe")
}

/// How far windows may go: up to the bar, or everywhere with a height of 0. Otherwise Explorer sees to that.
pub fn set_work_area(m: &Monitor, top: bool, height: i32) {
    let r = work_rect(m, top, height);
    if crate::taskbar::work_area(m.id) != Some((r.left, r.top, r.right, r.bottom)) {
        crate::util::thread("work area", move || unsafe {
            let mut r = r;
            let _ = SystemParametersInfoW(SPI_SETWORKAREA, 0, Some(&mut r as *mut _ as _), SPIF_SENDCHANGE);
        });
    }
}
fn work_rect(m: &Monitor, top: bool, height: i32) -> RECT {
    let h = height.max(0);
    let (above, below) = if top { (h, 0) } else { (0, h) };
    RECT { left: m.x, top: m.y + above, right: m.x + m.w, bottom: m.y + m.h - below }
}

/// Put all windows away, or bring back those that were put away.
pub fn toggle_desktop() {
    static AWAY: Mutex<Vec<isize>> = Mutex::new(vec![]);
    let mut away = AWAY.lock().unwrap();
    let open: Vec<isize> = wins::Lister::default().list().iter().filter(|w| !w.minimized).map(|w| w.hwnd).collect();
    if open.is_empty() {
        let back = std::mem::take(&mut *away);
        // One after the other, from the lowest up, or they would end up in the order in which the programs answer.
        crate::util::thread("desktop", move || {
            for h in back.into_iter().rev().map(hwnd).filter(|h| unsafe { IsIconic(*h) }.as_bool()) {
                let _ = unsafe { ShowWindowAsync(h, SW_RESTORE) };
                until(Duration::from_millis(300), || !unsafe { IsIconic(h) }.as_bool());
            }
        });
    } else {
        open.iter().for_each(|h| wins::minimize(*h));
        *away = open;
    }
}

// The desktop: one window below all others with the wallpaper on it.

struct Scene {
    /// Everything is relative to the corner of all screens together.
    at: (i32, i32),
    size: (i32, i32),
    parts: Vec<(i32, i32, Pixels)>,
}
thread_local!(static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) });

fn scene() -> Scene {
    let all = monitors();
    let (x, y) = (all.iter().map(|m| m.x).min().unwrap_or(0), all.iter().map(|m| m.y).min().unwrap_or(0));
    let (r, b) = (all.iter().map(|m| m.x + m.w).max().unwrap_or(1), all.iter().map(|m| m.y + m.h).max().unwrap_or(1));
    let part = |m: &Monitor| (m.x - x, m.y - y, wallpaper::pixels(&wallpaper::current(m.x + m.w / 2, m.y + m.h / 2), m.w as u32, m.h as u32));
    Scene { at: (x, y), size: (r - x, b - y), parts: all.iter().map(part).collect() }
}
fn paint(dc: HDC, s: &Scene) {
    for (x, y, p) in &s.parts {
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w as i32, biHeight: -(p.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        unsafe { SetDIBitsToDevice(dc, *x, *y, p.w, p.h, 0, 0, 0, p.h, p.bgra.as_ptr() as _, &info, DIB_RGB_COLORS) };
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut p);
                SCENE.with_borrow(|s| s.iter().for_each(|s| paint(dc, s)));
                let _ = EndPaint(h, &p);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_WINDOWPOSCHANGING => {
                let p = &mut *(l.0 as *mut WINDOWPOS);
                p.hwndInsertAfter = HWND_BOTTOM;
                p.flags &= !SWP_NOZORDER;
            }
            WM_DISPLAYCHANGE => {
                let s = scene();
                let (at, size) = (s.at, s.size);
                SCENE.set(Some(s));
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), at.0, at.1, size.0, size.1, SWP_NOACTIVATE);
                let _ = InvalidateRect(Some(h), None, false);
            }
            // Alt+F4 on the desktop.
            WM_CLOSE => {}
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}

/// Prepare the desktop. It appears when it is sent something, and answers whether Windows took it.
fn desktop() -> Option<Sender<Sender<bool>>> {
    let (ready, prepared) = channel();
    let (show, shown) = channel::<Sender<bool>>();
    crate::util::thread("desktop", move || unsafe {
        wallpaper::keep();
        let s = scene();
        let (at, size) = (s.at, s.size);
        SCENE.set(Some(s));
        let Ok(hi) = GetModuleHandleW(None) else { return };
        // The name Explorer gives its own, which many programs know to be the desktop.
        const CLASS: PCWSTR = w!("Progman");
        let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
        let _ = ready.send(());
        let Ok(answer) = shown.recv() else { return };
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Program Manager"), WS_POPUP, at.0, at.1, size.0, size.1, None, None, Some(hi.into()), None) else { return };
        if !set_shell_window(h) {
            let _ = DestroyWindow(h);
            return;
        }
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let _ = answer.send(true);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    });
    prepared.recv_timeout(Duration::from_secs(15)).ok().map(|_| show)
}
/// Tell Windows who the shell is: then a folder that is opened does not start all of Explorer. And who keeps the list of
/// windows: only then do minimised windows vanish instead of lying at the edge of the screen. Neither is documented.
fn set_shell_window(h: HWND) -> bool {
    type Set = unsafe extern "system" fn(HWND) -> BOOL;
    unsafe {
        let Ok(user) = GetModuleHandleW(w!("user32.dll")) else { return false };
        let set = |name| GetProcAddress(user, name).is_some_and(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Set>(f)(h).as_bool());
        set(s!("SetTaskmanWindow")) && set(s!("SetShellWindow")) && GetShellWindow() == h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_end_at_the_bar() {
        let m = Monitor { id: 1, name: String::new(), x: 0, y: -1440, w: 2560, h: 1440, scale: 1.0, primary: false };
        let area = |top, h| {
            let r = work_rect(&m, top, h);
            (r.left, r.top, r.right, r.bottom)
        };
        assert_eq!(area(false, 60), (0, -1440, 2560, -60));
        assert_eq!(area(true, 60), (0, -1380, 2560, 0));
        assert_eq!(area(false, 0), (0, -1440, 2560, 0));
    }
    /// On a desktop of its own, which nobody sees and which has no Explorer.
    #[test]
    fn minimised_windows_vanish() {
        use windows::Win32::System::StationsAndDesktops::*;
        std::thread::spawn(|| unsafe {
            let d = CreateDesktopW(w!("LeisteTest"), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            let window = |ex, style| CreateWindowExW(ex, w!("STATIC"), w!("Leiste test"), style, 50, 50, 400, 300, None, None, None, None).unwrap();
            assert!(set_shell_window(window(WS_EX_TOOLWINDOW, WS_POPUP)));
            let h = window(WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW | WS_VISIBLE);
            let _ = ShowWindow(h, SW_MINIMIZE);
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).unwrap();
            assert_eq!((r.left, r.top), (-32000, -32000));
        })
        .join()
        .unwrap();
    }
    #[test]
    fn every_screen_gets_its_picture() {
        let plain = |v: u8| Pixels { w: 4, h: 4, bgra: [v, v, v, 255].repeat(16) };
        let s = Scene { at: (0, -4), size: (4, 8), parts: vec![(0, 0, plain(50)), (0, 4, plain(200))] };
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let b = CreateCompatibleBitmap(screen, 4, 8);
            let old = SelectObject(dc, b.into());
            paint(dc, &s);
            assert_eq!((GetPixel(dc, 1, 1).0, GetPixel(dc, 1, 6).0), (0x32_3232, 0xc8_c8c8));
            SelectObject(dc, old);
            let _ = DeleteObject(b.into());
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
        }
    }
}
