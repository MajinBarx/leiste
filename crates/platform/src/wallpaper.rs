//! The desktop picture: which it is, what it looks like, and changing it.
use crate::image::{self, Pixels};
use crate::taskbar::explorer_bars;
use crate::util::{data_dir, monitor_at, monitors, take, text, Monitor};
use smooth_core::store;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{GetSysColor, COLOR_DESKTOP};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

fn desktop() -> Result<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }
}

/// The picture shown at a point of the desktop, or a plain colour if there is none.
#[derive(Clone)]
pub enum Picture {
    File(String),
    Colour(u8, u8, u8),
}
/// The wallpaper as Windows has it for all screens, when it was written down, and what each screen showed, by its name.
/// If Windows has another one by now, somebody has chosen that for all of them.
type Kept = (String, HashMap<String, String>);
fn kept_file() -> PathBuf {
    data_dir().join("wallpapers.json")
}
fn for_all() -> String {
    let mut b = [0u16; 1024];
    let _ = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr() as _), Default::default()) };
    text(&b)
}
/// Write down what each screen shows, for the time Explorer cannot be asked.
pub fn keep() {
    if explorer_bars().is_empty() {
        return;
    }
    let path = |m: &Monitor| match current(m.x + m.w / 2, m.y + m.h / 2) {
        Picture::File(f) => f,
        Picture::Colour(..) => String::new(),
    };
    let all: Kept = (for_all(), monitors().iter().map(|m| (m.name.clone(), path(m))).collect());
    let _ = store::save(&kept_file(), &all);
}
/// What Explorer calls the screen with this point.
unsafe fn device(d: &IDesktopWallpaper, x: i32, y: i32) -> Option<HSTRING> {
    unsafe {
        (0..d.GetMonitorDevicePathCount().ok()?).find_map(|i| {
            let id = HSTRING::from(take(d.GetMonitorDevicePathAt(i).ok()?));
            let r: RECT = d.GetMonitorRECT(&id).ok()?;
            (x >= r.left && x < r.right && y >= r.top && y < r.bottom).then_some(id)
        })
    }
}
pub fn current(x: i32, y: i32) -> Picture {
    if explorer_bars().is_empty() {
        return without_explorer(monitors().iter().find(|m| m.id == monitor_at(x, y)).map_or("", |m| &m.name));
    }
    let read = || -> Result<Picture> {
        unsafe {
            let d = desktop()?;
            let mut path = device(&d, x, y).and_then(|id| d.GetWallpaper(&id).ok()).map(take).unwrap_or_default();
            if path.is_empty() {
                path = d.GetWallpaper(PCWSTR::null()).map(take).unwrap_or_default();
            }
            if !path.is_empty() && Path::new(&path).is_file() {
                return Ok(Picture::File(path));
            }
            // Live wallpapers leave a copy of a frame here, and so does Windows itself.
            if let Some(a) = std::env::var_os("APPDATA") {
                let p = Path::new(&a).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
                if !path.is_empty() && p.is_file() {
                    return Ok(Picture::File(p.to_string_lossy().into_owned()));
                }
            }
            let c = d.GetBackgroundColor()?.0;
            Ok(Picture::Colour(c as u8, (c >> 8) as u8, (c >> 16) as u8))
        }
    };
    read().unwrap_or(Picture::Colour(20, 22, 30))
}

/// Only Explorer answers for the pictures of the single screens. Without it there is what we have written down.
fn without_explorer(screen: &str) -> Picture {
    if let Some(path) = chosen(&store::load(&kept_file()), screen, for_all()) {
        return Picture::File(path);
    }
    let c = unsafe { GetSysColor(COLOR_DESKTOP) };
    Picture::Colour(c as u8, (c >> 8) as u8, (c >> 16) as u8)
}
fn chosen((then, screens): &Kept, screen: &str, now: String) -> Option<String> {
    let own = screens.get(screen).filter(|_| *then == now).cloned();
    own.into_iter().chain([now]).find(|p| Path::new(p).is_file())
}

/// The desktop at `w`×`h`, cropped the way Windows fills the screen.
pub fn pixels(p: &Picture, w: u32, h: u32) -> Pixels {
    let plain = |r: u8, g: u8, b: u8| Pixels { w, h, bgra: [b, g, r, 255].repeat((w * h) as usize) };
    match p {
        Picture::Colour(r, g, b) => plain(*r, *g, *b),
        Picture::File(f) => match image::load(f, w.max(h) * 2) {
            Ok(i) => crop(&i, w, h),
            Err(_) => plain(20, 22, 30),
        },
    }
}
fn crop(i: &Pixels, w: u32, h: u32) -> Pixels {
    let k = (w as f32 / i.w as f32).max(h as f32 / i.h as f32);
    let (sw, sh) = ((w as f32 / k) as u32, (h as f32 / k) as u32);
    let (x, y) = ((i.w - sw.min(i.w)) / 2, (i.h - sh.min(i.h)) / 2);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for r in 0..h {
        let sy = (y + (r as f32 / k) as u32).min(i.h - 1);
        for c in 0..w {
            let sx = (x + (c as f32 / k) as u32).min(i.w - 1);
            let at = ((sy * i.w + sx) * 4) as usize;
            out.extend_from_slice(&i.bgra[at..at + 4]);
        }
    }
    Pixels { w, h, bgra: out }
}

/// Change it for one screen, or for all.
pub fn set(path: &str, screen: Option<isize>) -> bool {
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock();
    let all = monitors();
    let these = || all.iter().filter(|m| screen.is_none_or(|s| s == m.id));
    unsafe {
        if !explorer_bars().is_empty() {
            let Ok(d) = desktop() else { return false };
            if screen.is_none() {
                return d.SetWallpaper(PCWSTR::null(), &HSTRING::from(path)).is_ok();
            }
            return these().all(|m| device(&d, m.x + m.w / 2, m.y + m.h / 2).is_some_and(|id| d.SetWallpaper(&id, &HSTRING::from(path)).is_ok()));
        }
        // shortcut: what is chosen for a single screen without Explorer stays with us. Tell Explorer when it is back, if anybody misses that.
        if screen.is_none() {
            let mut p: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(p.as_mut_ptr() as _), SPIF_UPDATEINIFILE);
        }
        let (then, mut screens): Kept = store::load(&kept_file());
        let now = for_all();
        if then != now {
            screens.clear();
        }
        screens.extend(these().map(|m| (m.name.clone(), path.to_string())));
        let done = store::save(&kept_file(), &(now, screens)).is_ok();
        // Our desktop and the bar listen to this, as others do.
        let _ = SendNotifyMessageW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(SPI_SETDESKWALLPAPER.0 as usize), LPARAM(0));
        done
    }
}

/// Pictures to choose from: next to the current one, in Pictures\Wallpapers, and the ones that come with Windows.
pub fn choices(max: usize) -> Vec<String> {
    let mut dirs = vec![];
    if let Picture::File(f) = current(0, 0) {
        dirs.extend(std::path::Path::new(&f).parent().filter(|p| !p.ends_with("Themes")).map(|p| p.to_path_buf()));
    }
    if let Some(h) = std::env::var_os("USERPROFILE") {
        dirs.push(std::path::Path::new(&h).join(r"Pictures\Wallpapers"));
    }
    if let Some(w) = std::env::var_os("WINDIR") {
        let web = std::path::Path::new(&w).join(r"Web\Wallpaper");
        dirs.extend(std::fs::read_dir(web).into_iter().flatten().flatten().map(|d| d.path()));
    }
    let mut out: Vec<String> = vec![];
    for d in dirs {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| ["jpg", "jpeg", "png", "bmp", "webp", "jxl"].contains(&e.to_string_lossy().to_lowercase().as_str())))
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        v.sort();
        for p in v {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out.truncate(max);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn each_screen_has_its_own_until_all_get_another() {
        let here = file!().rsplit(['/', '\\']).next().unwrap();
        let [a, b, c] = [here, "lib.rs", "util.rs"].map(|f| format!("{}/src/{f}", env!("CARGO_MANIFEST_DIR")));
        let kept: Kept = (a.clone(), [("1".to_string(), b.clone()), ("2".to_string(), "gone.png".to_string())].into());
        assert_eq!(chosen(&kept, "1", a.clone()), Some(b));
        for screen in ["2", "3"] {
            assert_eq!(chosen(&kept, screen, a.clone()), Some(a.clone()), "gone, or never chosen");
        }
        assert_eq!(chosen(&kept, "1", c.clone()), Some(c), "somebody has changed it for all");
        assert_eq!(chosen(&Kept::default(), "1", String::new()), None);
    }
}
