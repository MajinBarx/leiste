//! Folders the way Windows knows them: those on a disk, but also "This PC", the bin, archives, phones, shares and what
//! a search finds. What is done with files is done by Windows, so its questions, its bin and its undo are the usual ones.
use crate::desk;
use crate::image::{self, Pixels};
use crate::util::take;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Search::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
pub const HOME: &str = "shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}";
pub const NETWORK: &str = "::{F02C1A0D-BE21-4350-88B0-7367FC96EF3C}";

/// Where something is. Unlike a path this also names what is in the bin or on a phone.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Id(Arc<[u8]>);
impl Id {
    unsafe fn of(p: *const ITEMIDLIST) -> Id {
        unsafe { Id(std::slice::from_raw_parts(p as *const u8, ILGetSize(Some(p)) as usize).into()) }
    }
    /// Takes over what Windows has made.
    unsafe fn made(p: *mut ITEMIDLIST) -> Id {
        unsafe {
            let id = Id::of(p);
            CoTaskMemFree(Some(p as _));
            id
        }
    }
    fn ptr(&self) -> *const ITEMIDLIST {
        self.0.as_ptr() as _
    }
    /// A path, or a name such as `shell:Downloads`.
    pub fn parse(name: &str) -> Result<Id> {
        let mut p = std::ptr::null_mut();
        unsafe {
            SHParseDisplayName(&HSTRING::from(name), None, &mut p, 0, None)?;
            Ok(Id::made(p))
        }
    }
    pub(crate) fn from_item(i: &IShellItem) -> Option<Id> {
        unsafe { SHGetIDListFromObject(i).ok().map(|p| Id::made(p)) }
    }
    pub(crate) fn item<T: Interface>(&self) -> Result<T> {
        unsafe { SHCreateItemFromIDList(self.ptr()) }
    }
    fn named(&self, how: SIGDN) -> Result<String> {
        unsafe { self.item::<IShellItem>()?.GetDisplayName(how) }.map(take)
    }
    pub fn name(&self) -> String {
        self.named(SIGDN_NORMALDISPLAY).unwrap_or_default()
    }
    /// Its path if it is on a disk.
    pub fn path(&self) -> Option<String> {
        self.named(SIGDN_FILESYSPATH).ok()
    }
    /// What somebody would type to get here.
    pub fn address(&self) -> String {
        self.named(SIGDN_DESKTOPABSOLUTEEDITING).unwrap_or_default()
    }
    /// Stays the same as long as it is not moved, so things can be remembered by it.
    pub fn key(&self) -> String {
        self.named(SIGDN_DESKTOPABSOLUTEPARSING).unwrap_or_default()
    }
    pub fn parent(&self) -> Option<Id> {
        let mut v = self.0.to_vec();
        // An empty list is the desktop, above everything.
        (v.len() > 2 && unsafe { ILRemoveLastID(Some(v.as_mut_ptr() as _)) }.as_bool()).then(|| unsafe { Id::of(v.as_ptr() as _) })
    }
    fn handler<T: Interface>(&self, what: &GUID) -> Result<T> {
        unsafe { self.item::<IShellItem>()?.BindToHandler(None, what) }
    }
    fn folder(&self) -> Result<IShellFolder> {
        self.handler(&BHID_SFObject)
    }
    /// Where a shortcut leads, if that is a folder.
    pub fn target(&self) -> Option<Id> {
        unsafe {
            let to: IShellItem = self.handler(&BHID_LinkTargetItem).ok()?;
            let folder = to.GetAttributes(SFGAO_FOLDER).ok()?.contains(SFGAO_FOLDER);
            folder.then(|| Id::from_item(&to)).flatten()
        }
    }
    pub fn is_folder(&self) -> bool {
        unsafe { self.item::<IShellItem>().and_then(|i| i.GetAttributes(SFGAO_FOLDER)) }.is_ok_and(|a| a.contains(SFGAO_FOLDER))
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: Id,
    pub name: String,
    pub folder: bool,
    /// Has files in it, but is one itself.
    pub archive: bool,
    pub link: bool,
    pub hidden: bool,
    pub can_rename: bool,
    pub path: Option<String>,
    pub size: Option<u64>,
    /// When it was changed, or put in the bin; 0 if nobody knows. In the units of Windows.
    pub date: u64,
    pub created: u64,
    pub kind: String,
    /// Where something in the bin was, or something found is.
    pub from: String,
    /// Free and in total, for a drive.
    pub space: Option<(u64, u64)>,
}

fn time(t: FILETIME) -> u64 {
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}
/// As Windows writes it, in the time of this place.
pub fn date_text(t: u64) -> String {
    if t == 0 {
        return String::new();
    }
    let mut buf = [0u16; 80];
    let t = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
    unsafe { SHFormatDateTimeW(&t, None, &mut buf) };
    // It marks which way each part is read, and those marks can be seen.
    crate::util::text(&buf).replace(['\u{200e}', '\u{200f}'], "")
}
pub fn size_text(n: u64) -> String {
    let mut buf = [0u16; 40];
    let _ = unsafe { StrFormatByteSizeEx(n, SFBS_FLAGS_ROUND_TO_NEAREST_DISPLAYED_DIGIT, &mut buf) };
    crate::util::text(&buf)
}
/// `2` before `10`, as everywhere in Windows.
pub fn compare(a: &str, b: &str) -> std::cmp::Ordering {
    unsafe { StrCmpLogicalW(&HSTRING::from(a), &HSTRING::from(b)) }.cmp(&0)
}

const BIN_PLACE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871), pid: 2 };
const BIN_DATE: PROPERTYKEY = PROPERTYKEY { pid: 3, ..BIN_PLACE };

fn kind_of(file: &str, folder: bool, known: &mut HashMap<String, String>) -> String {
    let ending = if folder { "/".into() } else { std::path::Path::new(file).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
    let find = || {
        let mut i = SHFILEINFOW::default();
        let like = if folder { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        unsafe { SHGetFileInfoW(&HSTRING::from(file), like, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) };
        crate::util::text(&i.szTypeName)
    };
    known.entry(ending).or_insert_with(find).clone()
}
unsafe fn entry(parent: &Id, f: &IShellFolder, child: *const ITEMIDLIST, known: &mut HashMap<String, String>) -> Result<Entry> {
    unsafe {
        let id = Id::made(ILCombine(Some(parent.ptr()), Some(child)));
        let shown = |how: SHGDNF| -> Result<String> {
            let mut s = Common::STRRET::default();
            f.GetDisplayNameOf(child, how, &mut s)?;
            let mut p = PWSTR::null();
            StrRetToStrW(&mut s, Some(child), &mut p)?;
            Ok(take(p))
        };
        let mut a = (SFGAO_FOLDER | SFGAO_STREAM | SFGAO_LINK | SFGAO_HIDDEN | SFGAO_FILESYSTEM | SFGAO_CANRENAME).0;
        f.GetAttributesOf(&[child], &mut a)?;
        let has = |x: SFGAO_FLAGS| a & x.0 != 0;
        let folder = has(SFGAO_FOLDER);
        let path = if has(SFGAO_FILESYSTEM) { shown(SHGDN_FORPARSING).ok() } else { None };
        let mut e = Entry {
            name: shown(SHGDN_NORMAL)?,
            folder,
            archive: folder && has(SFGAO_STREAM),
            link: has(SFGAO_LINK),
            hidden: has(SFGAO_HIDDEN),
            can_rename: has(SFGAO_CANRENAME),
            path,
            size: None,
            date: 0,
            created: 0,
            kind: String::new(),
            from: String::new(),
            space: None,
            id,
        };
        let mut d = WIN32_FIND_DATAW::default();
        let drive = e.path.as_ref().is_some_and(|p| p.len() == 3);
        if !drive && SHGetDataFromIDListW(f, child, SHGDFIL_FINDDATA, &mut d as *mut _ as _, size_of::<WIN32_FIND_DATAW>() as i32).is_ok() {
            e.date = time(d.ftLastWriteTime);
            e.created = time(d.ftCreationTime);
            e.size = (!folder || e.archive).then_some((d.nFileSizeHigh as u64) << 32 | d.nFileSizeLow as u64);
            // Its own name still has the ending that may be hidden.
            e.kind = kind_of(&crate::util::text(&d.cFileName), folder && !e.archive, known);
        } else {
            let i: IShellItem2 = e.id.item()?;
            e.size = i.GetUInt64(&PKEY_Size).ok().filter(|_| !folder || e.archive);
            e.date = i.GetFileTime(&BIN_DATE).or_else(|_| i.GetFileTime(&PKEY_DateModified)).map_or(0, time);
            e.created = i.GetFileTime(&PKEY_DateCreated).map_or(0, time);
            e.kind = i.GetString(&PKEY_ItemTypeText).map(take).unwrap_or_default();
            e.from = i.GetString(&BIN_PLACE).or_else(|_| i.GetString(&PKEY_ItemFolderPathDisplay)).map(take).unwrap_or_default();
            if drive {
                let (mut free, mut all) = (0, 0);
                let p = HSTRING::from(e.path.as_deref().unwrap_or_default());
                e.space = GetDiskFreeSpaceExW(&p, Some(&mut free), Some(&mut all), None).ok().map(|()| (free, all));
            }
        }
        Ok(e)
    }
}
/// What is known about something by itself.
pub fn look(id: &Id) -> Result<Entry> {
    unsafe {
        let parent = id.parent().ok_or(Error::from(E_INVALIDARG))?;
        let mut child = std::ptr::null_mut();
        let f: IShellFolder = SHBindToParent(id.ptr(), Some(&mut child))?;
        entry(&parent, &f, child, &mut HashMap::new())
    }
}
/// What is in a folder, piece by piece as it is found; `tell` says whether to go on. Takes as long as the disk or the
/// network needs, so not on the thread of a window.
pub fn read(of: &Id, hidden: bool, tell: &mut dyn FnMut(Vec<Entry>) -> bool) -> Result<()> {
    unsafe {
        let f = of.folder()?;
        let what = SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0 | if hidden { SHCONTF_INCLUDEHIDDEN.0 } else { 0 };
        let mut list = None;
        // An empty one is no error, and there is no list then.
        f.EnumObjects(HWND::default(), what as u32, &mut list).ok()?;
        let Some(list) = list else { return Ok(()) };
        let (mut known, mut out, mut since) = (HashMap::new(), vec![], std::time::Instant::now());
        loop {
            let mut child = [std::ptr::null_mut()];
            let mut n = 0;
            if list.Next(&mut child, Some(&mut n)) != S_OK || n == 0 {
                break;
            }
            out.extend(entry(of, &f, child[0], &mut known));
            CoTaskMemFree(Some(child[0] as _));
            if since.elapsed().as_millis() > 150 {
                since = std::time::Instant::now();
                if !tell(std::mem::take(&mut out)) {
                    return Ok(());
                }
            }
        }
        tell(out);
        Ok(())
    }
}
/// A folder with what Windows finds for these words in this one and below. They can be as elaborate as in Explorer.
pub fn search(below: &Id, words: &str) -> Result<Id> {
    unsafe {
        let ask: IQueryParserManager = CoCreateInstance(&QueryParserManager, None, CLSCTX_INPROC_SERVER)?;
        let parser: IQueryParser = ask.CreateLoadedParser(w!("SystemIndex"), windows::Win32::Globalization::GetUserDefaultUILanguage())?;
        // Words count from their beginning on, and names with signs in them stay whole.
        ask.InitializeOptions(false, true, &parser)?;
        let found = parser.Parse(&HSTRING::from(words), None::<&IEnumUnknown>)?;
        let mut cond = None;
        found.GetQuery(Some(&mut cond), None)?;
        let cond = cond.ok_or(Error::from(E_FAIL))?;
        let cond = found.Resolve(&cond, SQRO_DONT_SPLIT_WORDS, Some(&windows::Win32::System::SystemInformation::GetLocalTime())).unwrap_or(cond);
        let make: ISearchFolderItemFactory = CoCreateInstance(&SearchFolderItemFactory, None, CLSCTX_INPROC_SERVER)?;
        make.SetScope(&array(std::slice::from_ref(below))?)?;
        make.SetCondition(&cond)?;
        make.SetDisplayName(&HSTRING::from(words))?;
        Ok(Id::made(make.GetIDList()?))
    }
}

/// A picture of it: what is in it, or its icon. `None` while there is none to be had.
pub fn picture(e: &Entry, px: u32) -> Option<Pixels> {
    let own = |p: &str| std::fs::read(std::path::Path::new(p).join("desktop.ini")).is_ok_and(|b| String::from_utf8_lossy(&b).replace('\0', "").contains("Icon"));
    if e.folder && !e.archive && e.path.as_ref().is_some_and(|p| p.len() > 3 && !own(p)) {
        static FOLDER: OnceLock<Option<Pixels>> = OnceLock::new();
        return FOLDER.get_or_init(|| image::decode(desk::FOLDER, 256).ok()).as_ref().map(|p| p.clone().shrink(px.min(256), px.min(256)));
    }
    unsafe {
        let f: IShellItemImageFactory = e.id.item().ok()?;
        let how = if px <= 32 { SIIGBF_ICONONLY } else { SIIGBF_RESIZETOFIT };
        // While another thread fetches the same icon there is none yet.
        let b = (0..40).find_map(|n| match f.GetImage(SIZE { cx: px as i32, cy: px as i32 }, how) {
            Err(e) if e.code() == HRESULT(0x8000_000A_u32 as i32) && n < 39 => {
                std::thread::sleep(std::time::Duration::from_millis(25));
                None
            }
            r => Some(r.ok()),
        })??;
        let p = image::from_hbitmap(b);
        let _ = DeleteObject(b.into());
        p
    }
}
/// What only the file itself knows, in the order of `Sort::inside`. Takes a moment, as it has to be opened.
pub fn inside(e: &Entry) -> [String; 4] {
    use std::os::windows::fs::MetadataExt;
    let away = (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_OPEN | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS).0;
    // What lies in a cloud would be fetched for this.
    let here = e.path.as_ref().and_then(|p| std::fs::metadata(p).ok()).is_some_and(|m| m.file_attributes() & away == 0);
    let Some(i) = here.then(|| e.id.item::<IShellItem2>().ok()).flatten() else { return Default::default() };
    unsafe {
        let text = |key: &PROPERTYKEY| {
            let t = i.GetProperty(key).and_then(|v| PSFormatForDisplayAlloc(key, &v, PDFF_DEFAULT)).map(take).unwrap_or_default();
            t.replace(['\u{200e}', '\u{200f}', '\u{202a}', '\u{202c}'], "")
        };
        let mut size = text(&PKEY_Image_Dimensions);
        if let (true, Ok(w), Ok(h)) = (size.is_empty(), i.GetUInt32(&PKEY_Video_FrameWidth), i.GetUInt32(&PKEY_Video_FrameHeight)) {
            size = format!("{w} x {h}");
        }
        [size, text(&PKEY_Media_Duration), text(&PKEY_Title), text(&PKEY_Music_Artist)]
    }
}
/// What Windows tells about a file beside its picture: names and values.
pub fn details(id: &Id) -> Vec<(String, String)> {
    unsafe {
        let read = || -> Result<Vec<(String, String)>> {
            let i: IShellItem2 = id.item()?;
            let list: IPropertyDescriptionList = i.GetPropertyDescriptionList(&PKEY_PropList_PreviewDetails)?;
            let mut out = vec![];
            for n in 0..list.GetCount()? {
                let d: IPropertyDescription = list.GetAt(n)?;
                let mut key = PROPERTYKEY::default();
                d.GetPropertyKey(&mut key)?;
                let Ok(v) = i.GetProperty(&key) else { continue };
                let (Ok(name), Ok(text)) = (d.GetDisplayName().map(take), d.FormatForDisplay(&v, PDFF_DEFAULT).map(take)) else { continue };
                let text = text.replace(['\u{200e}', '\u{200f}'], "");
                if !text.is_empty() && !name.is_empty() {
                    out.push((name, text));
                }
            }
            Ok(out)
        };
        read().unwrap_or_default()
    }
}

fn array(ids: &[Id]) -> Result<IShellItemArray> {
    let p: Vec<_> = ids.iter().map(|i| i.ptr()).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&p) }
}
/// Do something from the menu of these files, or of the folder they are in if there are none.
pub fn command(h: HWND, at: &Id, ids: &[Id], verb: PCSTR, shift: bool) -> Result<()> {
    desk::invoke(h, &menu_of(h, at, ids)?, verb, shift)
}
fn menu_of(h: HWND, at: &Id, ids: &[Id]) -> Result<IContextMenu> {
    unsafe {
        match ids {
            [] => at.folder()?.CreateViewObject(h),
            _ => array(ids)?.BindToHandler(None, &BHID_SFUIObject),
        }
    }
}
pub fn menu(h: HWND, at: &Id, ids: &[Id], place: (i32, i32), more: bool, own: &mut dyn FnMut(&str) -> bool) -> Result<()> {
    let flags = if ids.is_empty() { CMF_NORMAL } else { CMF_CANRENAME | CMF_EXPLORE } | if more { CMF_EXTENDEDVERBS } else { 0 };
    desk::choose(h, &menu_of(h, at, ids)?, flags, place, own)
}
/// Start or open it with whatever it belongs to.
pub fn open(id: &Id) {
    let (id, dir) = (id.clone(), id.parent().and_then(|p| p.path()).unwrap_or_default());
    let busy = crate::fileops::Busy::new();
    crate::util::thread("open", move || unsafe {
        let _busy = busy;
        let dir = HSTRING::from(dir);
        let mut i = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST | SEE_MASK_NOASYNC,
            lpIDList: id.ptr() as _,
            lpDirectory: PCWSTR(dir.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // Windows says itself what went wrong.
        let _ = ShellExecuteExW(&mut i);
    });
}
/// Start a program in a folder, as somebody types it: its name, and whatever it is given.
pub fn start(line: &str, dir: &str) -> bool {
    let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
    unsafe { ShellExecuteW(None, None, &HSTRING::from(name), &HSTRING::from(rest), &HSTRING::from(dir), SW_SHOWNORMAL) }.0 as isize > 32
}
/// What somebody typed as an address. A folder is the answer; a file is opened, and so is a program.
pub fn visit(typed: &str, dir: Option<String>) -> Result<Option<Id>> {
    let typed = expand(typed.trim().trim_matches('"'));
    let dir = dir.unwrap_or_default();
    // Its name is enough for something in this folder.
    let near = std::path::Path::new(&dir).join(&typed);
    let near = !dir.is_empty() && !typed.is_empty() && !typed.contains(':') && !typed.starts_with('\\') && near.exists();
    let id = if near { Id::parse(&format!("{}\\{typed}", dir.trim_end_matches('\\'))) } else { Id::parse(&typed) };
    match id {
        Ok(i) if i.is_folder() => Ok(Some(i)),
        Ok(i) => {
            open(&i);
            Ok(None)
        }
        Err(e) if typed.is_empty() || !start(&typed, &dir) => Err(e),
        Err(_) => Ok(None),
    }
}
fn expand(s: &str) -> String {
    let mut buf = [0u16; 2048];
    match unsafe { windows::Win32::System::Environment::ExpandEnvironmentStringsW(&HSTRING::from(s), Some(&mut buf)) } as usize {
        1..=2048 => crate::util::text(&buf),
        _ => s.into(),
    }
}
/// Do our own windows show folders?
pub static OURS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Open a window of ours: on a folder, or with this file chosen in its folder.
pub fn window(path: &str, choose: bool) -> bool {
    let path = if choose { format!("/select,{path}") } else { path.to_string() };
    std::env::current_exe().is_ok_and(|e| std::process::Command::new(e).args(["--files", &path]).spawn().is_ok())
}
/// Do our own windows play videos and music, and show pictures?
pub static PLAYS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Play or show these in a window of ours, if that is wanted and it can. With one alone its folder goes on behind it.
pub fn play(paths: &[String]) -> bool {
    PLAYS.load(std::sync::atomic::Ordering::Relaxed)
        && !paths.is_empty()
        && paths.iter().all(|p| smooth_core::play::kind(p).is_some() && std::path::Path::new(p).is_file())
        && std::env::current_exe().is_ok_and(|e| std::process::Command::new(e).arg("--play").args(paths).spawn().is_ok())
}
/// The name to change. An ending that Windows hides is not in it.
pub fn editable(e: &Entry) -> String {
    e.id.named(SIGDN_PARENTRELATIVEEDITING).unwrap_or_else(|_| e.name.clone())
}
/// Its name with the ending that may be hidden. A drive has a label instead of one, and what is on a phone has no path.
pub fn file_name(e: &Entry) -> String {
    let file = e.path.as_ref().filter(|p| p.len() > 3).and_then(|p| Some(std::path::Path::new(p).file_name()?.to_string_lossy().into_owned()));
    file.unwrap_or_else(|| editable(e))
}
/// The whole name when this was typed; `None` if nothing changes.
pub fn full_name(e: &Entry, typed: &str) -> Option<String> {
    crate::rename::full(&file_name(e), &editable(e), typed)
}
/// Drag these until the button is let go. Whoever takes them does the rest.
pub fn drag(h: HWND, ids: &[Id]) -> Result<()> {
    unsafe {
        let data: IDataObject = array(ids)?.BindToHandler(None, &BHID_DataObject)?;
        SHDoDragDrop(Some(h), &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK).map(|_| ())
    }
}
/// A folder on a disk; an archive is none, though it can be opened like one.
pub fn is_dir(id: &Id) -> bool {
    id.path().is_some_and(|p| std::path::Path::new(&p).is_dir())
}
/// Who takes what is dropped on it.
pub fn takes(h: HWND, id: &Id) -> Option<IDropTarget> {
    unsafe { id.handler(&BHID_SFUIObject).or_else(|_| id.folder()?.CreateViewObject(h)) }.ok()
}

/// Tells when something in a folder changes, until it is let go.
pub struct Watch {
    stop: Option<isize>,
    register: u32,
}
impl Watch {
    pub fn new(id: &Id, h: HWND, message: u32) -> Watch {
        unsafe {
            // Windows knows about places without a path. On a disk the disk itself says more, also without Explorer.
            let e = SHChangeNotifyEntry { pidl: id.ptr() as _, fRecursive: false.into() };
            let register = SHChangeNotifyRegister(h, SHCNRF_ShellLevel | SHCNRF_InterruptLevel, SHCNE_ALLEVENTS.0 as i32, message, 1, &e);
            let mut w = Watch { stop: None, register };
            let Some(path) = id.path().filter(|_| is_dir(id)) else { return w };
            let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let Ok(change) = FindFirstChangeNotificationW(&HSTRING::from(path), false, what) else { return w };
            let Ok(stop) = CreateEventW(None, true, false, None) else {
                let _ = FindCloseChangeNotification(change);
                return w;
            };
            w.stop = Some(stop.0 as isize);
            let (stop, change, h) = (stop.0 as isize, change.0 as isize, crate::util::id(h));
            std::thread::spawn(move || {
                let (stop, change) = (HANDLE(stop as _), HANDLE(change as _));
                while WaitForMultipleObjects(&[stop, change], false, INFINITE).0 == WAIT_OBJECT_0.0 + 1 {
                    let _ = PostMessageW(Some(crate::util::hwnd(h)), message, WPARAM(0), LPARAM(0));
                    // Many changes at once are one. A folder that is gone changes all the time.
                    if FindNextChangeNotification(change).is_err() || WaitForSingleObject(stop, 150) == WAIT_OBJECT_0 {
                        break;
                    }
                }
                let _ = FindCloseChangeNotification(change);
                // Whoever watches still holds it, even when the folder is gone.
                WaitForSingleObject(stop, INFINITE);
                let _ = CloseHandle(stop);
            });
            w
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            if self.register != 0 {
                let _ = SHChangeNotifyDeregister(self.register);
            }
            // The thread closes it.
            if let Some(s) = self.stop {
                let _ = SetEvent(HANDLE(s as _));
            }
        }
    }
}

/// Whether hidden files and the endings of names are shown. These are the settings of Windows itself.
pub fn shows() -> (bool, bool) {
    let mut s = SHELLSTATEA::default();
    unsafe { SHGetSetSettings(Some(&mut s), SSF_SHOWALLOBJECTS | SSF_SHOWEXTENSIONS, false) };
    (s._bitfield1 & 1 != 0, s._bitfield1 & 2 != 0)
}
pub fn set_shows(hidden: bool, endings: bool) {
    // 1 shows them and 2 does not.
    let _ = crate::util::reg_set_u32(windows::Win32::System::Registry::HKEY_CURRENT_USER, ADVANCED, "Hidden", if hidden { 1 } else { 2 });
    let _ = crate::util::reg_set_u32(windows::Win32::System::Registry::HKEY_CURRENT_USER, ADVANCED, "HideFileExt", !endings as u32);
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn all(id: &Id) -> Result<Vec<Entry>> {
        let mut v = vec![];
        read(id, true, &mut |e| {
            v.extend(e);
            true
        })?;
        Ok(v)
    }
    fn in_com<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::spawn(|| {
            unsafe { OleInitialize(None).unwrap() };
            f()
        })
        .join()
        .unwrap()
    }
    #[test]
    fn a_folder_knows_what_is_in_it() {
        in_com(|| {
            let dir = std::env::temp_dir().join(format!("lasur-folder-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            std::fs::write(dir.join("a10.txt"), "1234").unwrap();
            std::fs::write(dir.join("a9.txt"), "").unwrap();
            let id = Id::parse(&dir.to_string_lossy()).unwrap();
            assert_eq!(id.parent().unwrap().key(), Id::parse(&std::env::temp_dir().to_string_lossy()).unwrap().key());
            let mut v = all(&id).unwrap();
            v.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| compare(&a.name, &b.name)));
            assert_eq!(v.iter().map(|e| (e.folder, e.size)).collect::<Vec<_>>(), [(true, None), (false, Some(0)), (false, Some(4))]);
            assert!(v.iter().all(|e| e.date > 0 && !e.kind.is_empty() && e.can_rename));
            assert_eq!((full_name(&v[2], "b").is_some_and(|n| n.starts_with('b')), full_name(&v[2], &editable(&v[2]))), (true, None));
            std::fs::remove_dir_all(&dir).unwrap();
        });
    }
    #[test]
    fn places_without_a_path_are_folders_too() {
        in_com(|| {
            let drives = all(&Id::parse(PC).unwrap()).unwrap();
            assert!(drives.iter().any(|e| e.space.is_some_and(|(free, all)| free <= all && all > 0)));
            assert!(all(&Id::parse(&format!("shell:{}", desk::BIN)).unwrap()).is_ok());
        });
    }
    /// How long things take here: `cargo test … folder_times -- --ignored --nocapture`
    #[test]
    #[ignore = "looks into this computer"]
    fn folder_times() {
        in_com(|| {
            for at in [r"C:\Windows\System32", PC, HOME, desk::BIN, "shell:Downloads"] {
                let t = Instant::now();
                let v = Id::parse(at).and_then(|i| all(&i));
                println!("{at}: {:?} after {:?}", v.as_ref().map(|v| (v.len(), v.iter().filter(|e| e.folder).count())), t.elapsed());
            }
            let dir = std::env::temp_dir().join(format!("lasur-search-{}", std::process::id()));
            std::fs::create_dir_all(dir.join("tief")).unwrap();
            std::fs::write(dir.join("tief").join("nadel7.txt"), "x").unwrap();
            let id = Id::parse(&dir.to_string_lossy()).unwrap();
            for words in ["nadel", "nadel7.txt", "ext:.txt"] {
                let t = Instant::now();
                let v = search(&id, words).and_then(|s| all(&s));
                println!("{words}: {:?} after {:?}", v.map(|v| v.into_iter().map(|e| (e.name, e.path, e.from)).collect::<Vec<_>>()), t.elapsed());
            }
            println!("details {:?}", details(&Id::parse(r"C:\Windows\explorer.exe").unwrap()));
            println!("{} | {} | {:?}", date_text(133_800_000_000_000_000), size_text(123456), shows());
            std::fs::remove_dir_all(&dir).unwrap();
        });
    }
    #[test]
    fn pictures_come_to_every_thread() {
        let all: Vec<Entry> = ["shell:Downloads", r"C:\Windows\win.ini", r"C:\Windows\notepad.exe", r"C:\Windows\Web"].iter().filter_map(|n| look(&Id::parse(n).ok()?).ok()).collect();
        assert!(all.len() > 1);
        let t: Vec<_> = (0..3)
            .map(|_| {
                let all = all.clone();
                std::thread::spawn(move || {
                    unsafe { OleInitialize(None).unwrap() };
                    all.iter().flat_map(|e| [18, 44].map(|px| picture(e, px).is_some())).all(|there| there)
                })
            })
            .collect();
        assert!(t.into_iter().all(|t| t.join().unwrap()));
    }
}
