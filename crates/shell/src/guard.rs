//! A second, tiny process that waits for the first one to end. However that happens, the
//! Windows taskbar comes back.
use smooth_platform::{alone, taskbar, util};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What a program that has panicked ends with.
pub const PANIC: u32 = 101;

fn spawn(how: &str, pid: u32, more: &str) {
    if let Ok(exe) = std::env::current_exe() {
        // Its own process group, so closing a console does not take it along.
        let _ = Command::new(exe).args([how, &pid.to_string(), more]).creation_flags(CREATE_NEW_PROCESS_GROUP.0 | DETACHED_PROCESS.0).spawn();
    }
}
pub fn start() {
    spawn("--guard", std::process::id(), "");
}
/// The guard is started by a process that ends at once. That way it belongs to nobody, and
/// "End process tree" in Task Manager does not reach it.
pub fn detach(pid: u32, more: &str) {
    spawn("--watch", pid, more);
}

/// How long a trial without Explorer lasts.
pub fn minutes(arg: &str) -> u32 {
    arg.parse().unwrap_or(15).clamp(1, 60)
}
/// What "more time" adds, and how much there can be from now on.
const MORE: Duration = Duration::from_secs(15 * 60);
const MOST: Duration = Duration::from_secs(60 * 60);
/// Both processes work this out for themselves, from the same end.
fn later(end: Instant, now: Instant) -> Instant {
    (end + MORE).min(now + MOST).max(end)
}
/// When Explorer comes back, and the semaphore that asks the guard for more time.
static TIME: Mutex<Option<(Instant, isize)>> = Mutex::new(None);
fn time() -> MutexGuard<'static, Option<(Instant, isize)>> {
    TIME.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn until() -> Option<Instant> {
    time().map(|t| t.0)
}
/// Ask for more time without Explorer. Returns the new end, or the old one if the guard cannot be asked.
pub fn extend() -> Option<Instant> {
    let mut t = time();
    if let Some((end, more)) = t.as_mut() {
        if unsafe { ReleaseSemaphore(HANDLE(*more as _), 1, None) }.is_ok() {
            *end = later(*end, Instant::now());
        }
    }
    t.map(|t| t.0)
}
fn more(pid: u32) -> HSTRING {
    HSTRING::from(format!("Local\\LeisteAloneMore-{pid}"))
}
fn ready(pid: u32) -> HSTRING {
    HSTRING::from(format!("Local\\LeisteAlone-{pid}"))
}
/// Start a copy that takes the place of this one and of Explorer.
pub fn try_alone(minutes: u32) -> std::io::Result<()> {
    Command::new(std::env::current_exe()?).args(["--alone", &minutes.to_string()]).spawn().map(drop)
}
/// Start the guard for a time without Explorer, and wait until it is on duty. `false` if it is not.
pub fn start_alone(minutes: u32) -> bool {
    unsafe {
        let Ok(e) = CreateEventW(None, true, false, &ready(std::process::id())) else { return false };
        // It counts, so that pressing twice in a row is not taken for once. Kept until the process ends.
        let Ok(m) = CreateSemaphoreW(None, 0, 1000, &more(std::process::id())) else { return false };
        spawn("--guard", std::process::id(), &minutes.to_string());
        let there = WaitForSingleObject(e, 10_000) == WAIT_OBJECT_0;
        *time() = there.then(|| (Instant::now() + Duration::from_secs(minutes as u64 * 60), m.0 as isize));
        let _ = CloseHandle(e);
        there
    }
}
/// The guard while there is no Explorer. It has the keys that bring it back and the clock, so both work even if the
/// other process hangs.
pub fn watch_alone(pid: u32, minutes: u32) {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) else { return };
        if RegisterHotKey(None, 1, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, VK_E.0 as u32).is_err() {
            return;
        }
        let Ok(m) = OpenSemaphoreW(SYNCHRONIZATION_SYNCHRONIZE, false, &more(pid)) else { return };
        let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, &ready(pid)) else { return };
        let _ = SetEvent(e);
        let _ = CloseHandle(e);
        let mut end = Instant::now() + Duration::from_secs(minutes as u64 * 60);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            // The process has ended, or its time is up.
            if left.is_zero() {
                break;
            }
            let why = MsgWaitForMultipleObjects(Some(&[p, m]), false, left.as_millis() as u32, QS_ALLINPUT);
            if why == WAIT_OBJECT_0 {
                break;
            }
            if why.0 == WAIT_OBJECT_0.0 + 1 {
                end = later(end, Instant::now());
            }
            if keys() {
                break;
            }
        }
        if WaitForSingleObject(p, 0) != WAIT_OBJECT_0 {
            // If it hangs, it is not asked twice.
            crate::win::call(crate::win::Call::Quit);
            if WaitForSingleObject(p, 8000) != WAIT_OBJECT_0 {
                let _ = TerminateProcess(p, 1);
                WaitForSingleObject(p, 5000);
            }
        }
        let _ = CloseHandle(p);
    }
    alone::bring_back();
    start_usual();
}
/// Whether the keys that bring Explorer back have been pressed since the last question.
pub fn keys() -> bool {
    let (mut m, mut pressed) = (MSG::default(), false);
    while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
        pressed |= m.message == WM_HOTKEY;
    }
    pressed
}
/// Start the copy that runs beside Explorer, unless there is one.
pub fn start_usual() {
    if !running() {
        let usual = Some(crate::install::installed()).filter(|p| p.is_file()).or_else(|| std::env::current_exe().ok());
        if let Some(exe) = usual {
            let _ = Command::new(exe).arg("--portable").spawn();
        }
    }
}

/// The guard itself.
pub fn watch(pid: u32) {
    let code = unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return taskbar::restore();
        };
        // Holds almost nothing in memory while it waits.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        let started = util::now();
        WaitForSingleObject(p, INFINITE);
        let mut code = 0;
        let _ = GetExitCodeProcess(p, &mut code);
        let _ = CloseHandle(p);
        (code, util::now() - started)
    };
    // The next copy may be there already. It looks after the taskbar itself.
    if !running() {
        taskbar::restore();
    }
    let second = Duration::from_secs(1);
    std::thread::sleep(second * 2);
    taskbar::settle();
    // Come back after a crash, but not in circles, and not when somebody ended it on purpose.
    let (code, lived) = code;
    if (code == PANIC || code >= 0xC000_0000) && lived > 60 {
        if let Ok(exe) = std::env::current_exe() {
            let _ = Command::new(exe).spawn();
        }
        return;
    }
    // Explorer itself may be down, or just starting. Wait until there is a taskbar to give back,
    // unless another copy has taken over.
    for _ in 0..600 {
        if !taskbar::hidden() || running() {
            break;
        }
        std::thread::sleep(second);
        taskbar::restore();
        if !taskbar::hidden() {
            std::thread::sleep(second * 2);
            taskbar::settle();
        }
    }
}

/// Each data folder has its own instance.
fn name() -> HSTRING {
    let id = util::data_dir().to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    HSTRING::from(format!("Local\\SmoothShell-{id:016x}"))
}
pub fn running() -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, &name()).map(|m| CloseHandle(m)).is_ok() }
}
/// `true` when this is the only instance using this data folder.
pub fn alone() -> bool {
    unsafe {
        let Ok(m) = CreateMutexW(None, false, &name()) else { return false };
        // Kept open until the process ends, but not if it belongs to somebody else: it would outlive them.
        let ours = GetLastError() != ERROR_ALREADY_EXISTS;
        if !ours {
            let _ = CloseHandle(m);
        }
        ours
    }
}
/// Wait for a process to end, but not for longer than that.
pub fn ended(pid: u32, time: Duration) -> bool {
    unsafe {
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let gone = WaitForSingleObject(p, time.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(p);
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn more_time_has_an_end() {
        let (now, min) = (Instant::now(), |m: u64| Duration::from_secs(m * 60));
        assert_eq!(later(now + min(2), now), now + min(17));
        assert_eq!(later(now + min(50), now), now + min(60));
        // Never less than there was.
        assert_eq!(later(now + min(61), now), now + min(61));
    }
}
