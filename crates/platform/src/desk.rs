//! What lies on the desktop when Leiste is the shell: the icons, their places and how they look.
use crate::apps;
use crate::image::{self, Pixels};
use crate::util::{file_stem, reg_u32, take, Monitor};
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// The folder of glass, on the bar and here.
pub static FOLDER: &[u8] = include_bytes!("../../shell/res/folder.png");
const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

// At a scale of 1.
const CELL: (f32, f32) = (92.0, 104.0);
const EDGE: f32 = 12.0;
const ICON: f32 = 48.0;

#[derive(Clone, Debug)]
pub struct Item {
    pub path: String,
    pub folder: bool,
    icon: Option<Pixels>,
    /// How much of each point of the cell the name covers.
    name: Vec<u8>,
}
#[cfg(test)]
impl Item {
    pub fn plain(path: &str) -> Item {
        Item { path: path.into(), folder: false, icon: None, name: written(path, 1.0) }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Rest,
    Hover,
    Chosen,
}

pub fn dirs() -> Vec<PathBuf> {
    [&FOLDERID_Desktop, &FOLDERID_PublicDesktop]
        .into_iter()
        .filter_map(|id| unsafe {
            let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s.map(PathBuf::from)
        })
        .collect()
}
/// Everything on the desktop, as it is set in Windows. Reads the disk.
pub fn items(scale: f32) -> Vec<Item> {
    const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer";
    let on = |key: &str, name: &str| reg_u32(HKEY_CURRENT_USER, &format!(r"{EXPLORER}\{key}"), name) == Some(1);
    if on("Advanced", "HideIcons") {
        return vec![];
    }
    let bin = (!on(r"HideDesktopIcons\NewStartPanel", &BIN[2..])).then(|| (BIN.to_string(), true));
    bin.into_iter().chain(found(&dirs())).map(|(path, folder)| item(path, folder, scale)).collect()
}
/// Folders first, then by name. Without what is hidden.
fn found(dirs: &[PathBuf]) -> Vec<(String, bool)> {
    let files = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten();
    let mut v: Vec<_> =
        files.filter(|f| f.metadata().is_ok_and(|m| m.file_attributes() & FILE_ATTRIBUTE_HIDDEN.0 == 0)).map(|f| (f.path().to_string_lossy().into_owned(), f.path().is_dir())).collect();
    v.sort_by_key(|(p, folder)| (!folder, file_stem(p).to_lowercase()));
    v
}
fn item(path: String, folder: bool, scale: f32) -> Item {
    let name = apps::item(&path).and_then(|i| unsafe { i.GetDisplayName(SIGDN_NORMALDISPLAY) }).map(take).unwrap_or_else(|_| file_stem(&path));
    let px = (ICON * scale).round() as u32;
    // A folder with a picture of its own keeps it.
    let plain = folder && path != BIN && !std::fs::read(PathBuf::from(&path).join("desktop.ini")).is_ok_and(|b| String::from_utf8_lossy(&b).replace('\0', "").contains("Icon"));
    let program = path == BIN || [".lnk", ".url", ".exe"].iter().any(|e| path.to_lowercase().ends_with(e));
    let icon = if plain {
        image::decode(FOLDER, 256).ok().map(|p| p.shrink(px, px))
    } else if program || folder {
        apps::icon(&path, px as i32)
    } else {
        // Pictures and videos show what is in them.
        apps::preview(&path, px as i32)
    };
    let icon = icon.map(|p| if p.w > px || p.h > px { p.shrink(px, px) } else { p });
    Item { icon, name: written(&name, scale), path, folder }
}

pub fn cell(scale: f32) -> (i32, i32) {
    ((CELL.0 * scale).round() as i32, (CELL.1 * scale).round() as i32)
}
/// How many lie below each other.
pub fn rows(area: &RECT, scale: f32) -> usize {
    (((area.bottom - area.top) as f32 - 2.0 * EDGE * scale) / cell(scale).1 as f32).max(1.0) as usize
}
/// Columns from the left, each from the top.
/// shortcut: what does not fit on the main screen is not shown, use the other screens when somebody has that many
pub fn places(n: usize, area: &RECT, scale: f32) -> Vec<(i32, i32)> {
    let ((w, h), edge, rows) = (cell(scale), (EDGE * scale) as i32, rows(area, scale));
    (0..n).map(|i| (area.left + edge + (i / rows) as i32 * w, area.top + edge + (i % rows) as i32 * h)).take_while(|p| p.0 + w <= area.right && p.1 + h <= area.bottom).collect()
}
/// Where an arrow key leads.
pub fn step(at: Option<usize>, n: usize, rows: usize, key: VIRTUAL_KEY) -> Option<usize> {
    let Some(i) = at else { return (n > 0).then_some(0) };
    let to = match key {
        VK_UP => i.checked_sub(1),
        VK_DOWN => Some(i + 1),
        VK_LEFT => i.checked_sub(rows),
        _ => Some(i + rows),
    };
    to.filter(|t| *t < n).or(at)
}
/// The main screen without the bar, relative to `at`.
pub fn area(m: &Monitor, at: (i32, i32)) -> RECT {
    let (l, t, r, b) = crate::taskbar::work_area(m.id).unwrap_or((m.x, m.y, m.x + m.w, m.y + m.h));
    RECT { left: l - at.0, top: t - at.1, right: r - at.0, bottom: b - at.1 }
}

/// The name in up to two lines under the icon.
fn written(name: &str, scale: f32) -> Vec<u8> {
    let (w, h) = cell(scale);
    unsafe {
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let mut bits = std::ptr::null_mut();
        let dc = CreateCompatibleDC(None);
        let Ok(b) = CreateDIBSection(Some(dc), &BITMAPINFO { bmiHeader: head, ..Default::default() }, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(dc);
            return vec![0; (w * h) as usize];
        };
        let old = SelectObject(dc, b.into());
        let font =
            CreateFontW(-(12.5 * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, DEFAULT_PITCH.0 as u32, w!("Segoe UI"));
        let before = SelectObject(dc, font.into());
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xff_ffff));
        let mut m = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut m);
        let (side, top) = ((5.0 * scale) as i32, (66.0 * scale) as i32);
        let mut r = RECT { left: side, top, right: w - side, bottom: (top + 2 * m.tmHeight).min(h) };
        let mut text: Vec<u16> = name.encode_utf16().collect();
        DrawTextW(dc, &mut text, &mut r, DT_CENTER | DT_WORDBREAK | DT_EDITCONTROL | DT_END_ELLIPSIS | DT_NOPREFIX);
        let _ = GdiFlush();
        let out = std::slice::from_raw_parts(bits as *const [u8; 4], (w * h) as usize).iter().map(|p| p[1]).collect();
        SelectObject(dc, before);
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
        let _ = DeleteObject(b.into());
        let _ = DeleteDC(dc);
        out
    }
}

/// How much of a point lies inside a rounded rectangle, and how close it is to the edge.
fn inside(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (dx, dy) = ((x - w / 2.0).abs() - w / 2.0 + r, (y - h / 2.0).abs() - h / 2.0 + r);
    r - dx.max(0.0).hypot(dy.max(0.0)) - dx.max(dy).min(0.0)
}
/// One icon with its name, see-through around it. Glass lies under it when it is pointed at or chosen.
pub fn draw(i: &Item, look: Look, scale: f32) -> Pixels {
    let (cw, ch) = cell(scale);
    let (w, h) = (cw as usize, ch as usize);
    let mut out = Pixels { w: cw as u32, h: ch as u32, bgra: vec![0; w * h * 4] };
    let mix = |p: &mut [u8], to: f32, by: f32| p.iter_mut().zip([to, to, to, 255.0]).for_each(|(c, to)| *c = (*c as f32 + (to - *c as f32) * by).round() as u8);
    if look != Look::Rest {
        let strong = if look == Look::Chosen { 0.3 } else { 0.16 };
        let m = 2.0 * scale;
        for (n, p) in out.bgra.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = ((n % w) as f32 + 0.5 - m, (n / w) as f32 + 0.5 - m);
            let (tw, th) = (w as f32 - 2.0 * m, h as f32 - 2.0 * m);
            let d = inside(x, y, tw, th, 16.0 * scale);
            let cover = d.clamp(0.0, 1.0);
            if cover > 0.0 {
                // Light from above, as on the bar.
                let light = 1.0 - y / th;
                mix(p, 255.0, cover * strong * (0.6 + 0.6 * light));
                mix(p, 255.0, cover * (1.5 * scale - d).clamp(0.0, 1.0) * (0.3 + 0.4 * light));
            }
        }
    }
    if let Some(icon) = &i.icon {
        let (iw, ih) = (icon.w as usize, icon.h as usize);
        let (left, top) = (w.saturating_sub(iw) / 2, (12.0 * scale + (ICON * scale - ih as f32) / 2.0).max(0.0) as usize);
        for y in 0..ih.min(h.saturating_sub(top)) {
            for x in 0..iw.min(w) {
                let (q, a) = (&icon.bgra[(y * iw + x) * 4..][..4], (top + y) * w + left + x);
                let p = &mut out.bgra[a * 4..][..4];
                (0..4).for_each(|c| p[c] = (q[c] as u32 + p[c] as u32 * (255 - q[3] as u32) / 255).min(255) as u8);
            }
        }
    }
    let mut dark = Pixels { w: w as u32, h: h as u32, bgra: i.name.iter().flat_map(|c| [*c; 4]).collect() };
    dark.blur((1.5 * scale).round() as usize);
    for ((p, d), name) in out.bgra.as_chunks_mut::<4>().0.iter_mut().zip(dark.bgra.as_chunks::<4>().0).zip(&i.name) {
        mix(p, 0.0, (d[0] as f32 / 255.0 * 1.8).min(0.75));
        mix(p, 255.0, *name as f32 / 255.0);
    }
    out
}

pub fn open(i: &Item) {
    let (path, folder) = (i.path.clone(), i.folder);
    crate::util::thread("open", move || {
        if folder {
            crate::util::run("explorer.exe", &format!("\"{path}\""), false);
        } else {
            crate::util::open(&path);
        }
    });
}

thread_local!(static MENU: std::cell::RefCell<Option<IContextMenu3>> = const { std::cell::RefCell::new(None) });
/// Parts of an open menu, such as "Open with", are filled and drawn by whom they belong to.
pub fn menu_message(m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    let menu = MENU.with_borrow(|m| m.clone())?;
    let mut r = LRESULT(0);
    unsafe { menu.HandleMenuMsg2(m, w, l, Some(&mut r)) }.ok().map(|()| r)
}
fn menu_of(h: HWND, path: Option<&str>) -> Result<IContextMenu> {
    unsafe {
        match path {
            Some(p) => apps::item(p)?.BindToHandler(None, &BHID_SFUIObject),
            None => SHGetDesktopFolder()?.CreateViewObject(h),
        }
    }
}
/// The menu Windows has for this file, or for the desktop itself.
pub fn menu(h: HWND, path: Option<&str>, x: i32, y: i32) -> Result<()> {
    const FIRST: u32 = 1;
    unsafe {
        let menu = menu_of(h, path)?;
        let list = CreatePopupMenu()?;
        let r = menu.QueryContextMenu(list, 0, FIRST, 0x7fff, CMF_NORMAL).ok().and_then(|()| {
            MENU.set(menu.cast().ok());
            // Or it would stay open when somebody clicks elsewhere.
            let _ = SetForegroundWindow(GetAncestor(h, GA_ROOT));
            let n = TrackPopupMenuEx(list, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, h, None).0 as u32;
            MENU.set(None);
            if n < FIRST {
                return Ok(());
            }
            menu.InvokeCommand(&CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                hwnd: h,
                lpVerb: PCSTR((n - FIRST) as usize as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            })
        });
        let _ = DestroyMenu(list);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    const AREA: RECT = RECT { left: 100, top: 0, right: 500, bottom: 340 };

    #[test]
    fn they_fill_columns_and_stay_on_the_screen() {
        let v = places(100, &AREA, 1.0);
        assert_eq!((rows(&AREA, 1.0), v.len()), (3, 12));
        assert_eq!((v[0], v[1], v[3]), ((112, 12), (112, 116), (204, 12)));
        assert!(v.iter().all(|p| p.0 + 92 <= AREA.right && p.1 + 104 <= AREA.bottom));
        // A screen too small for one shows none.
        assert!(places(1, &RECT { right: 150, ..AREA }, 1.0).is_empty());
    }
    #[test]
    fn arrows_do_not_leave_them() {
        assert_eq!(step(None, 5, 3, VK_LEFT), Some(0));
        assert_eq!(step(None, 0, 3, VK_LEFT), None);
        for (key, from, to) in [(VK_RIGHT, 1, 4), (VK_RIGHT, 2, 2), (VK_UP, 0, 0), (VK_DOWN, 4, 4), (VK_LEFT, 3, 0)] {
            assert_eq!(step(Some(from), 5, 3, key), Some(to));
        }
    }
    #[test]
    fn what_is_hidden_stays_hidden() {
        let dir = std::env::temp_dir().join(format!("leiste-desk-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("zoo")).unwrap();
        ["b.txt", "A.txt", "desktop.ini"].iter().for_each(|f| std::fs::write(dir.join(f), "").unwrap());
        unsafe { windows::Win32::Storage::FileSystem::SetFileAttributesW(&HSTRING::from(dir.join("desktop.ini").as_path()), FILE_ATTRIBUTE_HIDDEN) }.unwrap();
        let v: Vec<String> = found(std::slice::from_ref(&dir)).iter().map(|f| Path::new(&f.0).file_name().unwrap().to_string_lossy().into_owned()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(v, ["zoo", "A.txt", "b.txt"]);
    }
    #[test]
    fn glass_lies_only_under_the_one_pointed_at() {
        let i = Item::plain("Notes");
        let at = |p: &Pixels, x: usize, y: usize| p.bgra[(y * p.w as usize + x) * 4 + 3];
        let [rest, hover, chosen] = [Look::Rest, Look::Hover, Look::Chosen].map(|l| draw(&i, l, 1.0));
        assert_eq!((at(&rest, 46, 30), at(&hover, 0, 0)), (0, 0), "nothing around it");
        assert!(at(&hover, 46, 30) > 0 && at(&chosen, 46, 30) > at(&hover, 46, 30));
        assert!(rest.bgra.iter().any(|v| *v > 200), "the name is there");
        // Windows wants the colours already mixed with how much they cover.
        assert!(chosen.bgra.as_chunks::<4>().0.iter().all(|p| p[..3].iter().all(|c| *c <= p[3])));
    }
    #[test]
    fn a_file_and_the_desktop_have_a_menu() {
        let dir = std::env::temp_dir().join(format!("leiste-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "").unwrap();
        std::thread::spawn(move || unsafe {
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            for path in [Some(file.to_str().unwrap()), Some(dir.to_str().unwrap()), Some(BIN), None] {
                let t = std::time::Instant::now();
                let menu = menu_of(HWND::default(), path);
                println!("{path:?} {:?} after {:?}", menu.as_ref().map(|_| ()), t.elapsed());
                let list = CreatePopupMenu().unwrap();
                let r = menu.unwrap().QueryContextMenu(list, 0, 1, 0x7fff, CMF_NORMAL);
                println!("   {r:?} {} entries after {:?}", GetMenuItemCount(Some(list)), t.elapsed());
                assert!(r.is_ok() && GetMenuItemCount(Some(list)) > 0);
                let _ = DestroyMenu(list);
            }
            std::fs::remove_dir_all(&dir).unwrap();
        })
        .join()
        .unwrap();
    }
    /// Writes a picture to look at: `DESK=folder,wallpaper,out.png cargo test … desk_picture`
    #[test]
    fn desk_picture() {
        let Ok(v) = std::env::var("DESK") else { return };
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let v: Vec<&str> = v.split(',').collect();
        let back = image::load(v[1], 1600).unwrap();
        for (n, scale) in [1.0, 1.5].into_iter().enumerate() {
            let mut out = back.clone();
            let all: Vec<Item> = std::iter::once((BIN.to_string(), true)).chain(found(&[v[0].into()])).map(|(p, f)| item(p, f, scale)).collect();
            let (w, h) = cell(scale);
            for (k, (x, y)) in places(all.len(), &RECT { left: 0, top: 0, right: back.w as i32, bottom: 560 }, scale).into_iter().enumerate() {
                let look = [Look::Rest, Look::Hover, Look::Chosen, Look::Rest][k % 4];
                let c = draw(&all[k], look, scale);
                for row in 0..h as usize {
                    let to = ((y as usize + row) * out.w as usize + x as usize) * 4;
                    for (p, q) in out.bgra[to..to + w as usize * 4].as_chunks_mut::<4>().0.iter_mut().zip(c.bgra[row * w as usize * 4..].as_chunks::<4>().0) {
                        (0..3).for_each(|n| p[n] = q[n] + (p[n] as u32 * (255 - q[3] as u32) / 255) as u8);
                    }
                }
            }
            image::save_png(Path::new(&v[2].replace(".png", &format!("{n}.png"))), &out).unwrap();
        }
    }
}
