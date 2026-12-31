//! Being the shell without Explorer, for as long as a trial lasts.
//!
//! Before Explorer is asked to end, a file is written. As long as it exists, Explorer is ours to bring back: on exit,
//! by the guard process, or on the next start. Nothing is registered anywhere, so signing in again always starts it.
use crate::desk::{self, Look};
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
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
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
/// Wait for a process to end, and end it if it does not.
fn finish(p: HANDLE, patience: Duration) {
    unsafe {
        if WaitForSingleObject(p, patience.as_millis() as u32) != WAIT_OBJECT_0 {
            let _ = TerminateProcess(p, 1);
            WaitForSingleObject(p, 5000);
        }
        let _ = CloseHandle(p);
    }
}
fn nobody() -> bool {
    explorer_bars().is_empty() && unsafe { GetShellWindow() }.is_invalid()
}

/// Ask Explorer to end and take its place. Only call this once the guard is there. After an error call `bring_back`.
pub fn begin() -> std::result::Result<(), &'static str> {
    // What "Exit Explorer" posts, the hidden entry in the menu of the taskbar. Ended like this Windows does not start it again.
    const EXIT: u32 = WM_USER + 436;
    let Some(bar) = explorer_bars().first().copied() else { return Err("Explorer is not running") };
    // A request it cannot answer now would end it later, when nobody is there to bring it back.
    if unsafe { SendMessageTimeoutW(bar, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 2000, None) }.0 == 0 {
        return Err("Explorer does not respond");
    }
    // The picture first: Windows asks Explorer for it.
    let Some(show) = desktop() else { return Err("The desktop could not be prepared") };
    if std::fs::write(note(), "").is_err() {
        return Err("The data folder cannot be written to");
    }
    // Opened before it ends, or its number could belong to somebody else by then.
    let old = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, wins::pid(bar)) };
    if unsafe { PostMessageW(Some(bar), EXIT, WPARAM(0), LPARAM(0)) }.is_err() || !until(Duration::from_secs(10), nobody) {
        return Err("Explorer did not end");
    }
    // Without its taskbar it may stay on as a process, and the next Explorer hangs until that is gone.
    if let Ok(p) = old {
        finish(p, Duration::from_secs(3));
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
    // What was put away, and what did not let itself, because it is asking something.
    static AWAY: Mutex<(Vec<isize>, Vec<isize>)> = Mutex::new((vec![], vec![]));
    let mut state = AWAY.lock().unwrap();
    let open: Vec<isize> = wins::Lister::default().list().iter().filter(|w| !w.minimized && !state.1.contains(&w.hwnd)).map(|w| w.hwnd).collect();
    if open.is_empty() {
        let back = std::mem::take(&mut *state).0;
        // One after the other, from the lowest up, or they would end up in the order in which the programs answer.
        crate::util::thread("desktop", move || {
            for h in back.into_iter().rev().map(hwnd).filter(|h| unsafe { IsIconic(*h) }.as_bool()) {
                let _ = unsafe { ShowWindowAsync(h, SW_RESTORE) };
                until(Duration::from_millis(300), || !unsafe { IsIconic(h) }.as_bool());
            }
        });
    } else {
        open.iter().for_each(|h| wins::minimize(*h));
        *state = (open.clone(), vec![]);
        crate::util::thread("desktop", move || {
            let still = || open.iter().copied().filter(|h| !unsafe { IsIconic(hwnd(*h)) }.as_bool()).collect::<Vec<_>>();
            until(Duration::from_millis(600), || still().is_empty());
            let mut state = AWAY.lock().unwrap();
            if state.0 == open {
                state.1 = still();
            }
        });
    }
}

// The desktop: one window below all others with the wallpaper on it, and in it a see-through one with the icons. Programs
// for moving wallpapers know this from Explorer, and put theirs between the two.

struct Scene {
    /// Everything is relative to the corner of all screens together.
    at: (i32, i32),
    size: (i32, i32),
    parts: Vec<(i32, i32, Pixels)>,
    icons: Vec<desk::Item>,
    places: Vec<(i32, i32)>,
    /// How many lie below each other, on the main screen with this scale.
    rows: usize,
    scale: f32,
    hover: Option<usize>,
    chosen: Option<usize>,
    sheet: Option<Sheet>,
}
impl Scene {
    /// Put the icons where there is room, as far as the bar.
    fn place(&mut self) {
        if let Some(m) = monitors().iter().find(|m| m.primary) {
            let area = desk::area(m, self.at);
            (self.places, self.rows) = (desk::places(self.icons.len(), &area, m.scale), desk::rows(&area, m.scale));
        }
    }
    fn rect(&self, i: usize) -> RECT {
        let ((x, y), (w, h)) = (self.places[i], desk::cell(self.scale));
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        (0..self.places.len()).find(|i| unsafe { PtInRect(&self.rect(*i), POINT { x, y }) }.as_bool())
    }
    /// Draw all icons, or only this one, and hand them to Windows.
    fn show(&mut self, h: HWND, only: Option<usize>) {
        if self.sheet.as_ref().is_none_or(|s| s.size != self.size) {
            self.sheet = Sheet::new(self.size);
        }
        let Some(sheet) = &mut self.sheet else { return };
        // Not quite see-through: clicks would fall through what is.
        const EMPTY: [u8; 4] = [0, 0, 0, 1];
        let (width, points) = (self.size.0 as usize, sheet.points());
        if only.is_none() {
            points.fill(EMPTY);
        }
        for i in only.map_or(0..self.places.len(), |i| i..i + 1) {
            let look = match i {
                _ if self.chosen == Some(i) => Look::Chosen,
                _ if self.hover == Some(i) => Look::Hover,
                _ => Look::Rest,
            };
            let (p, (x, y)) = (desk::draw(&self.icons[i], look, self.scale), self.places[i]);
            for (n, row) in p.bgra.as_chunks::<4>().0.chunks(p.w as usize).enumerate() {
                let to = &mut points[(y as usize + n) * width + x as usize..][..row.len()];
                to.iter_mut().zip(row).for_each(|(to, p)| *to = if p[3] == 0 { EMPTY } else { *p });
            }
        }
        let size = SIZE { cx: self.size.0, cy: self.size.1 };
        let how = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let dirty = only.map(|i| self.rect(i));
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: self.sheet.as_ref().map_or(HDC::default(), |s| s.dc),
            pptSrc: &POINT::default(),
            pblend: &how,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(std::ptr::null(), |r| r),
            ..Default::default()
        };
        let _ = unsafe { UpdateLayeredWindowIndirect(h, &info) };
    }
}
/// What the icons are drawn on. Windows takes it from there.
struct Sheet {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *mut [u8; 4],
    size: (i32, i32),
}
impl Sheet {
    fn new(size: (i32, i32)) -> Option<Sheet> {
        unsafe {
            let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: size.0, biHeight: -size.1, biPlanes: 1, biBitCount: 32, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let dc = CreateCompatibleDC(None);
            SelectObject(dc, bitmap.into());
            Some(Sheet { dc, bitmap, bits: bits as _, size })
        }
    }
    fn points(&mut self) -> &mut [[u8; 4]] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.size.0 * self.size.1) as usize)
        }
    }
}
impl Drop for Sheet {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.bitmap.into());
        }
    }
}
/// Something was put on the desktop or taken away.
const CHANGED: u32 = WM_APP + 1;
thread_local!(static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) });

fn scene() -> Scene {
    let all = monitors();
    let (x, y) = (all.iter().map(|m| m.x).min().unwrap_or(0), all.iter().map(|m| m.y).min().unwrap_or(0));
    let (r, b) = (all.iter().map(|m| m.x + m.w).max().unwrap_or(1), all.iter().map(|m| m.y + m.h).max().unwrap_or(1));
    let part = |m: &Monitor| (m.x - x, m.y - y, wallpaper::pixels(&wallpaper::current(m.x + m.w / 2, m.y + m.h / 2), m.w as u32, m.h as u32));
    let scale = all.iter().find(|m| m.primary).map_or(1.0, |m| m.scale);
    let mut s = Scene { at: (x, y), size: (r - x, b - y), parts: all.iter().map(part).collect(), icons: desk::items(scale), places: vec![], rows: 1, scale, hover: None, chosen: None, sheet: None };
    s.place();
    s
}
fn paint(dc: HDC, s: &Scene) {
    for (x, y, p) in &s.parts {
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: p.w as i32, biHeight: -(p.h as i32), biPlanes: 1, biBitCount: 32, ..Default::default() };
        let info = BITMAPINFO { bmiHeader: head, ..Default::default() };
        unsafe { SetDIBitsToDevice(dc, *x, *y, p.w, p.h, 0, 0, 0, p.h, p.bgra.as_ptr() as _, &info, DIB_RGB_COLORS) };
    }
}

/// Another icon is pointed at or chosen: draw only what looks different now.
fn change(h: HWND, f: impl FnOnce(&mut Scene)) {
    SCENE.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        let was = (s.hover, s.chosen);
        f(s);
        let n = s.places.len();
        for (a, b) in [(was.0, s.hover), (was.1, s.chosen)] {
            for i in [a, b].into_iter().flatten().filter(|i| a != b && *i < n) {
                s.show(h, Some(i));
            }
        }
    });
}
fn show(h: HWND) {
    SCENE.with_borrow_mut(|s| s.iter_mut().for_each(|s| s.show(h, None)));
}
fn chosen() -> Option<desk::Item> {
    SCENE.with_borrow(|s| s.as_ref().and_then(|s| s.icons.get(s.chosen?).cloned()))
}

/// The name Explorer gives the window with its icons.
const VIEW: PCWSTR = w!("SHELLDLL_DefView");
fn view(h: HWND) -> Option<HWND> {
    unsafe { FindWindowExW(Some(h), None, VIEW, None) }.ok()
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
            // The keys belong to the icons.
            WM_SETFOCUS => {
                let _ = view(h).map(|v| SetFocus(Some(v)));
            }
            // Nothing tells when another program puts its wallpaper in here, on top of the icons.
            WM_TIMER => {
                if let Some(v) = view(h).filter(|v| GetTopWindow(Some(h)).ok() != Some(*v)) {
                    let _ = SetWindowPos(v, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
            WM_DISPLAYCHANGE => {
                let s = scene();
                let (at, size) = (s.at, s.size);
                SCENE.set(Some(s));
                let _ = SetWindowPos(h, Some(HWND_BOTTOM), at.0, at.1, size.0, size.1, SWP_NOACTIVATE);
                let _ = InvalidateRect(Some(h), None, false);
                if let Some(v) = view(h) {
                    let _ = SetWindowPos(v, Some(HWND_TOP), 0, 0, size.0, size.1, SWP_NOACTIVATE);
                    show(v);
                }
            }
            // The bar came, went or changed its height.
            WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => {
                SCENE.with_borrow_mut(|s| s.iter_mut().for_each(Scene::place));
                view(h).into_iter().for_each(show);
            }
            // Alt+F4 on the desktop.
            WM_CLOSE => {}
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}
unsafe extern "system" fn icons(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            CHANGED => {
                let scale = SCENE.with_borrow(|s| s.as_ref().map_or(1.0, |s| s.scale));
                let icons = desk::items(scale);
                SCENE.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        let kept = s.chosen.and_then(|i| s.icons.get(i)).and_then(|was| icons.iter().position(|i| i.path == was.path));
                        (s.icons, s.hover, s.chosen) = (icons, None, kept);
                        s.place();
                    }
                });
                show(h);
            }
            WM_MOUSEMOVE => {
                change(h, |s| s.hover = s.hit(point(l).0, point(l).1));
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            }
            WM_MOUSELEAVE => change(h, |s| s.hover = None),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => change(h, |s| s.chosen = s.hit(point(l).0, point(l).1)),
            WM_LBUTTONDBLCLK => chosen().iter().for_each(desk::open),
            WM_RBUTTONUP => {
                let mut p = POINT { x: point(l).0, y: point(l).1 };
                let _ = ClientToScreen(h, &mut p);
                let _ = desk::menu(h, chosen().map(|i| i.path).as_deref(), p.x, p.y);
            }
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_RETURN => chosen().iter().for_each(desk::open),
                k @ (VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT) => change(h, |s| s.chosen = desk::step(s.chosen, s.places.len(), s.rows, k)),
                VK_ESCAPE => change(h, |s| s.chosen = None),
                _ => {}
            },
            WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR => return desk::menu_message(m, w, l).unwrap_or_else(|| DefWindowProcW(h, m, w, l)),
            _ => return DefWindowProcW(h, m, w, l),
        }
        LRESULT(0)
    }
}
/// The see-through window for the icons, over all of this one.
fn add_view(h: HWND, hi: HINSTANCE, size: (i32, i32)) -> Option<HWND> {
    unsafe {
        let wc = WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(icons), hInstance: hi, lpszClassName: VIEW, hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() };
        RegisterClassW(&wc);
        let v = CreateWindowExW(WS_EX_LAYERED, VIEW, None, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS, 0, 0, size.0, size.1, Some(h), None, Some(hi), None).ok()?;
        show(v);
        SetTimer(Some(h), 1, 1000, None);
        Some(v)
    }
}

fn point(l: LPARAM) -> (i32, i32) {
    (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32)
}

/// Prepare the desktop. It appears when it is sent something, and answers whether Windows took it.
fn desktop() -> Option<Sender<Sender<bool>>> {
    let (ready, prepared) = channel();
    let (show, shown) = channel::<Sender<bool>>();
    crate::jump::apart(move || unsafe {
        // Files put on the clipboard from the menu need it.
        let _ = windows::Win32::System::Ole::OleInitialize(None);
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
        let Some(v) = add_view(h, hi.into(), size).filter(|_| set_shell_window(h)) else {
            let _ = DestroyWindow(h);
            return;
        };
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        let _ = answer.send(true);
        let at = crate::util::id(v);
        crate::apps::watch_dirs(
            desk::dirs(),
            std::sync::Arc::new(move |()| {
                let _ = PostMessageW(Some(hwnd(at)), CHANGED, WPARAM(0), LPARAM(0));
            }),
        );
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
    fn what_stays_on_is_ended() {
        for (seconds, ended_by_us) in [("1", false), ("60", true)] {
            let mut c = std::process::Command::new("ping").args(["-n", seconds, "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
            let p = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, c.id()) }.unwrap();
            finish(p, Duration::from_millis(1500));
            assert_eq!(c.try_wait().unwrap().unwrap().code(), Some(ended_by_us as i32));
        }
    }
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
    /// Never shown, so nothing but the messages sent here arrives.
    #[test]
    fn icons_can_be_chosen_with_mouse_and_keys() {
        std::thread::spawn(|| unsafe {
            let hi = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(icons), hInstance: hi.into(), lpszClassName: w!("LeisteDesk"), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("LeisteDesk"), None, WS_POPUP, 0, 0, 400, 400, None, None, Some(hi.into()), None).unwrap();
            let all: Vec<desk::Item> = ["a", "b"].map(desk::Item::plain).into();
            let (w, tall) = desk::cell(1.0);
            SCENE.set(Some(Scene { at: (0, 0), size: (400, 400), parts: vec![], icons: all, places: vec![(0, 0), (0, tall)], rows: 2, scale: 1.0, hover: None, chosen: None, sheet: None }));
            let send = |m, k: usize, x: i32, y: i32| {
                SendMessageW(h, m, Some(WPARAM(k)), Some(LPARAM((y << 16 | x) as isize)));
                SCENE.with_borrow(|s| s.as_ref().map(|s| (s.hover, s.chosen)).unwrap())
            };
            assert_eq!(send(WM_MOUSEMOVE, 0, 5, 5), (Some(0), None));
            assert_eq!(send(WM_LBUTTONDOWN, 0, 5, tall + 5), (Some(0), Some(1)));
            assert_eq!(send(WM_KEYDOWN, VK_UP.0 as usize, 0, 0).1, Some(0));
            assert_eq!(chosen().unwrap().path, "a");
            assert_eq!(send(WM_MOUSELEAVE, 0, 0, 0), (None, Some(0)));
            assert_eq!(send(WM_LBUTTONDOWN, 0, w + 5, 5).1, None);
        })
        .join()
        .unwrap();
    }
    /// Needs a screen, and a manifest that knows Windows 8, or a see-through window cannot lie in another one.
    #[test]
    #[ignore]
    fn icons_lie_over_a_foreign_wallpaper() {
        windows::core::link!("user32.dll" "system" fn PrintWindow(h: HWND, dc: HDC, flags: u32) -> BOOL);
        std::thread::spawn(|| unsafe {
            let hi = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: w!("LeisteBack"), ..Default::default() });
            let plain = Pixels { w: 200, h: 220, bgra: [200, 0, 0, 255].repeat(200 * 220) };
            let s = Scene {
                at: (0, 0),
                size: (200, 220),
                parts: vec![(0, 0, plain)],
                icons: vec![desk::Item::plain("a")],
                places: vec![(0, 0)],
                rows: 1,
                scale: 1.0,
                hover: None,
                chosen: Some(0),
                sheet: None,
            };
            SCENE.set(Some(s));
            // Below all windows for a moment. Windows paints nothing that lies beside the screens.
            let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("LeisteBack"), None, WS_POPUP, 0, 0, 200, 220, None, None, Some(hi.into()), None).unwrap();
            let v = add_view(h, hi.into(), (200, 220)).expect("a see-through child");
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let look = |what: &str| {
                for _ in 0..30 {
                    let mut m = MSG::default();
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let screen = GetDC(None);
                let (dc, b) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, 200, 220));
                let old = SelectObject(dc, b.into());
                assert!(PrintWindow(h, dc, 2).as_bool());
                let c = [(46, 30), (150, 180)].map(|(x, y)| GetPixel(dc, x, y).0.to_le_bytes());
                println!("{what}: glass {:?}, beside it {:?}", c[0], c[1]);
                SelectObject(dc, old);
                let _ = DeleteObject(b.into());
                let _ = DeleteDC(dc);
                ReleaseDC(None, screen);
                c
            };
            let [glass, beside] = look("own wallpaper");
            assert!(beside[2] > 190 && beside[0] < 5 && glass[0] > 40);
            // Another program puts a white one on top.
            let white = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS | WINDOW_STYLE(6), 0, 0, 200, 220, Some(h), None, None, None).unwrap();
            let _ = SetWindowPos(white, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            assert_ne!(GetTopWindow(Some(h)).unwrap(), v);
            SendMessageW(h, WM_TIMER, Some(WPARAM(1)), None);
            assert_eq!(GetTopWindow(Some(h)).unwrap(), v);
            let [_, beside] = look("foreign wallpaper");
            assert!(beside[..3].iter().all(|c| *c > 240));
            let _ = DestroyWindow(h);
        })
        .join()
        .unwrap();
    }
    #[test]
    fn every_screen_gets_its_picture() {
        let plain = |v: u8| Pixels { w: 4, h: 4, bgra: [v, v, v, 255].repeat(16) };
        let s = Scene { at: (0, -4), size: (4, 8), parts: vec![(0, 0, plain(50)), (0, 4, plain(200))], icons: vec![], places: vec![], rows: 1, scale: 1.0, hover: None, chosen: None, sheet: None };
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
