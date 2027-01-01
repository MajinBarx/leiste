//! Dragging files from the desktop, onto it, and onto what lies there. What happens to them is up to Windows: every folder,
//! the bin and every program knows what to do with what is dropped on it.
use crate::folder::{self, Id};
use crate::util::take;
use crate::{alone, desk};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{CoCreateInstance, IDataObject, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::*;

thread_local!(static OWN: Cell<bool> = const { Cell::new(false) });
/// Whether what is being dragged are our own icons.
pub fn own() -> bool {
    OWN.get()
}
/// Drag these files until the button is let go. If somebody else moves them, they do so themselves: nothing is deleted here.
pub fn start(h: HWND, paths: &[String]) -> Result<()> {
    unsafe {
        let data: IDataObject = desk::object(h, paths)?;
        OWN.set(true);
        let r = SHDoDragDrop(Some(h), &data, None::<&IDropSource>, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
        OWN.set(false);
        r.map(|_| ())
    }
}

/// Whether these files already lie in one of the folders.
fn lie_in(data: &IDataObject, dirs: &[PathBuf]) -> bool {
    unsafe {
        let first = SHCreateShellItemArrayFromDataObject::<_, IShellItemArray>(data).and_then(|a| a.GetItemAt(0)).and_then(|i| i.GetDisplayName(SIGDN_FILESYSPATH));
        first.is_ok_and(|p| Path::new(&take(p)).parent().is_some_and(|p| dirs.iter().any(|d| d.as_os_str().eq_ignore_ascii_case(p))))
    }
}

/// Who gets what is dropped here.
#[derive(Clone, Default)]
struct Over {
    icon: Option<usize>,
    takes: Option<IDropTarget>,
    /// The icon itself, not the desktop below it.
    itself: bool,
}
#[implement(IDropTarget)]
struct Target {
    view: HWND,
    data: RefCell<Option<IDataObject>>,
    /// The files come from the desktop, by way of another window.
    here: Cell<bool>,
    /// `None` until something is dragged over the desktop.
    over: RefCell<Option<Over>>,
    helper: Option<IDropTargetHelper>,
}
impl Target_Impl {
    /// It is somewhere else, or other keys are held down. `effect` is what may be done, and becomes what would be.
    fn at(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: &mut DROPEFFECT) -> Result<()> {
        unsafe {
            let mut p = POINT { x: pt.x, y: pt.y };
            let _ = ScreenToClient(self.view, &mut p);
            let under = alone::drag_over(self.view, (p.x, p.y));
            let icon = under.as_ref().map(|u| u.0);
            let before = self.over.borrow().clone();
            let over = match before {
                Some(o) if o.icon == icon => {
                    if let Some(t) = &o.takes {
                        t.DragOver(keys, *pt, effect)?;
                    }
                    o
                }
                before => {
                    if let Some(t) = before.and_then(|o| o.takes) {
                        let _ = t.DragLeave();
                    }
                    let allowed = *effect;
                    let data = self.data.borrow().clone();
                    let enter = |t: IDropTarget| {
                        *effect = allowed;
                        t.DragEnter(data.as_ref(), keys, *pt, effect).ok().map(|()| t)
                    };
                    // Files that take nothing count as the desktop they lie on.
                    let takes = under.and_then(|(_, path)| desk::object::<IDropTarget>(self.view, &[path]).ok());
                    let itself = takes.is_some();
                    let takes = takes.or_else(|| if own() { None } else { SHGetDesktopFolder().and_then(|d| d.CreateViewObject(self.view)).ok() });
                    Over { icon, takes: takes.and_then(enter), itself }
                }
            };
            if over.takes.is_none() {
                // Our own icons only get another place.
                *effect = if own() { DROPEFFECT_MOVE } else { DROPEFFECT_NONE };
            }
            // Windows would complain that they are there already.
            if !over.itself && self.here.get() && *effect == DROPEFFECT_MOVE {
                *effect = DROPEFFECT_NONE;
            }
            alone::mark(self.view, icon.filter(|_| over.itself && over.takes.is_some() && *effect != DROPEFFECT_NONE));
            *self.over.borrow_mut() = Some(over);
            Ok(())
        }
    }
    fn end(&self) -> Option<Over> {
        self.data.take();
        alone::mark(self.view, None);
        self.over.take()
    }
    /// The picture beside the pointer. Our own icons move themselves.
    fn picture(&self) -> Option<&IDropTargetHelper> {
        self.helper.as_ref().filter(|_| !own())
    }
}
fn on_screen(p: &POINTL) -> POINT {
    POINT { x: p.x, y: p.y }
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        *self.data.borrow_mut() = d.cloned();
        self.here.set(!own() && d.as_ref().is_some_and(|d| lie_in(d, &desk::dirs())));
        self.over.take();
        let r = self.at(keys, pt, effect);
        if let Some(h) = self.picture() {
            let _ = unsafe { h.DragEnter(self.view, d.as_ref(), &on_screen(pt), *effect) };
        }
        r
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        let r = self.at(keys, pt, effect);
        if let Some(h) = self.picture() {
            let _ = unsafe { h.DragOver(&on_screen(pt), *effect) };
        }
        r
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = self.picture() {
            let _ = unsafe { h.DragLeave() };
        }
        if let Some(t) = self.end().and_then(|o| o.takes) {
            let _ = unsafe { t.DragLeave() };
        }
        alone::drag_away(self.view);
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        let allowed = *effect;
        self.at(keys, pt, effect)?;
        if let Some(h) = self.picture() {
            let _ = unsafe { h.Drop(d.as_ref(), &on_screen(pt), *effect) };
        }
        match self.end().and_then(|o| o.takes) {
            Some(t) if *effect == DROPEFFECT_NONE => unsafe { t.DragLeave() },
            Some(t) => {
                *effect = allowed;
                unsafe { t.Drop(d.as_ref(), keys, *pt, effect) }
            }
            None => {
                if own() {
                    alone::drop_icons(self.view);
                }
                // Nothing has happened to the files.
                *effect = DROPEFFECT_NONE;
                Ok(())
            }
        }
    }
}
/// From now on files can be dropped on the desktop.
pub fn accept(view: HWND) {
    unsafe {
        let _ = RegisterDragDrop(view, &target(view));
    }
}
fn target(view: HWND) -> IDropTarget {
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
    Target { view, data: Default::default(), here: Cell::new(false), over: Default::default(), helper }.into()
}

/// A window with files: what lies where, and what happens to files that are dropped there.
pub trait Ground {
    /// Whose place it is at a point of the window. Asked again and again while something is held over it.
    fn under(&self, at: (i32, i32)) -> Option<Id>;
    fn mark(&self, on: Option<Id>);
    /// Files from a disk to a folder on a disk, so that it can be taken back.
    fn take(&self, what: Vec<Id>, to: Id, moved: bool);
}
#[implement(IDropTarget)]
struct Files {
    view: HWND,
    ground: Box<dyn Ground>,
    data: RefCell<Option<IDataObject>>,
    over: RefCell<Option<(Id, Option<IDropTarget>)>>,
    right: Cell<bool>,
    helper: Option<IDropTargetHelper>,
}
impl Files_Impl {
    fn at(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: &mut DROPEFFECT) -> Result<()> {
        unsafe {
            let mut p = on_screen(pt);
            let _ = ScreenToClient(self.view, &mut p);
            let under = self.ground.under((p.x, p.y));
            let before = self.over.take();
            let now = match (before, under) {
                (Some((id, t)), Some(u)) if id == u => {
                    match &t {
                        Some(t) => t.DragOver(keys, *pt, effect)?,
                        None => *effect = DROPEFFECT_NONE,
                    }
                    Some((id, t))
                }
                (before, under) => {
                    if let Some(t) = before.and_then(|b| b.1) {
                        let _ = t.DragLeave();
                    }
                    let allowed = *effect;
                    *effect = DROPEFFECT_NONE;
                    let data = self.data.borrow().clone();
                    under.map(|id| {
                        let t = folder::takes(self.view, &id).filter(|t| {
                            *effect = allowed;
                            t.DragEnter(data.as_ref(), keys, *pt, effect).is_ok()
                        });
                        (id, t)
                    })
                }
            };
            // They are there already.
            if *effect == DROPEFFECT_MOVE && now.as_ref().is_some_and(|n| self.already(&n.0)) {
                *effect = DROPEFFECT_NONE;
            }
            self.ground.mark(now.as_ref().filter(|n| n.1.is_some() && *effect != DROPEFFECT_NONE).map(|n| n.0.clone()));
            *self.over.borrow_mut() = now;
            Ok(())
        }
    }
    fn already(&self, at: &Id) -> bool {
        let dir = at.path().map(PathBuf::from);
        dir.is_some_and(|d| self.data.borrow().as_ref().is_some_and(|x| lie_in(x, &[d])))
    }
    fn end(&self) -> Option<(Id, Option<IDropTarget>)> {
        self.data.take();
        self.ground.mark(None);
        self.over.take()
    }
}
impl IDropTarget_Impl for Files_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        *self.data.borrow_mut() = d.cloned();
        self.over.take();
        self.right.set(keys.0 & 2 != 0);
        let r = self.at(keys, pt, effect);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragEnter(self.view, d.as_ref(), &on_screen(pt), *effect) };
        }
        r
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        self.right.set(keys.0 & 2 != 0);
        let r = self.at(keys, pt, effect);
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragOver(&on_screen(pt), *effect) };
        }
        r
    }
    fn DragLeave(&self) -> Result<()> {
        if let Some(h) = &self.helper {
            let _ = unsafe { h.DragLeave() };
        }
        if let Some(t) = self.end().and_then(|o| o.1) {
            let _ = unsafe { t.DragLeave() };
        }
        Ok(())
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let effect = unsafe { &mut *effect };
        let allowed = *effect;
        self.at(keys, pt, effect)?;
        if let Some(h) = &self.helper {
            let _ = unsafe { h.Drop(d.as_ref(), &on_screen(pt), *effect) };
        }
        let Some((to, Some(t))) = self.end() else {
            *effect = DROPEFFECT_NONE;
            return Ok(());
        };
        unsafe {
            if *effect == DROPEFFECT_NONE {
                return t.DragLeave();
            }
            // With the right button Windows asks what is to be done, and only it can do some of that.
            let ours = !self.right.get() && matches!(*effect, DROPEFFECT_COPY | DROPEFFECT_MOVE) && folder::is_dir(&to);
            if let Some(files) = d.as_ref().filter(|_| ours).and_then(crate::fileops::files_in) {
                t.DragLeave()?;
                self.ground.take(files, to, *effect == DROPEFFECT_MOVE);
                // Whoever dragged them here must not delete them: they are moved by us.
                *effect = DROPEFFECT_NONE;
                return Ok(());
            }
            *effect = allowed;
            t.Drop(d.as_ref(), keys, *pt, effect)
        }
    }
}
/// From now on files can be dropped on a window with files.
pub fn accept_files(view: HWND, ground: Box<dyn Ground>) -> Result<()> {
    unsafe { RegisterDragDrop(view, &files_target(view, ground)) }
}
fn files_target(view: HWND, ground: Box<dyn Ground>) -> IDropTarget {
    let helper = unsafe { CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER) }.ok();
    Files { view, ground, data: Default::default(), over: Default::default(), right: Cell::new(false), helper }.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::System::StationsAndDesktops::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// On a desktop of its own, which nobody sees. Nothing is dropped on the real one, only held over it.
    #[test]
    fn a_file_goes_into_the_folder_it_is_dropped_on() {
        const BUTTON: MODIFIERKEYS_FLAGS = MODIFIERKEYS_FLAGS(1);
        let dir = std::env::temp_dir().join(format!("lasur-drag-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Ordner")).unwrap();
        ["a.txt", "b.txt", "c.txt"].iter().for_each(|f| std::fs::write(dir.join(f), f).unwrap());
        let at = dir.clone();
        std::thread::spawn(move || unsafe {
            let d = CreateDesktopW(w!("LeisteDrag"), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            OleInitialize(None).unwrap();
            let h = CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), None, WS_POPUP, 0, 0, 400, 400, None, None, None, None).unwrap();
            let path = |f: &str| at.join(f).to_string_lossy().into_owned();
            // A folder, a file that takes nothing, and one that is dragged.
            let spots = alone::test_icons(&[&path("Ordner"), &path("a.txt"), &path("b.txt")]);
            let spot = |i: usize| POINTL { x: spots[i].0, y: spots[i].1 };
            let free = POINTL { x: 350, y: 350 };
            let all = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            let t = target(h);

            // From somewhere else: the folder lights up, a file does not, and the desktop would take it.
            let data: IDataObject = desk::object(h, &[path("c.txt")]).unwrap();
            // Windows writes the path out, the folder for temporary files may be shortened.
            let long = PathBuf::from(take(crate::apps::item(&at.to_string_lossy()).unwrap().GetDisplayName(SIGDN_FILESYSPATH).unwrap()));
            assert!(lie_in(&data, &[at.join("Ordner"), long]) && !lie_in(&data, &[at.join("Ordner")]));
            let mut e = all;
            t.DragEnter(&data, BUTTON, spot(0), &mut e).unwrap();
            assert_eq!((e, alone::test_state().0), (DROPEFFECT_MOVE, Some(0)));
            for p in [spot(1), free] {
                e = all;
                t.DragOver(BUTTON, p, &mut e).unwrap();
                assert!(e != DROPEFFECT_NONE);
                assert_eq!(alone::test_state().0, None);
            }
            t.DragLeave().unwrap();
            e = all;
            t.DragEnter(&data, BUTTON, spot(0), &mut e).unwrap();
            e = all;
            t.Drop(&data, BUTTON, spot(0), &mut e).unwrap();

            // Our own: they move along, go back when they leave, and do not take themselves.
            let data: IDataObject = desk::object(h, &[path("b.txt")]).unwrap();
            alone::test_press(h, spots[2]);
            OWN.set(true);
            e = all;
            t.DragEnter(&data, BUTTON, free, &mut e).unwrap();
            assert_eq!((e, alone::test_state()), (DROPEFFECT_MOVE, (None, (350 - spots[2].0, 350 - spots[2].1))));
            t.DragLeave().unwrap();
            assert_eq!(alone::test_state(), (None, (0, 0)));
            e = all;
            t.DragEnter(&data, BUTTON, spot(0), &mut e).unwrap();
            assert_eq!((e, alone::test_state().0), (DROPEFFECT_MOVE, Some(0)));
            e = all;
            t.Drop(&data, BUTTON, spot(0), &mut e).unwrap();
            OWN.set(false);

            // Windows does it on the side.
            let since = Instant::now();
            while (at.join("b.txt").exists() || at.join("c.txt").exists()) && since.elapsed() < Duration::from_secs(10) {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
        .join()
        .unwrap();
        let there = |f: &str| dir.join(f).exists();
        let now = (there("a.txt"), there("b.txt"), there("c.txt"), there("Ordner/b.txt"), there("Ordner/c.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(now, (true, false, false, true, true));
    }
}
