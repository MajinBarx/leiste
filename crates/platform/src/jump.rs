//! What an app put on its jump list: its own tasks and places, or the documents it opened last.
use crate::util::take;
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::Common::IObjectArray;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuDefaultItem, GMDI_USEDISABLED, SW_SHOWNORMAL};

#[derive(Clone, Debug, PartialEq)]
pub struct Jump {
    pub name: String,
    /// The document, or the shortcut as the app stored it.
    pub to: To,
    /// Something the app can do, not something it had open.
    pub task: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum To {
    File(String),
    Link(Vec<u8>),
}

/// The shell wants a thread like this for menus and lists.
pub(crate) fn apart(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        f();
    });
}
pub fn read(id: String, done: impl FnOnce(String, Vec<Jump>) + Send + 'static) {
    apart(move || {
        let v = of(&id);
        done(id, v);
    });
}
pub fn open(to: To) {
    apart(move || match to {
        To::File(f) => {
            crate::util::open(&f);
        }
        To::Link(b) => {
            let _ = follow(&b);
        }
    });
}
/// What a double click on the shortcut would do. Its target alone is not enough: apps from the Store keep more in it.
fn follow(bytes: &[u8]) -> Result<()> {
    const FIRST: u32 = 1;
    unsafe {
        let (link, _) = load(bytes).ok_or(Error::empty())?;
        let menu: IContextMenu = link.cast()?;
        let list = CreatePopupMenu()?;
        let r = menu.QueryContextMenu(list, 0, FIRST, 0x7fff, CMF_DEFAULTONLY).ok().and_then(|()| {
            let n = GetMenuDefaultItem(list, 0, GMDI_USEDISABLED).wrapping_sub(FIRST);
            let verb = PCSTR((n & 0xffff) as usize as *const u8);
            menu.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, fMask: SEE_MASK_NOASYNC, lpVerb: verb, nShow: SW_SHOWNORMAL.0, ..Default::default() })
        });
        let _ = DestroyMenu(list);
        r
    }
}

/// How many of each kind.
const MOST: usize = 5;
/// Ends each part of the file with the own list of an app.
const END: [u8; 4] = [0xab, 0xfb, 0xbf, 0xba];
/// How a stored shortcut begins: the size of its head and its class.
const LINK: [u8; 20] = [0x4c, 0, 0, 0, 1, 0x14, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];

fn of(id: &str) -> Vec<Jump> {
    let all = own_file(id).and_then(|f| std::fs::read(f).ok()).map(|b| own(&b)).unwrap_or_default();
    let mut v: Vec<Jump> = all.iter().filter(|j| j.task).take(MOST).cloned().collect();
    v.extend(all.into_iter().filter(|j| !j.task).take(MOST));
    if v.is_empty() {
        v = documents(id).unwrap_or_default();
    }
    v
}

/// Windows names the file after a checksum of the id.
fn own_file(id: &str) -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Recent\CustomDestinations");
    Some(dir.join(format!("{:x}.customDestinations-ms", checksum(id))))
}
fn checksum(id: &str) -> u64 {
    id.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes).fold(u64::MAX, |sum, b| (0..8).fold(sum ^ b as u64, |s, _| if s & 1 == 1 { s >> 1 ^ 0x92C6_4265_D321_39A4 } else { s >> 1 }))
}

/// The parts of such a file: is it the one with the tasks, and its bytes. The format is not documented.
fn parts(file: &[u8]) -> Vec<(bool, &[u8])> {
    let mut out = vec![];
    let mut rest = file.get(12..).unwrap_or_default();
    while let Some(n) = rest.windows(4).position(|w| w == END) {
        out.push((rest.starts_with(&[2, 0, 0, 0]), &rest[..n]));
        rest = &rest[n + 4..];
    }
    out
}
fn own(file: &[u8]) -> Vec<Jump> {
    let mut out = vec![];
    for (task, mut part) in parts(file) {
        while let Some(n) = part.windows(LINK.len()).position(|w| w == LINK) {
            part = &part[n..];
            let read = stored(part, task);
            // Past this one, or at least past its head if Windows cannot read it.
            part = &part[read.as_ref().map_or(LINK.len(), |r| r.1.clamp(LINK.len(), part.len()))..];
            out.extend(read.and_then(|r| r.0));
        }
    }
    out
}
fn stored(bytes: &[u8], task: bool) -> Option<(Option<Jump>, usize)> {
    let (link, n) = load(bytes)?;
    Some((name(&link).map(|name| Jump { name, to: To::Link(bytes[..n].to_vec()), task }), n))
}
/// A stored shortcut, and how long it is.
fn load(bytes: &[u8]) -> Option<(IShellLinkW, usize)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let s = SHCreateMemStream(Some(bytes))?;
        link.cast::<IPersistStream>().ok()?.Load(&s).ok()?;
        let mut at = 0;
        s.Seek(0, STREAM_SEEK_CUR, Some(&mut at)).ok()?;
        Some((link, (at as usize).min(bytes.len())))
    }
}
/// Lines between the others have none.
fn name(link: &IShellLinkW) -> Option<String> {
    unsafe {
        let title = link.cast::<IPropertyStore>().ok()?.GetValue(&PKEY_Title).ok()?.to_string();
        if !title.starts_with('@') {
            return Some(title).filter(|t| !t.is_empty());
        }
        let mut b = [0u16; 512];
        SHLoadIndirectString(&HSTRING::from(&title), &mut b, None).ok()?;
        Some(crate::util::text(&b))
    }
}

/// What the app opened last, as Windows keeps it for every app.
fn documents(id: &str) -> Result<Vec<Jump>> {
    unsafe {
        let lists: IApplicationDocumentLists = CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER)?;
        lists.SetAppID(&HSTRING::from(id))?;
        let all: IObjectArray = lists.GetList(ADLT_RECENT, 2 * MOST as u32)?;
        let paths = (0..all.GetCount()?).filter_map(|i| all.GetAt::<IShellItem>(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok().map(take));
        // Do not wake a sleeping network share just to list it.
        let there = paths.filter(|p| !p.starts_with(r"\\") && Path::new(p).exists());
        Ok(there.take(MOST).map(|p| Jump { name: Path::new(&p).file_name().map_or(p.clone(), |n| n.to_string_lossy().into_owned()), to: To::File(p), task: false }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_file_is_found_and_taken_apart() {
        // As Windows names them for its own Explorer.
        assert_eq!(checksum("Microsoft.Windows.Explorer"), 0xf01b_4d95_cf55_d32a);
        let mut file = vec![2, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9];
        file.extend(END);
        file.extend([2, 0, 0, 0, 7]);
        file.extend(END);
        assert_eq!(parts(&file), [(false, &[0, 0, 0, 0, 9][..]), (true, &[2, 0, 0, 0, 7][..])]);
        // Broken ones say nothing.
        assert!(parts(&file[..8]).is_empty() && own(&[&file[..12], &LINK[..], &END[..]].concat()).is_empty());
    }
    #[test]
    fn a_stored_shortcut_is_followed() {
        let out = std::env::temp_dir().join(format!("leiste-jump-{}.txt", std::process::id()));
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(w!(r"C:\Windows\System32\cmd.exe")).unwrap();
            link.SetArguments(&HSTRING::from(format!("/c echo x> \"{}\"", out.display()))).unwrap();
            link.SetShowCmd(windows::Win32::UI::WindowsAndMessaging::SW_SHOWMINNOACTIVE).unwrap();
            let s = SHCreateMemStream(None).unwrap();
            link.cast::<IPersistStream>().unwrap().Save(&s, true).unwrap();
            let (mut n, mut b) = (0, vec![0; 65536]);
            s.Seek(0, STREAM_SEEK_SET, None).unwrap();
            s.Read(b.as_mut_ptr() as _, b.len() as u32, Some(&mut n)).unwrap();
            b.truncate(n as usize);
            assert_eq!(load(&b).unwrap().1, b.len());
            follow(&b).unwrap();
        }
        let done = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            out.exists()
        });
        let _ = std::fs::remove_file(&out);
        assert!(done);
    }
    /// Shows what is on this computer: `JUMP=id,id cargo test … on_this_computer -- --nocapture`
    #[test]
    fn on_this_computer() {
        let Ok(ids) = std::env::var("JUMP") else { return };
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).unwrap() };
        for id in ids.split(',') {
            let t = std::time::Instant::now();
            let v = of(id);
            println!("{id} {:?}", t.elapsed());
            // Not what was opened, only its shape.
            v.iter().for_each(|j| println!("   {}", if j.task { &j.name } else { "…" }));
        }
    }
}
