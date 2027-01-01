//! A box to type a new name for a file in, right where its name stands.
use crate::apps;
use crate::desk;
use crate::util::{hwnd, id, take, text};
use std::cell::{Cell, RefCell};
use std::path::Path;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Characters no file may have in its name.
const BAD: &str = "\\/:*?\"<>|";

struct Asked {
    path: String,
    shown: String,
    tell: HWND,
    message: u32,
}
thread_local! {
    static ASKED: RefCell<Option<Asked>> = const { RefCell::new(None) };
    static ANSWER: RefCell<Option<(String, String)>> = const { RefCell::new(None) };
    static BEFORE: Cell<isize> = const { Cell::new(0) };
}

/// The name as Windows shows it. An ending it hides is not part of it, but one that would get lost is.
fn shown(path: &str) -> String {
    let file = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = apps::item(path).and_then(|i| unsafe { i.GetDisplayName(SIGDN_PARENTRELATIVEEDITING) }).map(take).unwrap_or_default();
    if !name.is_empty() && file.starts_with(&name) {
        name
    } else {
        file
    }
}
/// What the file is to be called, with the ending that was not shown. `None` when nothing changes.
pub(crate) fn full(file: &str, shown: &str, typed: &str) -> Option<String> {
    let typed: String = typed.chars().filter(|c| !BAD.contains(*c) && !c.is_control()).collect();
    let typed = typed.trim_start().trim_end_matches([' ', '.']);
    (!typed.is_empty() && typed != shown).then(|| format!("{typed}{}", file.strip_prefix(shown).unwrap_or("")))
}

/// Ask for a new name at this place on the screen. `tell` is sent the message once there is an answer.
pub fn ask(path: &str, place: RECT, scale: f32, tell: HWND, message: u32) -> Result<HWND> {
    let shown = shown(path);
    // The ending stays when somebody just types.
    let end = if Path::new(path).is_dir() { None } else { stem(&shown) };
    open(path, &shown, end, place, scale, true, tell, message)
}
/// How far the name goes without its ending.
pub fn stem(name: &str) -> Option<i32> {
    Path::new(name).file_stem().map(|s| s.to_string_lossy().encode_utf16().count() as i32)
}
/// A box for any text. The message says how it ended: 1 with Enter, 0 with Escape and 3 when somebody
/// clicked elsewhere. It is 2 whenever something was typed, 4 for the arrow up and 5 for the one down.
pub fn field(text: &str, select: Option<i32>, place: RECT, scale: f32, centered: bool, tell: HWND, message: u32) -> Result<HWND> {
    open("", text, select, place, scale, centered, tell, message)
}
/// Offer folders while somebody types.
pub fn complete(e: HWND) {
    let _ = unsafe { SHAutoComplete(e, SHACF_FILESYS_DIRS | SHACF_AUTOSUGGEST_FORCE_ON) };
}
/// What is in an open box.
pub fn typed(e: HWND) -> String {
    let mut buf = [0u16; 2048];
    unsafe { GetWindowTextW(e, &mut buf) };
    text(&buf)
}
#[allow(clippy::too_many_arguments)]
fn open(path: &str, shown: &str, select: Option<i32>, place: RECT, scale: f32, centered: bool, tell: HWND, message: u32) -> Result<HWND> {
    unsafe {
        let shown = shown.to_string();
        let root = GetAncestor(tell, GA_ROOT);
        let style = WS_POPUP | WS_BORDER | WINDOW_STYLE((if centered { ES_CENTER } else { ES_LEFT } | ES_AUTOHSCROLL) as u32);
        let (w, h) = (place.right - place.left, place.bottom - place.top);
        let e = CreateWindowExW(WS_EX_TOOLWINDOW, w!("EDIT"), &HSTRING::from(shown.as_str()), style, place.left, place.top, w, h, Some(root), None, None, None)?;
        SendMessageW(e, WM_SETFONT, Some(WPARAM(desk::font(scale).0 as usize)), Some(LPARAM(0)));
        SendMessageW(e, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(select.unwrap_or(-1) as isize)));
        ASKED.set(Some(Asked { path: path.into(), shown, tell, message }));
        BEFORE.set(SetWindowLongPtrW(e, GWLP_WNDPROC, proc as *const () as isize));
        let _ = ShowWindow(e, SW_SHOW);
        let _ = SetForegroundWindow(e);
        let _ = SetFocus(Some(e));
        Ok(e)
    }
}
/// The file and its new name.
pub fn answer() -> Option<(String, String)> {
    ANSWER.take()
}
/// Give a file a new name, so that it can be undone. Windows asks if there is one already, or if it needs more rights.
pub fn rename(h: HWND, path: &str, name: &str) -> Result<()> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(GetAncestor(h, GA_ROOT))?;
        op.SetOperationFlags(FOF_ALLOWUNDO)?;
        op.RenameItem(&apps::item(path)?, &HSTRING::from(name), None)?;
        op.PerformOperations()
    }
}
/// The colours of the box. Windows asks the window it belongs to.
pub fn colours(w: WPARAM, dark: bool) -> LRESULT {
    let (text, back) = if dark { (0xff_ffff, 0x2c_2826) } else { (0x20_1a18, 0xfa_f7f5) };
    unsafe {
        let dc = HDC(w.0 as _);
        SetTextColor(dc, COLORREF(text));
        SetBkColor(dc, COLORREF(back));
        SetDCBrushColor(dc, COLORREF(back));
        LRESULT(GetStockObject(DC_BRUSH).0 as isize)
    }
}

fn finish(e: HWND, how: usize) {
    let yes = how != 0;
    // Closing the box takes the keys away from it, and leads here again.
    let Some(a) = ASKED.take() else { return };
    unsafe {
        let typed = typed(e);
        let font = SendMessageW(e, WM_GETFONT, None, None);
        let _ = DestroyWindow(e);
        let _ = DeleteObject(HGDIOBJ(font.0 as _));
        if a.path.is_empty() {
            ANSWER.set(yes.then_some((a.path, typed)));
            let _ = PostMessageW(Some(a.tell), a.message, WPARAM(how), LPARAM(0));
            return;
        }
        let file = Path::new(&a.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if let Some(name) = full(&file, &a.shown, &typed).filter(|_| yes) {
            ANSWER.set(Some((a.path, name)));
            // Not from here: Windows may have a question, and this is in the middle of a change of focus.
            let _ = PostMessageW(Some(a.tell), a.message, WPARAM(0), LPARAM(0));
        }
    }
}
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_KEYDOWN if w.0 == VK_RETURN.0 as usize || w.0 == VK_ESCAPE.0 as usize => {
                finish(h, (w.0 == VK_RETURN.0 as usize) as usize);
                return LRESULT(0);
            }
            // In a line there is nowhere else to go; what is offered below it can be walked through.
            WM_KEYDOWN if w.0 == VK_UP.0 as usize || w.0 == VK_DOWN.0 as usize => {
                if let Some((tell, message)) = ASKED.with_borrow(|a| a.as_ref().map(|a| (a.tell, a.message))) {
                    let _ = PostMessageW(Some(tell), message, WPARAM(if w.0 == VK_UP.0 as usize { 4 } else { 5 }), LPARAM(0));
                }
            }
            WM_KILLFOCUS => {
                let at = id(h);
                let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(BEFORE.get()), h, m, w, l);
                finish(hwnd(at), 3);
                return r;
            }
            WM_CHAR if matches!(w.0, 13 | 27) => return LRESULT(0),
            WM_CHAR if ASKED.with_borrow(|a| a.as_ref().is_some_and(|a| !a.path.is_empty())) && char::from_u32(w.0 as u32).is_some_and(|c| BAD.contains(c)) => return LRESULT(0),
            WM_CHAR | WM_PASTE => {
                let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(BEFORE.get()), h, m, w, l);
                if let Some((tell, message)) = ASKED.with_borrow(|a| a.as_ref().filter(|a| a.path.is_empty()).map(|a| (a.tell, a.message))) {
                    let _ = PostMessageW(Some(tell), message, WPARAM(2), LPARAM(0));
                }
                return r;
            }
            _ => {}
        }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(BEFORE.get()), h, m, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endings_are_kept() {
        assert_eq!(full("Spiel.lnk", "Spiel", "Neues Spiel").as_deref(), Some("Neues Spiel.lnk"));
        assert_eq!(full("a.txt", "a.txt", "b.md").as_deref(), Some("b.md"));
        assert_eq!(full("a.txt", "a", " c:\\d?. ").as_deref(), Some("cd.txt"));
        for typed in ["", "  ", "..", "a", "a."] {
            assert_eq!(full("a.txt", "a", typed), None, "{typed:?}");
        }
    }
    /// On a desktop of its own, which nobody sees.
    #[test]
    fn a_file_gets_the_name_that_was_typed() {
        use windows::Win32::System::StationsAndDesktops::*;
        const DONE: u32 = WM_APP + 2;
        let dir = std::env::temp_dir().join(format!("lasur-rename-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Ordner")).unwrap();
        ["a.txt", "b.lnk"].iter().for_each(|f| std::fs::write(dir.join(f), "x").unwrap());
        let at = dir.clone();
        std::thread::spawn(move || unsafe {
            let d = CreateDesktopW(w!("LeisteRename"), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            windows::Win32::System::Ole::OleInitialize(None).unwrap();
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), None, WS_POPUP, 0, 0, 300, 300, None, None, None, None).unwrap();
            for (file, end) in [("a.txt", true), ("b.lnk", true), ("Ordner", true), ("Ordner2", false)] {
                let path = at.join(file).to_string_lossy().into_owned();
                let e = ask(&path, RECT { left: 0, top: 0, right: 90, bottom: 24 }, 1.0, h, DONE).unwrap();
                let shown = ASKED.with_borrow(|a| a.as_ref().unwrap().shown.clone());
                let typed = shown.replacen(shown.split('.').next().unwrap(), &format!("{}2", shown.split('.').next().unwrap()), 1);
                SetWindowTextW(e, &HSTRING::from(typed)).unwrap();
                SendMessageW(e, WM_KEYDOWN, Some(WPARAM(if end { VK_RETURN } else { VK_ESCAPE }.0 as usize)), None);
                assert!(!IsWindow(Some(e)).as_bool());
                let Some((p, name)) = answer() else {
                    assert!(!end);
                    continue;
                };
                assert!(end && p == path);
                rename(h, &p, &name).unwrap();
            }
        })
        .join()
        .unwrap();
        let mut v: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(v, ["Ordner2", "a2.txt", "b2.lnk"]);
    }
}
