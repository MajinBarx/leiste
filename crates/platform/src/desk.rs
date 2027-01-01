//! What lies on the desktop when Lasur is the shell: the icons, their places and how they look.
use crate::apps;
use crate::image::{self, Pixels};
use crate::util::{file_stem, reg_u32, take, Monitor};
use std::collections::{BTreeSet, HashSet};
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
pub const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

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
/// Column and row.
pub type Place = (i32, i32);
/// Where icons can lie on the main screen.
#[derive(Clone, Default)]
pub struct Grid {
    at: (i32, i32),
    cols: i32,
    rows: i32,
    cell: (i32, i32),
}
impl Grid {
    pub fn new(area: &RECT, scale: f32) -> Grid {
        let ((w, h), edge) = (cell(scale), (EDGE * scale) as i32);
        let fit = |room: i32, one: i32| ((room - 2 * edge) / one).max(1);
        Grid { at: (area.left + edge, area.top + edge), cols: fit(area.right - area.left, w), rows: fit(area.bottom - area.top, h), cell: (w, h) }
    }
    pub fn rect(&self, p: Place) -> RECT {
        let (x, y) = (self.at.0 + p.0 * self.cell.0, self.at.1 + p.1 * self.cell.1);
        RECT { left: x, top: y, right: x + self.cell.0, bottom: y + self.cell.1 }
    }
    /// Everything goes where it was, and what is new to the first free place, in columns from the left.
    /// shortcut: what does not fit on the main screen goes on to the right of it, use the other screens when somebody has that many
    pub fn fill(&self, was: &[Option<Place>]) -> Vec<Place> {
        let mut taken = HashSet::new();
        let kept: Vec<_> = was.iter().map(|p| p.filter(|p| (0..self.cols).contains(&p.0) && (0..self.rows).contains(&p.1) && taken.insert(*p))).collect();
        let mut free = (0..).map(|n| (n / self.rows, n % self.rows)).filter(|p| !taken.contains(p));
        kept.into_iter().filter_map(|p| p.or_else(|| free.next())).collect()
    }
    /// Those chosen were dragged this far. What lies there already stays, they go beside it.
    pub fn dragged(&self, places: &[Place], chosen: &BTreeSet<usize>, by: (i32, i32)) -> Vec<Place> {
        let cells = |d: i32, one: i32| (d as f32 / one as f32).round() as i32;
        let by = (cells(by.0, self.cell.0), cells(by.1, self.cell.1));
        let mut out = places.to_vec();
        let mut taken: HashSet<Place> = places.iter().enumerate().filter(|(i, _)| !chosen.contains(i)).map(|(_, p)| *p).collect();
        for i in chosen {
            let to = ((places[*i].0 + by.0).clamp(0, self.cols - 1), (places[*i].1 + by.1).clamp(0, self.rows - 1));
            let free = (0..self.cols).flat_map(|c| (0..self.rows).map(move |r| (c, r))).filter(|p| !taken.contains(p));
            if let Some(p) = free.min_by_key(|p| (p.0 - to.0).pow(2) + (p.1 - to.1).pow(2)) {
                out[*i] = p;
            }
            taken.insert(out[*i]);
        }
        out
    }
}
/// Where an arrow key leads: to the closest one in that direction.
pub fn step(at: Option<usize>, places: &[Place], key: VIRTUAL_KEY) -> Option<usize> {
    let Some(i) = at else { return (!places.is_empty()).then_some(0) };
    let far = |p: &Place| {
        let (x, y) = (p.0 - places[i].0, p.1 - places[i].1);
        let (along, across) = match key {
            VK_UP => (-y, x),
            VK_DOWN => (y, x),
            VK_LEFT => (-x, y),
            _ => (x, y),
        };
        (along > 0).then_some(along + 3 * across.abs())
    };
    places.iter().enumerate().filter_map(|(n, p)| Some((far(p)?, n))).min().map(|(_, n)| n).or(at)
}
/// The main screen without the bar, relative to `at`.
pub fn area(m: &Monitor, at: (i32, i32)) -> RECT {
    let (l, t, r, b) = crate::taskbar::work_area(m.id).unwrap_or((m.x, m.y, m.x + m.w, m.y + m.h));
    RECT { left: l - at.0, top: t - at.1, right: r - at.0, bottom: b - at.1 }
}

/// Room for one line where the name of the icon in this cell stands.
pub fn name_rect(cell: &RECT, scale: f32) -> RECT {
    let top = cell.top + (63.0 * scale) as i32;
    RECT { left: cell.left, top, right: cell.right, bottom: top + (24.0 * scale) as i32 }
}
pub fn font(scale: f32) -> HFONT {
    unsafe { CreateFontW(-(12.5 * scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY, DEFAULT_PITCH.0 as u32, w!("Segoe UI")) }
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
        let font = font(scale);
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
        let ours = folder && crate::folder::OURS.load(std::sync::atomic::Ordering::Relaxed);
        if ours && crate::folder::window(&path, false) {
        } else if folder {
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
fn menu_of(h: HWND, paths: &[String]) -> Result<IContextMenu> {
    if paths.is_empty() {
        return unsafe { SHGetDesktopFolder()?.CreateViewObject(h) };
    }
    object(h, paths)
}
/// What Windows has for these files: a menu, something to drag, or somewhere to drop.
pub fn object<T: Interface>(h: HWND, paths: &[String]) -> Result<T> {
    unsafe {
        match paths {
            [p] => apps::item(p)?.BindToHandler(None, &BHID_SFUIObject),
            _ => {
                // They may come from two folders, that of this user and that of all, and only the desktop itself knows both.
                let (desktop, mut ids) = (SHGetDesktopFolder()?, vec![]);
                let mut find = |p: &String| -> Result<()> {
                    let name = if p == BIN { p.clone() } else { PathBuf::from(p).file_name().unwrap_or_default().to_string_lossy().into_owned() };
                    let mut id = std::ptr::null_mut();
                    desktop.ParseDisplayName(h, None, &HSTRING::from(name), None, &mut id, std::ptr::null_mut())?;
                    ids.push(id as *const Common::ITEMIDLIST);
                    // Both may have a file of that name.
                    let found: IShellItem = SHCreateItemFromIDList(id)?;
                    let same = take(found.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?).eq_ignore_ascii_case(&take(apps::item(p)?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?));
                    same.then_some(()).ok_or(Error::from(E_FAIL))
                };
                let all = paths.iter().try_for_each(&mut find);
                let out = all.and_then(|()| desktop.GetUIObjectOf(h, &ids, None));
                ids.iter().for_each(|p| CoTaskMemFree(Some(*p as _)));
                out
            }
        }
    }
}
/// What is on the clipboard goes on the desktop of this user, with the questions Windows has about that.
pub fn paste(h: HWND) -> Result<()> {
    let to = dirs().first().map(|d| d.to_string_lossy().into_owned());
    command(h, to.as_slice(), s!("paste"), false)
}
/// Do something from the menu of these files. With Shift, "delete" is for good.
pub fn command(h: HWND, paths: &[String], verb: PCSTR, shift: bool) -> Result<()> {
    // Without this the bin itself would vanish from the desktop.
    let paths: Vec<String> = paths.iter().filter(|p| *p != BIN).cloned().collect();
    if paths.is_empty() {
        return Ok(());
    }
    invoke(h, &menu_of(h, &paths)?, verb, shift)
}
pub fn invoke(h: HWND, menu: &IContextMenu, verb: PCSTR, shift: bool) -> Result<()> {
    const SHIFT_DOWN: u32 = 0x1000_0000;
    unsafe {
        let list = CreatePopupMenu()?;
        // It only knows its commands once it has been filled.
        let r = menu.QueryContextMenu(list, 0, 1, 0x7fff, if shift { CMF_EXTENDEDVERBS } else { CMF_NORMAL }).ok().and_then(|()| {
            menu.InvokeCommand(&CMINVOKECOMMANDINFO {
                cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32,
                fMask: if shift { SHIFT_DOWN } else { 0 },
                hwnd: h,
                lpVerb: verb,
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            })
        });
        let _ = DestroyMenu(list);
        r
    }
}
/// The menu Windows has for these files, or for the desktop itself. `true` if somebody wants to rename: that is up to us.
pub fn menu(h: HWND, paths: &[String], x: i32, y: i32) -> Result<bool> {
    let flags = if matches!(paths, [p] if p != BIN) { CMF_CANRENAME } else { CMF_NORMAL };
    let mut rename = false;
    choose(h, &menu_of(h, paths)?, flags, (x, y), &mut |verb| {
        rename = verb == "rename";
        rename
    })?;
    Ok(rename)
}
/// Show a menu and do what is chosen, unless `own` says that it has taken care of it.
pub fn choose(h: HWND, menu: &IContextMenu, flags: u32, at: (i32, i32), own: &mut dyn FnMut(&str) -> bool) -> Result<()> {
    const FIRST: u32 = 1;
    unsafe {
        let list = CreatePopupMenu()?;
        let r = menu.QueryContextMenu(list, 0, FIRST, 0x7fff, flags).ok().and_then(|()| {
            MENU.set(menu.cast().ok());
            // Or it would stay open when somebody clicks elsewhere.
            let _ = SetForegroundWindow(GetAncestor(h, GA_ROOT));
            let n = TrackPopupMenuEx(list, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.0, at.1, h, None).0 as u32;
            MENU.set(None);
            if n < FIRST {
                return Ok(());
            }
            let mut verb = [0u16; 64];
            let known = menu.GetCommandString((n - FIRST) as usize, GCS_VERBW, None, PSTR(verb.as_mut_ptr() as _), verb.len() as u32);
            if own(&known.map(|()| crate::util::text(&verb)).unwrap_or_default()) {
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
    fn they_fill_columns_and_keep_their_places() {
        let g = Grid::new(&AREA, 1.0);
        assert_eq!((g.cols, g.rows), (4, 3));
        assert_eq!(g.fill(&[None; 5]), [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1)]);
        let r = g.rect((1, 2));
        assert_eq!((r.left, r.top, r.right, r.bottom), (204, 220, 296, 324));
        // The second wants the place of the first, and the last one lies outside.
        assert_eq!(g.fill(&[Some((0, 1)), Some((0, 1)), None, Some((9, 0))]), [(0, 1), (0, 0), (0, 2), (1, 0)]);
        // More than there is room for, and a screen too small for one.
        assert_eq!(g.fill(&[None; 13])[12], (4, 0));
        assert_eq!(Grid::new(&RECT { right: 150, ..AREA }, 1.0).fill(&[None; 2]), [(0, 0), (0, 1)]);
    }
    #[test]
    fn what_is_dragged_goes_beside_what_lies_there() {
        let g = Grid::new(&AREA, 1.0);
        let at = [(0, 0), (0, 1), (0, 2), (1, 0)];
        let drag = |chosen: &[usize], by| g.dragged(&at, &chosen.iter().copied().collect(), by);
        assert_eq!(drag(&[0, 1], (190, 5)), [(2, 0), (2, 1), (0, 2), (1, 0)]);
        assert_eq!(drag(&[0], (20, 30)), at, "not far enough");
        assert_eq!(drag(&[0], (0, 100)), at, "taken, and its own is the closest");
        assert_eq!(drag(&[3], (-9000, 9000)), [(0, 0), (0, 1), (0, 2), (1, 2)]);
    }
    #[test]
    fn arrows_do_not_leave_them() {
        let at = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (5, 2)];
        assert_eq!((step(None, &at, VK_LEFT), step(None, &[], VK_LEFT)), (Some(0), None));
        for (key, from, to) in [(VK_RIGHT, 1, 4), (VK_RIGHT, 2, 4), (VK_RIGHT, 5, 5), (VK_UP, 0, 0), (VK_DOWN, 4, 2), (VK_LEFT, 3, 0), (VK_LEFT, 5, 2)] {
            assert_eq!(step(Some(from), &at, key), Some(to), "{key:?} from {from}");
        }
    }
    #[test]
    fn what_is_hidden_stays_hidden() {
        let dir = std::env::temp_dir().join(format!("lasur-desk-{}", std::process::id()));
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
        let dir = std::env::temp_dir().join(format!("lasur-menu-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.txt");
        std::fs::write(&file, "").unwrap();
        std::thread::spawn(move || unsafe {
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let [file, dir2] = [&file, &dir].map(|p| p.to_string_lossy().into_owned());
            // This one lies on every desktop, but not in the same place as the bin.
            let ini = dirs()[0].join("desktop.ini");
            let several = if ini.exists() { vec![BIN.into(), ini.to_string_lossy().into_owned()] } else { vec![] };
            for path in [vec![file], vec![dir2], vec![BIN.into()], vec![], several] {
                let t = std::time::Instant::now();
                let menu = menu_of(HWND::default(), &path);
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
    #[test]
    #[ignore = "moves the whole process to a clipboard of its own, so run it alone"]
    fn files_are_copied_and_moved() {
        use windows::Win32::System::StationsAndDesktops::*;
        let dir = std::env::temp_dir().join(format!("lasur-paste-{}", std::process::id()));
        let [from, to] = ["from", "to"].map(|d| dir.join(d));
        std::fs::create_dir_all(&from).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        for f in ["a.txt", "b.txt"] {
            std::fs::write(from.join(f), f).unwrap();
        }
        let inside = |d: &PathBuf| {
            let mut v: Vec<_> = std::fs::read_dir(d).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
            v.sort();
            v
        };
        unsafe {
            let station = CreateWindowStationW(None, 0, 0x37f, None).unwrap();
            SetProcessWindowStation(station).unwrap();
            let d = CreateDesktopW(w!("LeistePaste"), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let h = CreateWindowExW(Default::default(), w!("STATIC"), None, WS_POPUP, 0, 0, 9, 9, None, None, None, None).unwrap();
            let path = |p: &PathBuf| vec![p.to_string_lossy().into_owned()];
            let wait = |what: &str, done: &dyn Fn() -> bool| {
                let t = std::time::Instant::now();
                let mut m = MSG::default();
                while !done() {
                    assert!(t.elapsed().as_secs() < 10, "{what}: {:?} {:?}", inside(&from), inside(&to));
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&m);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                println!("{what} after {:?}: {:?} {:?}", t.elapsed(), inside(&from), inside(&to));
            };
            command(h, &path(&from.join("a.txt")), s!("copy"), false).unwrap();
            command(h, &path(&to), s!("paste"), false).unwrap();
            wait("copied", &|| inside(&to) == ["a.txt"] && inside(&from).len() == 2);
            command(h, &path(&from), s!("paste"), false).unwrap();
            wait("beside itself", &|| inside(&from).len() == 3);
            command(h, &path(&from.join("b.txt")), s!("cut"), false).unwrap();
            command(h, &path(&to), s!("paste"), false).unwrap();
            wait("moved", &|| inside(&to) == ["a.txt", "b.txt"] && !from.join("b.txt").exists());
        }
        std::fs::remove_dir_all(&dir).unwrap();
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
            let grid = Grid::new(&RECT { left: 0, top: 0, right: back.w as i32, bottom: 560 }, scale);
            for (k, p) in grid.fill(&vec![None; all.len()]).into_iter().enumerate() {
                let RECT { left: x, top: y, .. } = grid.rect(p);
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
