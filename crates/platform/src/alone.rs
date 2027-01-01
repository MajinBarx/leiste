//! Being the shell without Explorer, for as long as a trial lasts.
//!
//! Before Explorer is asked to end, a file is written. As long as it exists, Explorer is ours to bring back: on exit,
//! by the guard process, or on the next start. Nothing is registered for that, so signing in again starts it.
use crate::desk::{self, Look};
use crate::image::Pixels;
use crate::taskbar::explorer_bars;
use crate::util::{data_dir, hwnd, monitors, Monitor};
use crate::{drag, rename, wallpaper, wins};
use smooth_core::store;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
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
/// The part of Windows that Store apps and the settings need when there is no Explorer, if it is the shell window's owner.
fn host() -> Option<u32> {
    let pid = wins::pid(unsafe { GetShellWindow() });
    crate::util::process_path(pid).filter(|p| is_host(p)).map(|_| pid)
}
fn is_host(path: &str) -> bool {
    path.to_lowercase().ends_with("\\system32\\shellappruntime.exe")
}
/// It has to be there before our desktop, as it wants the shell window for itself. Without it only those apps are missing.
/// `lost`: it has ended. Windows then starts Explorer, which only opens a folder as long as we are there.
fn start_host(lost: impl FnOnce() + Send + 'static) {
    let Ok(mut c) = plain(windows_dir().join("System32\\ShellAppRuntime.exe")).spawn() else { return };
    if !until(Duration::from_secs(5), || host() == Some(c.id())) {
        let _ = c.kill();
        let _ = c.wait();
        return;
    }
    crate::util::thread("host", move || {
        let _ = c.wait();
        lost();
    });
}
/// As long as it has the shell window, Explorer would only open a folder.
fn end_host() {
    if let Some(p) = host().and_then(|pid| unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) }.ok()) {
        finish(p, Duration::ZERO);
    }
}
/// Whether nobody at all is the shell.
pub fn nobody() -> bool {
    explorer_bars().is_empty() && unsafe { GetShellWindow() }.is_invalid()
}
/// The same, also when a copy of ours has died and its host still has the shell window.
pub fn deserted() -> bool {
    nobody() || explorer_bars().is_empty() && host().is_some_and(|h| !wins::started_by(h).is_some_and(|p| wins::is_ours(&p)))
}

/// Ask Explorer to end and take its place. Only call this once the guard is there. After an error call `bring_back`.
/// `lost` is called if the trial has to end early.
pub fn begin(lost: impl FnOnce() + Send + 'static) -> std::result::Result<(), &'static str> {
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
    become_shell(show, lost)
}
/// Be the shell when there is no Explorer yet, right after signing in. What an earlier copy has left behind is replaced.
pub fn take(lost: impl FnOnce() + Send + 'static) -> std::result::Result<(), &'static str> {
    // It would make the next usual copy look for an Explorer that is not wanted.
    let _ = std::fs::remove_file(note());
    end_host();
    if !until(Duration::from_secs(3), nobody) {
        return Err("Explorer is running");
    }
    let Some(show) = desktop() else { return Err("The desktop could not be prepared") };
    become_shell(show, lost)
}
fn become_shell(show: Sender<Sender<bool>>, lost: impl FnOnce() + Send + 'static) -> std::result::Result<(), &'static str> {
    start_host(lost);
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
    if note().exists() {
        fetch(|| note().exists());
    }
}
/// Bring Explorer back although nobody has written down that it is missing. The same rule applies.
pub fn fetch_explorer() {
    fetch(|| true);
}
fn fetch(missing: impl Fn() -> bool) {
    unsafe {
        if GetSystemMetrics(SM_SHUTTINGDOWN) != 0 {
            return;
        }
        // Another copy may be doing the same. A second Explorer would open a folder.
        let Ok(turn) = CreateMutexW(None, false, w!("Local\\LeisteExplorer")) else { return };
        WaitForSingleObject(turn, 45_000);
        let back = || !explorer_bars().is_empty();
        end_host();
        // Windows starts it by itself when the process with the desktop ends, and after somebody has signed in.
        let mut there = !missing() || until(Duration::from_secs(4), back);
        for _ in 0..3 {
            if there {
                break;
            }
            end_host();
            if GetShellWindow().is_invalid() {
                let _ = plain(windows_dir().join("explorer.exe")).spawn();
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
fn windows_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into()))
}
/// Without our own variables, which every program it starts would inherit.
fn plain(exe: PathBuf) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    std::env::vars_os().filter(|(k, _)| k.to_string_lossy().starts_with("SMOOTH_")).for_each(|(k, _)| {
        c.env_remove(k);
    });
    c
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
    places: Vec<desk::Place>,
    grid: desk::Grid,
    /// Where each was, once somebody has moved one.
    saved: HashMap<String, desk::Place>,
    scale: f32,
    hover: Option<usize>,
    chosen: BTreeSet<usize>,
    /// Where the keys go on from.
    last: Option<usize>,
    press: Option<Press>,
    sheet: Option<Sheet>,
}
/// The left button is held down.
#[derive(Clone)]
struct Press {
    from: (i32, i32),
    to: (i32, i32),
    on: Option<usize>,
    /// What was chosen, and stays that way while a frame is drawn around more.
    before: BTreeSet<usize>,
    /// Without Ctrl and Shift.
    plain: bool,
    moving: bool,
}
impl Scene {
    /// Put the icons where they belong, as far as the bar.
    fn place(&mut self) {
        if let Some(m) = monitors().iter().find(|m| m.primary) {
            self.grid = desk::Grid::new(&desk::area(m, self.at), m.scale);
        }
        self.places = self.grid.fill(&self.icons.iter().map(|i| self.saved.get(&i.path).copied()).collect::<Vec<_>>());
    }
    /// From now on all of them stay where they are.
    fn keep(&mut self) {
        self.saved = self.icons.iter().map(|i| i.path.clone()).zip(self.places.iter().copied()).collect();
    }
    fn rect(&self, i: usize) -> RECT {
        let mut r = self.grid.rect(self.places[i]);
        if let Some(p) = self.press.as_ref().filter(|p| p.moving && p.on.is_some() && self.chosen.contains(&i)) {
            let _ = unsafe { OffsetRect(&mut r, p.to.0 - p.from.0, p.to.1 - p.from.1) };
        }
        r
    }
    fn hit(&self, at: (i32, i32)) -> Option<usize> {
        (0..self.places.len()).find(|i| unsafe { PtInRect(&self.rect(*i), POINT { x: at.0, y: at.1 }) }.as_bool())
    }
    fn dragged(&self) -> bool {
        self.press.as_ref().is_some_and(|p| p.moving && p.on.is_some())
    }
    /// The frame drawn around icons.
    fn frame(&self) -> Option<RECT> {
        let p = self.press.as_ref().filter(|p| p.moving && p.on.is_none())?;
        Some(RECT { left: p.from.0.min(p.to.0), top: p.from.1.min(p.to.1), right: p.from.0.max(p.to.0) + 1, bottom: p.from.1.max(p.to.1) + 1 })
    }
    fn only(&mut self, i: Option<usize>) {
        (self.chosen, self.last) = (i.into_iter().collect(), i);
    }
    fn down(&mut self, at: (i32, i32), left: bool, ctrl: bool, shift: bool) {
        let (on, before) = (self.hit(at), self.chosen.clone());
        match (on, self.last) {
            (Some(i), Some(last)) if left && shift => {
                let ((a, b), (c, d)) = (self.places[last], self.places[i]);
                self.chosen = (0..self.places.len()).filter(|n| (a.min(c)..=a.max(c)).contains(&self.places[*n].0) && (b.min(d)..=b.max(d)).contains(&self.places[*n].1)).collect();
            }
            (Some(i), _) if left && ctrl => {
                if !self.chosen.remove(&i) {
                    self.chosen.insert(i);
                }
                self.last = on;
            }
            // Several can be dragged by any of them.
            (Some(i), _) if self.chosen.contains(&i) => self.last = on,
            (None, _) if left && ctrl => {}
            _ => self.only(on),
        }
        if left {
            self.press = Some(Press { from: at, to: at, on, before: if ctrl { before } else { BTreeSet::new() }, plain: !ctrl && !shift, moving: false });
        }
    }
    fn moved(&mut self, at: (i32, i32)) {
        const FAR: i32 = 5;
        let Some(p) = &mut self.press else {
            self.hover = self.hit(at);
            return;
        };
        p.to = at;
        p.moving |= (at.0 - p.from.0).abs().max((at.1 - p.from.1).abs()) >= FAR;
        if p.moving {
            self.hover = None;
        }
        if let Some(f) = self.frame() {
            let inside = |i: &usize| unsafe { IntersectRect(&mut RECT::default(), &self.rect(*i), &f) }.as_bool();
            let before = self.press.iter().flat_map(|p| p.before.iter().copied());
            self.chosen = (0..self.places.len()).filter(inside).chain(before).collect();
        }
    }
    /// `true` if icons lie somewhere else now.
    fn up(&mut self) -> bool {
        let Some(p) = self.press.take() else { return false };
        match p.on {
            Some(_) if p.moving => {
                let places = self.grid.dragged(&self.places, &self.chosen, (p.to.0 - p.from.0, p.to.1 - p.from.1));
                let other = places != self.places;
                self.places = places;
                if other {
                    self.keep();
                }
                return other;
            }
            Some(i) if p.plain => self.only(Some(i)),
            _ => {}
        }
        false
    }
    /// What can be seen, and where. The last one is whether it is being dragged, and pale.
    fn seen(&self) -> Vec<(RECT, Look, bool)> {
        let look = |i: usize| match i {
            _ if self.chosen.contains(&i) => Look::Chosen,
            _ if self.hover == Some(i) => Look::Hover,
            _ => Look::Rest,
        };
        (0..self.places.len()).map(|i| (self.rect(i), look(i), self.dragged() && self.chosen.contains(&i))).collect()
    }
    /// Draw everything, or only what lies in here, and hand it to Windows.
    fn show(&mut self, h: HWND, only: Option<RECT>) {
        if self.sheet.as_ref().is_none_or(|s| s.size != self.size) {
            self.sheet = Sheet::new(self.size);
        }
        let (seen, frame) = (self.seen(), self.frame());
        let Some(sheet) = &mut self.sheet else { return };
        let mut part = RECT { left: 0, top: 0, right: self.size.0, bottom: self.size.1 };
        if only.is_some_and(|r| !unsafe { IntersectRect(&mut part, &RECT { ..part }, &r) }.as_bool()) {
            return;
        }
        // Not quite see-through: clicks would fall through what is.
        const EMPTY: [u8; 4] = [0, 0, 0, 1];
        let (width, points) = (self.size.0 as usize, sheet.points());
        for row in points.chunks_mut(width).take(part.bottom as usize).skip(part.top as usize) {
            row[part.left as usize..part.right as usize].fill(EMPTY);
        }
        let mut put = |r: &RECT, colour: &dyn Fn(i32, i32) -> [u8; 4]| {
            for y in r.top.max(part.top)..r.bottom.min(part.bottom) {
                for x in r.left.max(part.left)..r.right.min(part.right) {
                    let (p, to) = (colour(x - r.left, y - r.top), &mut points[y as usize * width + x as usize]);
                    (0..4).for_each(|c| to[c] = p[c] + (to[c] as u32 * (255 - p[3] as u32)).div_ceil(255) as u8);
                }
            }
        };
        // What is chosen may be dragged over the others.
        for (i, (r, look, pale)) in seen.iter().enumerate().filter(|s| s.1 .1 != Look::Chosen).chain(seen.iter().enumerate().filter(|s| s.1 .1 == Look::Chosen)) {
            if unsafe { IntersectRect(&mut RECT::default(), r, &part) }.as_bool() {
                let p = desk::draw(&self.icons[i], *look, self.scale);
                let (points, w) = (p.bgra.as_chunks::<4>().0, p.w as usize);
                // What lies below can be seen through what is dragged.
                let part = if *pale { 7 } else { 10 };
                put(r, &|x, y| points[y as usize * w + x as usize].map(|c| (c as u32 * part / 10) as u8));
            }
        }
        if let Some(r) = frame {
            let (w, h) = (r.right - r.left - 1, r.bottom - r.top - 1);
            put(&r, &|x, y| [if x == 0 || y == 0 || x == w || y == h { 130 } else { 34 }; 4]);
        }
        let size = SIZE { cx: self.size.0, cy: self.size.1 };
        let how = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: sheet.dc,
            pptSrc: &POINT::default(),
            pblend: &how,
            dwFlags: ULW_ALPHA,
            prcDirty: &part,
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
/// Somebody has typed a new name.
const RENAME: u32 = WM_APP + 2;
thread_local!(static SCENE: RefCell<Option<Scene>> = const { RefCell::new(None) });

fn places_file() -> PathBuf {
    data_dir().join("desk.json")
}
/// The wallpaper of each screen, seen from the corner of all.
fn pictures(at: (i32, i32)) -> Vec<(i32, i32, Pixels)> {
    let part = |m: &Monitor| (m.x - at.0, m.y - at.1, wallpaper::pixels(&wallpaper::current(m.x + m.w / 2, m.y + m.h / 2), m.w as u32, m.h as u32));
    monitors().iter().map(part).collect()
}
fn scene() -> Scene {
    let all = monitors();
    let (x, y) = (all.iter().map(|m| m.x).min().unwrap_or(0), all.iter().map(|m| m.y).min().unwrap_or(0));
    let (r, b) = (all.iter().map(|m| m.x + m.w).max().unwrap_or(1), all.iter().map(|m| m.y + m.h).max().unwrap_or(1));
    let scale = all.iter().find(|m| m.primary).map_or(1.0, |m| m.scale);
    let mut s = Scene {
        at: (x, y),
        size: (r - x, b - y),
        parts: pictures((x, y)),
        icons: desk::items(scale),
        places: vec![],
        grid: Default::default(),
        saved: store::load(&places_file()),
        scale,
        hover: None,
        chosen: BTreeSet::new(),
        last: None,
        press: None,
        sheet: None,
    };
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

/// Something looks different after this: draw only that.
fn change<T: Default>(h: HWND, f: impl FnOnce(&mut Scene) -> T) -> T {
    SCENE.with_borrow_mut(|s| {
        let Some(s) = s else { return T::default() };
        let was = (s.seen(), s.frame());
        let out = f(s);
        let now = (s.seen(), s.frame());
        let mut all = RECT::default();
        let icons = was.0.iter().zip(&now.0).filter(|(a, b)| a != b).flat_map(|(a, b)| [a.0, b.0]);
        for r in icons.chain([was.1, now.1].into_iter().flatten().filter(|_| was.1 != now.1)) {
            let _ = unsafe { UnionRect(&mut all, &RECT { ..all }, &r) };
        }
        if all != RECT::default() {
            s.show(h, Some(all));
        }
        out
    })
}
fn show(h: HWND) {
    SCENE.with_borrow_mut(|s| s.iter_mut().for_each(|s| s.show(h, None)));
}
fn chosen() -> Vec<desk::Item> {
    SCENE.with_borrow(|s| s.iter().flat_map(|s| s.chosen.iter().filter_map(|i| s.icons.get(*i).cloned())).collect())
}
fn paths() -> Vec<String> {
    chosen().into_iter().map(|i| i.path).collect()
}
fn save(places: &HashMap<String, desk::Place>) {
    let _ = store::save(&places_file(), places);
}
/// The icons stay where they were dragged.
pub(crate) fn drop_icons(h: HWND) {
    if change(h, Scene::up) {
        SCENE.with_borrow(|s| s.iter().for_each(|s| save(&s.saved)));
    }
}
/// Something is dragged over the desktop. Which icon lies under it?
pub(crate) fn drag_over(h: HWND, at: (i32, i32)) -> Option<(usize, String)> {
    let own = drag::own();
    if own {
        change(h, |s| s.moved(at));
    }
    SCENE.with_borrow(|s| {
        let s = s.as_ref()?;
        let i = (0..s.places.len()).find(|i| !(own && s.chosen.contains(i)) && unsafe { PtInRect(&s.rect(*i), POINT { x: at.0, y: at.1 }) }.as_bool())?;
        Some((i, s.icons[i].path.clone()))
    })
}
/// This icon would take it.
pub(crate) fn mark(h: HWND, i: Option<usize>) {
    change(h, |s| s.hover = i);
}
/// It has left the desktop: our own icons lie where they were.
pub(crate) fn drag_away(h: HWND) {
    change(h, |s| s.press.iter_mut().for_each(|p| p.to = p.from));
}

/// Let somebody type a new name where the old one stands.
fn ask_name(h: HWND) {
    let Some((path, r, scale)) = SCENE.with_borrow(|s| {
        let s = s.as_ref()?;
        let i = *s.chosen.first().filter(|_| s.chosen.len() == 1)?;
        Some((s.icons[i].path.clone(), desk::name_rect(&s.rect(i), s.scale), s.scale)).filter(|a| a.0 != desk::BIN)
    }) else {
        return;
    };
    let mut p = POINT { x: r.left, y: r.top };
    let _ = unsafe { ClientToScreen(h, &mut p) };
    let _ = rename::ask(&path, RECT { left: p.x, top: p.y, right: p.x + r.right - r.left, bottom: p.y + r.bottom - r.top }, scale, h, RENAME);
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
            WM_CTLCOLOREDIT => return rename::colours(w, true),
            // The bar came, went or changed its height.
            WM_SETTINGCHANGE if w.0 == SPI_SETWORKAREA.0 as usize => {
                SCENE.with_borrow_mut(|s| s.iter_mut().for_each(Scene::place));
                view(h).into_iter().for_each(show);
            }
            WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER.0 as usize => {
                SCENE.with_borrow_mut(|s| s.iter_mut().for_each(|s| s.parts = pictures(s.at)));
                let _ = InvalidateRect(Some(h), None, false);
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
                        let find = |i: &usize| s.icons.get(*i).and_then(|was| icons.iter().position(|i| i.path == was.path));
                        (s.chosen, s.last) = (s.chosen.iter().filter_map(find).collect(), s.last.as_ref().and_then(find));
                        (s.icons, s.hover, s.press) = (icons, None, None);
                        s.place();
                    }
                });
                show(h);
            }
            RENAME => {
                let Some((path, name)) = rename::answer() else { return LRESULT(0) };
                let to = std::path::Path::new(&path).with_file_name(&name).to_string_lossy().into_owned();
                // It stays where it is, whatever its name.
                SCENE.with_borrow_mut(|s| {
                    if let Some(s) = s {
                        s.keep();
                        if let Some(p) = s.saved.get(&path).copied() {
                            s.saved.insert(to.clone(), p);
                        }
                        save(&s.saved);
                    }
                });
                if rename::rename(h, &path, &name).is_ok() {
                    SCENE.with_borrow_mut(|s| s.iter_mut().flat_map(|s| &mut s.icons).filter(|i| i.path == path).for_each(|i| i.path = to.clone()));
                }
                SendMessageW(h, CHANGED, None, None);
            }
            WM_MOUSEMOVE => {
                let dragged = change(h, |s| {
                    s.moved(point(l));
                    s.dragged()
                });
                // From here on Windows has the mouse. Without the button, or if it does not want to, they are only moved about.
                if dragged && !drag::own() && GetKeyState(VK_LBUTTON.0 as i32) < 0 && drag::start(h, &paths()).is_ok() {
                    change(h, |s| s.press = None);
                }
                let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
            }
            WM_MOUSELEAVE => change(h, |s| s.hover = None),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                const SHIFT: usize = 4;
                const CTRL: usize = 8;
                if m == WM_LBUTTONDOWN {
                    SetCapture(h);
                }
                change(h, |s| s.down(point(l), m == WM_LBUTTONDOWN, w.0 & CTRL != 0, w.0 & SHIFT != 0));
            }
            WM_LBUTTONUP => {
                drop_icons(h);
                let _ = ReleaseCapture();
            }
            // Something else has taken the mouse: nothing was dragged.
            WM_CAPTURECHANGED if !drag::own() => change(h, |s| s.press = None),
            WM_LBUTTONDBLCLK => chosen().iter().for_each(desk::open),
            WM_RBUTTONUP => {
                let mut p = POINT { x: point(l).0, y: point(l).1 };
                let _ = ClientToScreen(h, &mut p);
                if desk::menu(h, &paths(), p.x, p.y).unwrap_or(false) {
                    ask_name(h);
                }
            }
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_RETURN => chosen().iter().for_each(desk::open),
                k @ (VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT) => change(h, |s| s.only(desk::step(s.last, &s.places, k))),
                VK_ESCAPE => change(h, |s| {
                    if s.press.take().is_none() {
                        s.only(None);
                    }
                }),
                VK_F2 => ask_name(h),
                VK_DELETE => {
                    let _ = desk::command(h, &paths(), s!("delete"), crate::util::pressed(VK_SHIFT));
                }
                k @ (VK_C | VK_X | VK_V) if crate::util::pressed(VK_CONTROL) => {
                    let _ = match k {
                        VK_C => desk::command(h, &paths(), s!("copy"), false),
                        VK_X => desk::command(h, &paths(), s!("cut"), false),
                        _ => desk::paste(h),
                    };
                }
                VK_A if crate::util::pressed(VK_CONTROL) => change(h, |s| s.chosen = (0..s.places.len()).collect()),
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
        drag::accept(v);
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
        let Some(v) = add_view(h, hi.into(), size).filter(|_| set_shell_window(h) || host().is_some()) else {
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
            let _ = TranslateMessage(&m);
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

/// Icons for these files, and where the middle of each lies.
#[cfg(test)]
pub(crate) fn test_icons(paths: &[&str]) -> Vec<(i32, i32)> {
    let s = tests::test_scene(paths, (400, 400));
    let at = (0..paths.len()).map(|i| (s.rect(i).left + 46, s.rect(i).top + 52)).collect();
    SCENE.set(Some(s));
    at
}
#[cfg(test)]
pub(crate) fn test_press(h: HWND, at: (i32, i32)) {
    change(h, |s| s.down(at, true, false, false));
}
/// What is marked, and how far the icons have been dragged.
#[cfg(test)]
pub(crate) fn test_state() -> (Option<usize>, (i32, i32)) {
    SCENE.with_borrow(|s| s.as_ref().map(|s| (s.hover, s.press.as_ref().map_or((0, 0), |p| (p.to.0 - p.from.0, p.to.1 - p.from.1))))).unwrap()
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
    fn only_the_one_of_windows_is_the_host() {
        assert!(is_host(r"C:\WINDOWS\System32\ShellAppRuntime.exe"));
        assert!(!is_host(r"C:\Windows\explorer.exe") && !is_host(r"C:\Temp\ShellAppRuntime.exe"));
    }
    #[test]
    fn a_living_copy_of_ours_is_known_by_its_host() {
        let mut c = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let by = wins::started_by(c.id());
        let _ = c.kill();
        let _ = c.wait();
        assert_eq!(by, crate::util::process_path(std::process::id()));
        assert!(wins::is_ours(r"C:\X\Lasur.exe") && wins::is_ours(r"C:\X\leiste.old2.exe") && wins::is_ours(r"C:\X\lasur.old.exe"));
        assert!(!wins::is_ours(r"C:\Lasur\explorer.exe") && !wins::is_ours(r"C:\X\leistengrafik.exe"));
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
            let window = |ex, style| CreateWindowExW(ex, w!("STATIC"), w!("Lasur test"), style, 50, 50, 400, 300, None, None, None, None).unwrap();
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
    pub(super) fn test_scene(names: &[&str], size: (i32, i32)) -> Scene {
        let icons: Vec<_> = names.iter().map(|n| desk::Item::plain(n)).collect();
        let grid = desk::Grid::new(&RECT { left: 0, top: 0, right: size.0, bottom: size.1 }, 1.0);
        let places = grid.fill(&vec![None; icons.len()]);
        Scene { at: (0, 0), size, parts: vec![], icons, places, grid, saved: HashMap::new(), scale: 1.0, hover: None, chosen: BTreeSet::new(), last: None, press: None, sheet: None }
    }
    #[test]
    fn several_are_dragged_together() {
        let mut s = test_scene(&["a", "b", "c"], (400, 400));
        let mid = |s: &Scene, i: usize| (s.rect(i).left + 40, s.rect(i).top + 40);
        s.down(mid(&s, 0), true, false, false);
        assert!(!s.up());
        s.down(mid(&s, 1), true, true, false);
        assert!(!s.up());
        let from = mid(&s, 1);
        s.down(from, true, false, false);
        s.moved((from.0 + 2, from.1));
        assert_eq!(s.rect(1).left, 12, "a click may tremble");
        s.moved((from.0 + 190, from.1));
        assert_eq!((s.rect(0).left, s.rect(1).left, s.rect(2).left), (202, 202, 12));
        // Dropped right on a place, only the paleness goes.
        s.moved((from.0 + 184, from.1));
        let pale = s.seen();
        assert!(s.up());
        assert!(pale[0] != s.seen()[0] && pale[0].0 == s.rect(0));
        assert_eq!(s.places, [(2, 0), (2, 1), (0, 2)]);
        assert_eq!((s.chosen.len(), s.saved["c"]), (2, (0, 2)));
        // A click on one of them chooses only that.
        s.down(mid(&s, 0), true, false, false);
        assert_eq!(s.chosen.len(), 2);
        s.up();
        assert_eq!(s.chosen, [0].into());
    }
    /// Never shown, so nothing but the messages sent here arrives.
    #[test]
    fn icons_can_be_chosen_with_mouse_and_keys() {
        std::thread::spawn(|| unsafe {
            let hi = GetModuleHandleW(None).unwrap();
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(icons), hInstance: hi.into(), lpszClassName: w!("LeisteDesk"), ..Default::default() });
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("LeisteDesk"), None, WS_POPUP, 0, 0, 400, 400, None, None, Some(hi.into()), None).unwrap();
            SCENE.set(Some(Scene { saved: [("b".to_string(), (0, 1)), ("c".to_string(), (2, 0))].into(), ..test_scene(&["a", "b", "c"], (400, 400)) }));
            SCENE.with_borrow_mut(|s| s.as_mut().map(|s| s.places = vec![(0, 0), (0, 1), (2, 0)]));
            let (w, tall) = desk::cell(1.0);
            // In the middle of a place, or in that of a free one.
            let at = |c: i32, r: i32| (12 + c * w + w / 2, 12 + r * tall + tall / 2);
            let send = |m, k: usize, (x, y): (i32, i32)| {
                SendMessageW(h, m, Some(WPARAM(k)), Some(LPARAM((y << 16 | x) as isize)));
                SCENE.with_borrow(|s| s.as_ref().map(|s| (s.hover, s.chosen.iter().copied().collect::<Vec<_>>())).unwrap())
            };
            let (shift, ctrl) = (4, 8);
            assert_eq!(send(WM_MOUSEMOVE, 0, at(0, 0)), (Some(0), vec![]));
            assert_eq!(send(WM_LBUTTONDOWN, 0, at(0, 1)).1, [1]);
            send(WM_LBUTTONUP, 0, at(0, 1));
            assert_eq!(send(WM_KEYDOWN, VK_UP.0 as usize, (0, 0)).1, [0]);
            assert_eq!(chosen()[0].path, "a");
            assert_eq!(send(WM_MOUSELEAVE, 0, (0, 0)), (None, vec![0]));
            for (key, place, want) in [(ctrl, at(2, 0), vec![0, 2]), (ctrl, at(0, 0), vec![2]), (shift, at(0, 1), vec![0, 1]), (0, at(1, 1), vec![])] {
                assert_eq!(send(WM_LBUTTONDOWN, key, place).1, want);
                assert_eq!(send(WM_LBUTTONUP, key, place).1, want);
            }
            // A frame around the first column. Escape ends it.
            send(WM_LBUTTONDOWN, 0, (3, 3));
            assert_eq!(send(WM_MOUSEMOVE, 0, at(0, 1)).1, [0, 1]);
            assert_eq!(send(WM_LBUTTONUP, 0, at(0, 1)).1, [0, 1]);
            // The menu is for all that are chosen, but not when it is opened on another one.
            assert_eq!(send(WM_RBUTTONDOWN, 0, at(0, 1)).1, [0, 1]);
            assert_eq!(send(WM_RBUTTONDOWN, 0, at(2, 0)).1, [2]);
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
            let s = Scene { parts: vec![(0, 0, plain)], chosen: [0].into(), ..test_scene(&["a"], (200, 220)) };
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
                let c = [(58, 42), (150, 180)].map(|(x, y)| GetPixel(dc, x, y).0.to_le_bytes());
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
        let s = Scene { parts: vec![(0, 0, plain(50)), (0, 4, plain(200))], ..test_scene(&[], (4, 8)) };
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
