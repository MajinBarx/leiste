//! Copying, moving, renaming and deleting by way of Windows, with its questions and its progress. What was done is written
//! down on the way, so that it can be taken back: the undo of Windows belongs to the windows of Explorer.
use crate::folder::Id;
use crate::util::take;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::*;
use windows::Win32::UI::Shell::*;

/// What takes back one thing that was done.
#[derive(Clone, Debug)]
enum Step {
    Move { now: Id, home: Id, name: String },
    Rename { now: Id, name: String },
    Delete(Id),
}
#[derive(Clone, Debug)]
pub enum Job {
    Copy(Vec<Id>, Id),
    Move(Vec<Id>, Id),
    /// Into the bin, or for good.
    Delete(Vec<Id>, bool),
    Rename(Vec<(Id, String)>),
    NewFolder(Id, String),
    Back(Done),
}
#[derive(Clone, Debug, Default)]
pub struct Done {
    steps: Vec<Step>,
    /// What is there now that was not before.
    pub made: Vec<Id>,
    /// The new things want a name of their own.
    pub ask: bool,
}
impl Done {
    pub fn can_undo(&self) -> bool {
        !self.steps.is_empty()
    }
}

#[implement(IFileOperationProgressSink)]
struct Notes(Rc<RefCell<Done>>);
fn id(i: &Ref<IShellItem>) -> Option<Id> {
    Id::from_item(i.as_ref()?)
}
fn name(i: &Ref<IShellItem>) -> Option<String> {
    unsafe { i.as_ref()?.GetDisplayName(SIGDN_PARENTRELATIVEPARSING) }.ok().map(take)
}
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Notes_Impl {
    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(name), Some(now)) = (hr.is_ok(), name(&i), id(&new)) {
            let mut d = self.0.borrow_mut();
            d.made.push(now.clone());
            d.steps.push(Step::Rename { now, name });
        }
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(name), Some(home), Some(now)) = (hr.is_ok(), name(&i), id(&i).and_then(|i| i.parent()), id(&new)) {
            let mut d = self.0.borrow_mut();
            d.made.push(now.clone());
            d.steps.push(Step::Move { now, home, name });
        }
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(now)) = (hr.is_ok(), id(&new)) {
            let mut d = self.0.borrow_mut();
            d.made.push(now.clone());
            d.steps.push(Step::Delete(now));
        }
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    /// `new` is what it became in the bin; there is none when it is gone for good.
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(name), Some(home), Some(now)) = (hr.is_ok(), name(&i), id(&i).and_then(|i| i.parent()), id(&new)) {
            self.0.borrow_mut().steps.push(Step::Move { now, home, name });
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(now)) = (hr.is_ok(), id(&new)) {
            let mut d = self.0.borrow_mut();
            d.made.push(now.clone());
            d.steps.push(Step::Delete(now));
        }
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

/// Needs a thread with OLE. Comes back when it is over; what was left out or failed is not in the answer.
pub fn run(h: HWND, job: &Job) -> Result<Done> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(h)?;
        // Into the bin without asking, as Windows does. It still asks when something would not fit in there.
        const QUIET: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_WANTNUKEWARNING.0);
        let flags = match job {
            Job::Delete(_, false) => QUIET,
            Job::Delete(_, true) => FILEOPERATION_FLAGS(0),
            // Beside itself a copy gets another name.
            Job::Copy(what, to) if what.first().and_then(|i| i.parent()).is_some_and(|p| p.key() == to.key()) => FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION | FOFX_PRESERVEFILEEXTENSIONS,
            Job::NewFolder(..) => FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION,
            Job::Back(d) if d.steps.iter().all(|s| matches!(s, Step::Delete(_))) => QUIET,
            _ => FOF_ALLOWUNDO,
        };
        op.SetOperationFlags(flags)?;
        let item = |i: &Id| i.item::<IShellItem>();
        match job {
            Job::Copy(what, to) => what.iter().try_for_each(|i| op.CopyItem(&item(i)?, &item(to)?, None, None))?,
            Job::Move(what, to) => what.iter().try_for_each(|i| op.MoveItem(&item(i)?, &item(to)?, None, None))?,
            Job::Delete(what, _) => what.iter().try_for_each(|i| op.DeleteItem(&item(i)?, None))?,
            Job::Rename(what) => what.iter().try_for_each(|(i, name)| op.RenameItem(&item(i)?, &HSTRING::from(name.as_str()), None))?,
            Job::NewFolder(at, name) => op.NewItem(&item(at)?, FILE_ATTRIBUTE_DIRECTORY.0, &HSTRING::from(name.as_str()), None, None)?,
            // The last thing first. What is no longer there cannot be taken back.
            Job::Back(d) => {
                for s in d.steps.iter().rev() {
                    let _ = match s {
                        Step::Move { now, home, name } => item(now).and_then(|n| op.MoveItem(&n, &item(home)?, &HSTRING::from(name.as_str()), None)),
                        Step::Rename { now, name } => item(now).and_then(|n| op.RenameItem(&n, &HSTRING::from(name.as_str()), None)),
                        Step::Delete(now) => item(now).and_then(|n| op.DeleteItem(&n, None)),
                    };
                }
            }
        }
        let done = Rc::new(RefCell::new(Done { ask: matches!(job, Job::NewFolder(..)), ..Default::default() }));
        let notes: IFileOperationProgressSink = Notes(done.clone()).into();
        let cookie = op.Advise(&notes)?;
        // Cancelled half way still leaves things to take back.
        let r = op.PerformOperations();
        let _ = op.Unadvise(cookie);
        let done = done.take();
        r.or_else(|e| if done.can_undo() { Ok(()) } else { Err(e) }).map(|()| done)
    }
}

static BUSY: AtomicUsize = AtomicUsize::new(0);
/// As long as there is one of these, something is still being done.
pub(crate) struct Busy;
impl Busy {
    pub fn new() -> Busy {
        BUSY.fetch_add(1, SeqCst);
        Busy
    }
}
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.fetch_sub(1, SeqCst);
    }
}
/// The program must not end while files are on their way.
pub fn busy() -> bool {
    BUSY.load(SeqCst) > 0
}
/// The same on the side, so that the window goes on living.
pub fn start(h: HWND, job: Job, then: impl FnOnce(Result<Done>) + Send + 'static) {
    let h = crate::util::id(h);
    let busy = Busy::new();
    std::thread::spawn(move || {
        let _busy = busy;
        let ole = unsafe { OleInitialize(None) };
        then(run(crate::util::hwnd(h), &job));
        if ole.is_ok() {
            unsafe { OleUninitialize() };
        }
    });
}

/// Files on the clipboard, and whether they are to be moved. Not for pieces of an archive or a mail: those have no place yet.
pub fn on_clipboard() -> Option<(Vec<Id>, bool)> {
    unsafe {
        let d = OleGetClipboard().ok()?;
        Some((files_in(&d)?, effect(&d) & DROPEFFECT_MOVE.0 != 0))
    }
}
/// `None` unless all of them are on a disk.
pub fn files_in(d: &IDataObject) -> Option<Vec<Id>> {
    unsafe {
        let a: IShellItemArray = SHCreateShellItemArrayFromDataObject(d).ok()?;
        (0..a.GetCount().ok()?).map(|n| Id::from_item(&a.GetItemAt(n).ok()?).filter(|i| i.path().is_some())).collect()
    }
}
fn effect(d: &IDataObject) -> u32 {
    unsafe {
        let format = windows::Win32::System::DataExchange::RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT);
        let f = FORMATETC { cfFormat: format as u16, dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32, ..Default::default() };
        let Ok(mut m) = d.GetData(&f) else { return 0 };
        let p = windows::Win32::System::Memory::GlobalLock(m.u.hGlobal) as *const u32;
        let v = if p.is_null() { 0 } else { *p };
        let _ = windows::Win32::System::Memory::GlobalUnlock(m.u.hGlobal);
        ReleaseStgMedium(&mut m);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a disk of its own folder; the deleted file comes back out of the bin at once.
    #[test]
    fn everything_can_be_taken_back() {
        let dir = std::env::temp_dir().join(format!("lasur-back-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("to")).unwrap();
        ["a.txt", "b.txt"].iter().for_each(|f| std::fs::write(dir.join(f), f).unwrap());
        let at = dir.clone();
        std::thread::spawn(move || {
            unsafe { OleInitialize(None).unwrap() };
            let id = |f: &str| Id::parse(&at.join(f).to_string_lossy()).unwrap();
            let there = |f: &str| at.join(f).exists();
            let go = |j: Job| run(HWND::default(), &j).unwrap();

            let d = go(Job::Rename(vec![(id("a.txt"), "c.txt".into())]));
            assert!(there("c.txt") && !there("a.txt"));
            let again = go(Job::Back(d));
            assert!(there("a.txt") && !there("c.txt"));
            go(Job::Back(go(Job::Back(again))));
            assert!(there("a.txt"));

            let d = go(Job::Rename(vec![(id("a.txt"), "x (1).txt".into()), (id("b.txt"), "x (2).txt".into())]));
            assert!(there("x (1).txt") && there("x (2).txt") && !there("a.txt") && d.made.len() == 2);
            go(Job::Back(d));
            assert_eq!([std::fs::read_to_string(at.join("a.txt")).unwrap(), std::fs::read_to_string(at.join("b.txt")).unwrap()], ["a.txt", "b.txt"]);

            let d = go(Job::Move(vec![id("a.txt"), id("b.txt")], id("to")));
            assert!(there("to/a.txt") && there("to/b.txt") && !there("a.txt") && d.made.len() == 2);
            go(Job::Back(d));
            assert!(there("a.txt") && there("b.txt") && !there("to/a.txt"));

            // Beside itself, and into a folder.
            let d = go(Job::Copy(vec![id("a.txt")], id("")));
            assert_eq!(std::fs::read_dir(&at).unwrap().count(), 4);
            let copy = d.made[0].path().unwrap();
            let again = go(Job::Back(d));
            assert!(!std::path::Path::new(&copy).exists());
            // Redone from the bin, and gone for good, so that nothing of this stays in there.
            go(Job::Back(again));
            assert!(std::path::Path::new(&copy).exists());
            std::fs::remove_file(&copy).unwrap();

            let d = go(Job::Delete(vec![id("b.txt")], false));
            assert!(!there("b.txt") && d.can_undo());
            go(Job::Back(d));
            assert_eq!(std::fs::read_to_string(at.join("b.txt")).unwrap(), "b.txt");

            let (d, e) = (go(Job::NewFolder(id(""), "Neu".into())), go(Job::NewFolder(id(""), "Neu".into())));
            assert!(there("Neu") && d.ask && e.made[0] != d.made[0]);
        })
        .join()
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
