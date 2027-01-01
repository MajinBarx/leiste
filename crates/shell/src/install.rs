//! Everything written outside the data folder: starting with Windows and the installed copy.
//! All of it belongs to the current user and can be undone.
use crate::win::{call, Call};
use smooth_core::i18n::tr;
use smooth_core::{APP, BEFORE};
use smooth_platform::{apps, taskbar, util, wins};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use windows::core::{w, Error, HSTRING};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::*;

type Done = windows::core::Result<()>;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Task Manager's switch for it.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}
fn wrong(m: impl std::fmt::Display) -> Error {
    Error::new(E_FAIL, m.to_string())
}

pub fn autostart() -> bool {
    [APP, BEFORE].iter().any(|n| {
        let off = util::reg_bytes(HKEY_CURRENT_USER, APPROVED, n).is_some_and(|b| b.first().is_some_and(|b| b & 1 != 0));
        !off && util::reg_text(HKEY_CURRENT_USER, RUN, n).is_some()
    })
}
pub fn set_autostart(on: bool) -> Done {
    start_with_windows(on.then(exe).as_deref())
}
fn start_with_windows(exe: Option<&Path>) -> Done {
    for n in [APP, BEFORE] {
        util::reg_delete(HKEY_CURRENT_USER, APPROVED, n);
        util::reg_delete(HKEY_CURRENT_USER, RUN, n);
    }
    exe.map_or(Ok(()), |e| util::reg_set_text(HKEY_CURRENT_USER, RUN, APP, &format!("\"{}\" --quiet", e.display())))
}

fn folder(var: &str, rest: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(var).unwrap_or_default()).join(rest)
}
/// Where everything of an installed copy is, by the name of the program.
struct Place(&'static str);
const NEW: Place = Place(APP);
const OLD: Place = Place(BEFORE);
impl Place {
    fn home(&self) -> PathBuf {
        folder("LOCALAPPDATA", "Programs").join(self.0)
    }
    fn exe(&self) -> PathBuf {
        self.home().join(format!("{}.exe", self.0.to_lowercase()))
    }
    fn shortcut(&self) -> PathBuf {
        folder("APPDATA", r"Microsoft\Windows\Start Menu\Programs").join(format!("{}.lnk", self.0))
    }
    fn key(&self) -> String {
        format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}", self.0)
    }
}
/// Where it is installed now, or would be.
fn here() -> Place {
    if !NEW.exe().is_file() && OLD.exe().is_file() {
        OLD
    } else {
        NEW
    }
}

pub fn installed() -> PathBuf {
    here().exe()
}
pub fn is_installed_copy() -> bool {
    same(&installed(), &exe())
}
/// The same file, however its path is written.
fn same(a: &Path, b: &Path) -> bool {
    a.canonicalize().is_ok_and(|a| b.canonicalize().is_ok_and(|b| a == b))
}
/// The version that is installed, if one is.
pub fn version() -> Option<String> {
    installed().exists().then(|| util::reg_text(HKEY_CURRENT_USER, &here().key(), "DisplayVersion")).flatten()
}
/// Whether to begin with the setup window. Somebody who has used a copy without installing it is not asked again,
/// and nobody is right after an update.
pub fn wanted(welcomed: bool) -> bool {
    asks(is_installed_copy(), installed().exists(), welcomed, crate::update::just_replaced())
}
fn asks(is_installed_copy: bool, installed: bool, welcomed: bool, updated: bool) -> bool {
    !is_installed_copy && !updated && (installed || !welcomed)
}

/// Ask the running copy to leave, and wait until its file is free.
fn stop(file: &Path) -> Done {
    call(Call::Quit);
    for _ in 0..60 {
        if !file.exists() || std::fs::OpenOptions::new().write(true).open(file).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(wrong(tr("Lasur is still running")))
}

/// Copy this program to the user's programs, with a shortcut and an entry in Installed apps.
pub fn install() -> Done {
    // Shortcuts are written by a COM object.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let to = NEW.exe();
    let copy = !same(&exe(), &to);
    if copy {
        for p in [OLD.exe(), NEW.exe()] {
            stop(&p)?;
        }
    }
    settle()?;
    if copy {
        Command::new(&to).spawn().map_err(wrong)?;
    }
    Ok(())
}
/// The settings from before the new name come along. Nothing of ours may be running.
fn move_data() -> Done {
    let (from, to) = (folder("LOCALAPPDATA", BEFORE), folder("LOCALAPPDATA", APP));
    if std::env::var_os("SMOOTH_HOME").is_none() && from.exists() && !to.exists() {
        std::fs::rename(from, to).map_err(wrong)?;
    }
    Ok(())
}
/// The first start with the new name, from the place of the old one or without being installed: take everything along.
/// Returns the program that should run from now on, if it is another one.
pub fn move_in() -> windows::core::Result<Option<PathBuf>> {
    if !same(&exe(), &OLD.exe()) {
        // Somebody may have both, and then the folder belongs to the installed copy.
        if !OLD.exe().exists() {
            move_data()?;
        }
        return Ok(None);
    }
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    settle()?;
    Ok(Some(NEW.exe()))
}
/// What is left at the old place: our own program files, and the folder if nothing else is in it. A keeper may still run from
/// there, then they go another time.
pub fn leave_old() {
    // Nothing may still be sent there by the sign-in.
    if same(&exe(), &NEW.exe()) && crate::signin::follow(&NEW.exe()).is_ok() {
        for f in std::fs::read_dir(OLD.home()).into_iter().flatten().flatten().map(|f| f.path()) {
            if wins::is_ours(&f.to_string_lossy()) || f == OLD.exe().with_extension("new.exe") {
                let _ = std::fs::remove_file(f);
            }
        }
        let _ = std::fs::remove_dir(OLD.home());
    }
}
/// Everything of an installed copy, in its place and entered. What was entered under the old name is replaced.
fn settle() -> Done {
    let (from, to) = (exe(), NEW.exe());
    move_data()?;
    let copy = !same(&from, &to);
    if copy {
        std::fs::create_dir_all(NEW.home()).map_err(wrong)?;
        // Under another name first: a file that is only half there must not be taken for the program.
        let part = to.with_extension("new.exe");
        std::fs::copy(&from, &part).and_then(|_| std::fs::rename(&part, &to)).map_err(wrong)?;
    }
    let path = to.to_string_lossy();
    apps::write_link(&NEW.shortcut(), &path, "", tr("A shell for Windows 11"))?;
    let size = to.metadata().map(|m| m.len() / 1024).unwrap_or(0) as u32;
    for (k, v) in [
        ("DisplayName", APP),
        ("DisplayVersion", env!("CARGO_PKG_VERSION")),
        ("Publisher", env!("CARGO_PKG_AUTHORS")),
        ("DisplayIcon", &path),
        ("InstallLocation", &NEW.home().to_string_lossy()),
        ("UninstallString", &format!("\"{path}\" --uninstall")),
    ] {
        util::reg_set_text(HKEY_CURRENT_USER, &NEW.key(), k, v)?;
    }
    for (k, v) in [("EstimatedSize", size), ("NoModify", 1), ("NoRepair", 1)] {
        util::reg_set_u32(HKEY_CURRENT_USER, &NEW.key(), k, v)?;
    }
    if copy {
        // From now on Windows starts the installed copy, not the downloaded one.
        if autostart() {
            start_with_windows(Some(&to))?;
        }
        crate::signin::follow(&to)?;
    }
    util::reg_delete_tree(HKEY_CURRENT_USER, &OLD.key());
    let _ = std::fs::remove_file(OLD.shortcut());
    Ok(())
}

/// After an update: *Installed apps* in Windows should show the version that is there now.
pub fn refresh() {
    let (to, key) = (installed(), here().key());
    if exe() != to || util::reg_text(HKEY_CURRENT_USER, &key, "DisplayVersion").is_none() {
        return;
    }
    let size = to.metadata().map(|m| m.len() / 1024).unwrap_or(0) as u32;
    let _ = util::reg_set_text(HKEY_CURRENT_USER, &key, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    if util::reg_text(HKEY_CURRENT_USER, REGISTERED, "Lasur").is_some() {
        let _ = offer_browser();
    }
    let _ = util::reg_set_u32(HKEY_CURRENT_USER, &key, "EstimatedSize", size);
}

/// What Windows wants to know before the user can choose our browser there. Choosing is up to them.
const CLIENT: &str = r"Software\Clients\StartMenuInternet\Lasur";
const PAGES: &str = r"Software\Classes\LasurURL";
const REGISTERED: &str = r"Software\RegisteredApplications";
pub fn offer_browser() -> windows::core::Result<()> {
    let set = |path: &str, name: &str, v: &str| util::reg_set_text(HKEY_CURRENT_USER, path, name, v);
    let exe = exe();
    let (run, icon) = (format!("\"{}\" --browse", exe.display()), format!("{},0", exe.display()));
    let can = format!(r"{CLIENT}\Capabilities");
    set(CLIENT, "", "Lasur Browser")?;
    set(&format!(r"{CLIENT}\DefaultIcon"), "", &icon)?;
    set(&format!(r"{CLIENT}\shell\open\command"), "", &run)?;
    set(&can, "ApplicationName", "Lasur Browser")?;
    set(&can, "ApplicationDescription", "Lasur Browser")?;
    set(&can, "ApplicationIcon", &icon)?;
    for s in ["http", "https"] {
        set(&format!(r"{can}\URLAssociations"), s, "LasurURL")?;
    }
    set(PAGES, "", "Lasur Browser")?;
    set(PAGES, "URL Protocol", "")?;
    set(&format!(r"{PAGES}\DefaultIcon"), "", &icon)?;
    set(&format!(r"{PAGES}\shell\open\command"), "", &format!("{run} \"%1\""))?;
    set(REGISTERED, "Lasur", &can)
}

/// Undo all of it. Settings and lists are deleted only when the user says so.
pub fn uninstall() -> Done {
    let ask = |text: &str, kind| unsafe { MessageBoxW(None, &HSTRING::from(text), &HSTRING::from(APP), kind | MB_SETFOREGROUND) };
    if ask(tr("Remove Lasur from this computer?"), MB_YESNO | MB_ICONQUESTION) != IDYES {
        return Ok(());
    }
    leave_old();
    let place = here();
    let to = place.exe();
    call(Call::Quit);
    std::thread::sleep(Duration::from_millis(1500));
    taskbar::restore();
    set_autostart(false)?;
    crate::signin::set(false)?;
    let _ = std::fs::remove_file(place.shortcut());
    crate::update::clean_beside(&to);
    util::reg_delete_tree(HKEY_CURRENT_USER, &place.key());
    util::reg_delete_tree(HKEY_CURRENT_USER, CLIENT);
    util::reg_delete_tree(HKEY_CURRENT_USER, PAGES);
    util::reg_delete(HKEY_CURRENT_USER, REGISTERED, "Lasur");
    // A folder chosen by a variable may hold more than our files.
    let ours = std::env::var_os("SMOOTH_HOME").is_none() && util::data_dir().exists();
    if ours && ask(tr("Delete your settings, notes and lists too?"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) == IDYES {
        let _ = std::fs::remove_dir_all(util::data_dir());
    } else if ours {
        smooth_core::store::forget(&util::data_dir());
    }
    ask(tr("Lasur has been removed."), MB_OK | MB_ICONINFORMATION);
    if exe() == to {
        // A running program cannot delete itself, so a command does it a moment later:
        // this one file, and its folder if nothing else is in it.
        let line = format!("/C ping -n 4 127.0.0.1 >nul & del /q \"{}\" & rmdir \"{}\"", to.display(), place.home().display());
        Command::new("cmd.exe").raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW.0).spawn().map_err(wrong)?;
    } else {
        let _ = std::fs::remove_file(&to);
        let _ = std::fs::remove_dir(place.home());
    }
    Ok(())
}

pub fn failed(e: &Error) {
    if std::env::var_os("SMOOTH_TEST").is_some() {
        return eprintln!("{e}");
    }
    unsafe {
        MessageBoxW(None, &HSTRING::from(e.message()), w!("Lasur"), MB_OK | MB_ICONERROR);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Needs a process of its own, as it turns the folders and the registry of the user into others.
    #[test]
    fn everything_moves_to_the_new_name() {
        let dir = std::env::temp_dir().join(format!("lasur-move-{}", std::process::id()));
        let home = dir.join(r"Programs\Leiste");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), home.join("leiste.exe")).unwrap();
        let out = Command::new(home.join("leiste.exe"))
            .args(["--ignored", "--exact", "install::tests::moving"])
            .envs([("LOCALAPPDATA", &dir), ("APPDATA", &dir)])
            .env_remove("SMOOTH_HOME")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
        assert!(dir.join(r"Programs\Lasur\lasur.exe").is_file());
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "started by the test above"]
    fn moving() {
        use windows::Win32::System::Registry::*;
        // Never by hand: without the folders of the test above this would be the real installation.
        assert!(exe().starts_with(std::env::temp_dir()) && same(&exe(), &OLD.exe()));
        let text = |path: &str, name: &str| util::reg_text(HKEY_CURRENT_USER, path, name);
        let set = |path: &str, name: &str, v: &str| util::reg_set_text(HKEY_CURRENT_USER, path, name, v).unwrap();
        let (logon, key) = (r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", format!(r"Software\LasurTest-{}", std::process::id()));
        unsafe {
            let mut k = HKEY::default();
            RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(&key), None, None, REG_OPTION_VOLATILE, KEY_ALL_ACCESS, None, &mut k, None).ok().unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, Some(k)).ok().unwrap();
        }
        // Volatile keys cannot hold lasting ones, so these are made the same way.
        for p in [RUN, APPROVED, logon, &OLD.key(), &NEW.key()] {
            util::reg_mark(p);
        }
        assert!(text(RUN, BEFORE).is_none(), "this is the real registry");
        let old = OLD.exe().display().to_string();
        set(RUN, BEFORE, &format!("\"{old}\" --quiet"));
        set(logon, "Shell", &format!("\"{old}\" --shell"));
        set(&OLD.key(), "DisplayVersion", "0.7.8");
        std::fs::create_dir_all(OLD.shortcut().parent().unwrap()).unwrap();
        std::fs::write(OLD.shortcut(), "").unwrap();
        let data = folder("LOCALAPPDATA", BEFORE);
        std::fs::create_dir_all(data.join("stash")).unwrap();
        std::fs::write(data.join("config.toml"), "mine").unwrap();
        assert_eq!((util::data_dir(), version().as_deref(), is_installed_copy(), autostart()), (data.clone(), Some("0.7.8"), true, true));

        let moved = move_in();
        let new = NEW.exe().display().to_string();
        for p in [REGISTERED, CLIENT, PAGES] {
            util::reg_mark(p);
        }
        for p in [r"\Capabilities", r"\Capabilities\URLAssociations", r"\DefaultIcon", r"\shell\open\command"] {
            util::reg_mark(&format!("{CLIENT}{p}"));
            util::reg_mark(&format!("{PAGES}{p}"));
        }
        let offered = offer_browser();
        let found = text(REGISTERED, "Lasur").and_then(|p| text(&format!(r"{p}\URLAssociations"), "https")).and_then(|id| text(&format!(r"Software\Classes\{id}\shell\open\command"), ""));
        let seen = (text(RUN, APP), text(RUN, BEFORE), text(logon, "Shell"), text(&OLD.key(), "DisplayVersion"), version());
        unsafe {
            let _ = RegOverridePredefKey(HKEY_CURRENT_USER, None);
        }
        util::reg_delete_tree(HKEY_CURRENT_USER, &key);
        assert_eq!(moved.unwrap(), Some(NEW.exe()));
        offered.unwrap();
        assert!(found.is_some_and(|f| f.ends_with("--browse \"%1\"")));
        let now = env!("CARGO_PKG_VERSION").to_string();
        assert_eq!(seen, (Some(format!("\"{new}\" --quiet")), None, Some(format!("\"{new}\" --shell")), None, Some(now)));
        assert_eq!(std::fs::read_to_string(util::data_dir().join("config.toml")).unwrap(), "mine");
        assert!(util::data_dir().ends_with(APP) && util::data_dir().join("stash").is_dir() && !data.exists());
        assert!(NEW.shortcut().is_file() && !OLD.shortcut().exists() && installed() == NEW.exe());
        assert_eq!(std::fs::read(NEW.exe()).unwrap().len(), std::fs::read(OLD.exe()).unwrap().len());
    }
    #[test]
    fn who_sees_the_setup_window() {
        // The installed copy never does, nor one that an update has just put in place.
        assert!(!asks(true, true, false, false));
        assert!(!asks(false, true, true, true));
        // A fresh download, and a download next to an installed copy.
        assert!(asks(false, false, false, false));
        assert!(asks(false, true, true, false));
        // A copy that is used without installing it.
        assert!(!asks(false, false, true, false));
    }
}
