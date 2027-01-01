//! Signing in with Lasur instead of Explorer.
//!
//! Windows starts what is in one value of the current user. That is a small process, the keeper: it starts the copy that is the
//! shell, starts it again if it dies, and gives up in favour of Explorer if that happens too often. Whatever brings Explorer back
//! also deletes the value, as Explorer only opens a folder while another program is entered as the shell.
use crate::{guard, install, update, win};
use smooth_core::i18n::tr;
use smooth_platform::{alone, apps, util};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::core::{w, Error, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WINLOGON: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
const ARG: &str = "--shell";

fn entry() -> Option<String> {
    util::reg_text(HKEY_CURRENT_USER, WINLOGON, "Shell")
}
fn is_ours(entry: &str) -> bool {
    let entry = entry.to_lowercase();
    ["lasur", "leiste"].iter().any(|n| entry.ends_with(&format!("\\{n}.exe\" {ARG}")))
}
/// The program has moved: the next sign-in has to start it from there.
pub fn follow(exe: &Path) -> windows::core::Result<()> {
    if entry().is_some_and(|e| is_ours(&e)) {
        util::reg_set_text(HKEY_CURRENT_USER, WINLOGON, "Shell", &format!("\"{}\" {ARG}", exe.display()))?;
    }
    Ok(())
}
/// Whether the next sign-in starts Lasur. `None`: this copy is not installed, and may be gone by then.
pub fn on() -> Option<bool> {
    install::is_installed_copy().then(|| entry().is_some_and(|e| is_ours(&e)))
}
pub fn set(on: bool) -> windows::core::Result<()> {
    match entry() {
        // Another shell. It is not ours to replace or to remove.
        Some(e) if !is_ours(&e) => return if on { Err(Error::new(E_FAIL, e)) } else { Ok(()) },
        _ if !on => util::reg_delete(HKEY_CURRENT_USER, WINLOGON, "Shell"),
        _ => {
            // Lasur is among the programs that start with Windows, and must not start twice.
            if install::autostart() {
                install::set_autostart(true)?;
            }
            util::reg_set_text(HKEY_CURRENT_USER, WINLOGON, "Shell", &format!("\"{}\" {ARG}", install::installed().display()))?;
            // By then nobody can be asked any more.
            smooth_platform::wallpaper::keep();
        }
    }
    Ok(())
}

/// The keeper that has started this process as the shell, or 0.
static KEEPER: AtomicU32 = AtomicU32::new(0);
pub fn session() -> bool {
    KEEPER.load(Relaxed) != 0
}
fn ready_name(keeper: u32) -> HSTRING {
    // An older keeper waits for exactly this name, so it stays.
    HSTRING::from(format!("Local\\LeisteSession-{keeper}"))
}
/// Take the place of Explorer, which is not there yet.
pub fn begin(keeper: u32) -> Result<(), &'static str> {
    KEEPER.store(keeper, Relaxed);
    // Not a clean end, so the keeper starts everything again.
    alone::take(|| std::process::exit(1))
}
/// The bar is there: the keeper can stop worrying.
pub fn ready() {
    unsafe {
        if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &ready_name(KEEPER.load(Relaxed))) {
            let _ = SetEvent(e);
            let _ = CloseHandle(e);
        }
    }
}

/// What the shell ends with, so that the keeper knows what is wanted. Anything else is a crash, or the end of the session.
const HOME: i32 = 90;
const QUIT: i32 = 91;
const AGAIN: i32 = 92;
pub fn code(next: Option<&str>) -> i32 {
    match next {
        Some("--portable") => HOME,
        Some("--session") => AGAIN,
        _ => QUIT,
    }
}
#[derive(PartialEq, Debug)]
enum End {
    /// Explorer, and Lasur on top of it as usual.
    Home,
    /// Explorer only.
    Quit,
    /// After an update.
    Again,
    Died,
}
fn end(code: i32) -> End {
    match code {
        HOME => End::Home,
        QUIT => End::Quit,
        AGAIN => End::Again,
        _ => End::Died,
    }
}

/// How long the shell may take until its bar is there.
const START: Duration = Duration::from_secs(20);
/// So many crashes within this time are too many.
const TOO_MANY: usize = 3;
const WITHIN: Duration = Duration::from_secs(600);
fn hopeless(deaths: &[Instant], now: Instant) -> bool {
    deaths.iter().filter(|d| now.saturating_duration_since(**d) < WITHIN).count() >= TOO_MANY
}
fn signing_out() -> bool {
    unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) != 0 }
}

/// What Windows starts when the user signs in.
pub fn keep() {
    unsafe {
        // Windows starts it again when the shell window vanishes, but this one is still there.
        let _only = CreateMutexW(None, true, w!("Local\\LeisteKeeper"));
        // Started by hand, it must not push aside a trial that is running, nor Explorer.
        if GetLastError() == ERROR_ALREADY_EXISTS || !entry().is_some_and(|e| is_ours(&e)) || !alone::deserted() {
            return;
        }
        if util::pressed(VK_SHIFT) || GetSystemMetrics(SM_CLEANBOOT) != 0 {
            return explorer(true);
        }
        let _ = RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_E.0 as u32);
        // Windows looks for it to know when the desktop is there.
        let shown = CreateEventW(None, true, false, w!("ShellReadyEvent"));
        // Nothing of ours runs yet. If it does not work out, everything goes on from where it was.
        if let Err(e) = install::move_in() {
            eprintln!("{e}");
        }
        let (mut deaths, mut updated, mut started) = (vec![], false, false);
        loop {
            let how = once(|| {
                if let Ok(e) = &shown {
                    let _ = SetEvent(*e);
                }
                if !std::mem::replace(&mut started, true) {
                    util::thread("startup", apps::run_startup);
                }
            });
            match how {
                End::Home => return explorer(true),
                End::Quit => return explorer(false),
                End::Again => updated = true,
                End::Died => {
                    // The session may be ending. Then there is nothing to repair, and above all nothing to switch off.
                    std::thread::sleep(Duration::from_secs(1));
                    if signing_out() {
                        return;
                    }
                    deaths.push(Instant::now());
                    if hopeless(&deaths, Instant::now()) {
                        if std::mem::take(&mut updated) && update::put_back() {
                            deaths.clear();
                            continue;
                        }
                        explorer(false);
                        return install::failed(&Error::new(E_FAIL, tr("Lasur did not start properly, so Explorer is back.")));
                    }
                }
            }
        }
    }
}
/// Start the shell and wait until it ends. `shown` is called when its bar is there.
fn once(mut shown: impl FnMut()) -> End {
    unsafe {
        let keeper = std::process::id();
        let Ok(ready) = CreateEventW(None, true, false, &ready_name(keeper)) else { return End::Died };
        // This process may be the one at the old place.
        let child = Command::new(install::installed()).args(["--session", &keeper.to_string()]).spawn();
        let Ok(mut child) = child else { return End::Died };
        let process = HANDLE(child.as_raw_handle());
        let mut late = Some(Instant::now() + START);
        let how = loop {
            // Once it is ready, the event stays on and must not be waited for.
            let both = [process, ready];
            let (what, time) = match late {
                Some(t) => (&both[..], t.saturating_duration_since(Instant::now()).as_millis() as u32),
                None => (&both[..1], INFINITE),
            };
            let why = MsgWaitForMultipleObjects(Some(what), false, time, QS_ALLINPUT);
            if why == WAIT_OBJECT_0 {
                break child.wait().map_or(End::Died, |s| end(s.code().unwrap_or(1)));
            }
            if why == WAIT_TIMEOUT || why == WAIT_FAILED {
                break End::Died;
            }
            if late.is_some() && why.0 == WAIT_OBJECT_0.0 + 1 {
                late = None;
                shown();
            }
            if guard::keys() {
                // If it hangs, it is not asked twice.
                win::call(win::Call::Quit);
                guard::ended(child.id(), Duration::from_secs(8));
                break End::Home;
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        let _ = CloseHandle(ready);
        how
    }
}
/// Back to how Windows is without us. The entry has to go first.
fn explorer(and_ours: bool) {
    let _ = set(false);
    alone::fetch_explorer();
    if and_ours {
        guard::start_usual();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_our_own_entry_is_touched() {
        assert!(is_ours(r#""C:\Users\x\AppData\Local\Programs\Lasur\lasur.exe" --shell"#));
        assert!(is_ours(r#""C:\Users\x\AppData\Local\Programs\Leiste\leiste.exe" --shell"#));
        for e in ["explorer.exe", r#""C:\Other\shell.exe" --shell"#, r#""C:\Lasur\leiste.exe""#] {
            assert!(!is_ours(e), "{e}");
        }
    }
    #[test]
    fn it_gives_up_after_three_crashes_in_a_row() {
        let now = Instant::now();
        let ago = |m: u64| now.checked_sub(Duration::from_secs(m * 60)).unwrap_or(now);
        assert!(!hopeless(&[now, now], now));
        assert!(hopeless(&[now, now, now], now));
        let later = now + Duration::from_secs(15 * 60);
        assert!(!hopeless(&[ago(0), ago(0), later], later), "old ones do not count");
    }
    #[test]
    fn a_crash_is_never_taken_for_a_wish() {
        assert_eq!([None, Some("--portable"), Some("--session")].map(|n| end(code(n))), [End::Quit, End::Home, End::Again]);
        // A plain end, a panic, killed by Task Manager, an access violation.
        for c in [0, guard::PANIC as i32, 1, 0xC000_0005u32 as i32] {
            assert_eq!(end(c), End::Died);
        }
    }
}
