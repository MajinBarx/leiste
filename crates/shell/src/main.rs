#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod acts;
mod app;
mod browser;
mod call;
mod clips;
mod draw;
mod drop;
mod extras;
mod files;
mod guard;
mod icons;
mod input;
mod install;
mod jobs;
mod layout;
mod overlay;
mod pick;
mod player;
mod render;
mod search;
mod signin;
mod snip;
mod state;
mod surface;
mod take;
mod ui;
mod uia;
mod update;
mod views;
mod win;

use smooth_core::config::{Config, Hide};
use smooth_platform::{alone, taskbar, util};
use std::time::{Duration, Instant};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::UI::HiDpi::*;

const HELP: &str = "smooth [option]
  (nothing)     start, or open the settings of the running copy
  --try         start beside the Windows taskbar: nothing is hidden, no keys are taken
  --alone [15]  start without Explorer, for so many minutes; Ctrl+Alt+Shift+E ends it
  --quit        end the running copy
  --restore     bring the Windows taskbar back
  --files PATH  a window with files
  --play FILES  play videos or music, or show pictures
  --browse URL  the browser; --browse --private for a window that keeps nothing
  --portable    start without asking whether to install
  --install     copy to your programs, with a shortcut
  --uninstall   remove that copy
  --version";

/// How long to wait for Explorer where there is nothing else to do.
const PATIENCE: Duration = Duration::from_secs(2);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map_or("", |s| s.as_str());
    let first = arg(0);
    if matches!(first, "--render" | "--help" | "-h" | "/?" | "--version") {
        // A program without a console can still write to the one it was started from.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    let end = |r: windows::core::Result<()>| {
        if let Err(e) = r {
            install::failed(&e);
            std::process::exit(1);
        }
    };
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    smooth_core::i18n::set_language(util::system_look().language);
    match first {
        "" if install::wanted(Config::load(&app::file("config.toml")).general.welcomed) => end(setup()),
        "" | "--portable" => run(false, With::Explorer),
        // Windows starts it when somebody signs in, and Lasur may be the shell already.
        "--quiet" if guard::running() => {}
        "--quiet" => run(false, With::Explorer),
        "--try" => run(true, With::Explorer),
        "--shell" => signin::keep(),
        "--session" => {
            if let Some(pid) = win::call(win::Call::Quit) {
                guard::ended(pid, Duration::from_secs(10));
            }
            run(false, With::Keeper(arg(1).parse().unwrap_or(0)));
        }
        "--alone" => {
            // It takes the place of the copy that is running.
            if let Some(pid) = win::call(win::Call::Quit) {
                guard::ended(pid, Duration::from_secs(10));
            }
            run(false, With::Clock(guard::minutes(arg(1))));
        }
        "--render" => {
            if let Err(e) = render::run(&args[1..]) {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        "--files" => end(files::run(&args[1..].join(" "))),
        "--play" => end(player::run(&args[1..])),
        "--browse" => end(browser::run(&args[1..])),
        "--guard" => guard::detach(arg(1).parse().unwrap_or(0), arg(2)),
        "--watch" if !arg(2).is_empty() => guard::watch_alone(arg(1).parse().unwrap_or(0), guard::minutes(arg(2))),
        "--watch" => guard::watch(arg(1).parse().unwrap_or(0)),
        "--handover" => update::hand_over(arg(1).parse().unwrap_or(0), arg(2), &args[3.min(args.len())..]),
        "--restore" => {
            alone::bring_back();
            taskbar::restore()
        }
        "--quit" => {
            // Come back only when it is gone, so that whatever follows can start a new one.
            if let Some(pid) = win::call(win::Call::Quit) {
                guard::ended(pid, Duration::from_secs(10));
            }
        }
        "--install" => end(install::install()),
        "--uninstall" => end(install::uninstall()),
        // A Claude Code settings file may still name this as its status line: say nothing.
        "--claude-statusline" => {}
        "--version" => println!("{} {}", smooth_core::release::called(&std::env::current_exe().unwrap_or_default()), env!("CARGO_PKG_VERSION")),
        "--help" | "-h" | "/?" => println!("{HELP}"),
        other => {
            eprintln!("unknown option: {other}\n{HELP}");
            std::process::exit(2);
        }
    }
}

/// The setup window. It has a data folder of its own, so it is a program of its own: a running copy goes on
/// beside it, and nothing of what is stored is touched.
fn setup() -> windows::core::Result<()> {
    const HOME: &str = "SMOOTH_HOME";
    let theirs = Config::load(&app::file("config.toml"));
    let mut cfg = Config { look: theirs.look, ..Default::default() };
    (cfg.general.language, cfg.general.size, cfg.bar.hide) = (theirs.general.language, theirs.general.size, Hide::Always);
    // It only asks one question, and needs to know nothing for that.
    (cfg.feeds.clipboard, cfg.home.notifications, cfg.alerts.in_pill, cfg.alerts.codes) = (false, false, false, false);
    let (was, dir) = (std::env::var_os(HOME), std::env::temp_dir().join("Lasur-Setup"));
    std::env::set_var(HOME, &dir);
    if !guard::alone() {
        return Ok(());
    }
    let _ = std::fs::create_dir_all(&dir).and_then(|_| cfg.save(&dir.join("config.toml")));
    let next = app::start(app::Run { trial: true, setup: true, ..Default::default() });
    let _ = std::fs::remove_dir_all(&dir);
    match was {
        Some(v) => std::env::set_var(HOME, v),
        None => std::env::remove_var(HOME),
    }
    if let Some(how) = next? {
        std::process::Command::new(std::env::current_exe()?).arg(how).spawn()?;
    }
    Ok(())
}

/// Ask this copy to end, as soon as it can be asked.
fn quit() {
    while win::call(win::Call::Quit).is_none() {
        std::thread::sleep(Duration::from_millis(200));
    }
}
/// Who else is there.
#[derive(Clone, Copy)]
enum With {
    Explorer,
    /// Lasur takes its place for so many minutes.
    Clock(u32),
    /// Lasur is the shell since signing in, started by this process.
    Keeper(u32),
}
fn run(trial: bool, with: With) {
    // The program before an update still watches over the first start, and looks for it under the old name.
    if !trial && matches!(with, With::Explorer) && !guard::running() && !update::just_replaced() {
        match install::move_in() {
            Ok(Some(exe)) if std::process::Command::new(&exe).arg("--portable").spawn().is_ok() => return,
            Err(e) => eprintln!("{e}"),
            _ => {}
        }
    }
    let since = Instant::now();
    while !guard::alone() {
        // The other copy may be about to end. Then this one takes its place.
        match win::call(win::Call::Show) {
            Some(pid) if !guard::ended(pid, Duration::from_millis(1500)) => return,
            _ if since.elapsed() > Duration::from_secs(5) => return,
            _ => std::thread::sleep(Duration::from_millis(50)),
        }
    }
    let var = |k: &str| std::env::var(k).ok();
    let screens = var("SMOOTH_SCREEN").map_or(0, |s| s.split(',').filter_map(|n| n.trim().parse::<u32>().ok()).filter(|n| *n < 32).fold(0, |bits, n| bits | 1 << n));
    let how = app::Run { trial, hands_off: var("SMOOTH_TEST").is_some(), screens, setup: false };
    if let With::Keeper(pid) = with {
        if let Err(e) = signin::begin(pid) {
            eprintln!("{e}");
            std::process::exit(1);
        }
    } else if !trial {
        // A copy that did not end properly may have left the taskbar hidden.
        alone::bring_back();
        taskbar::give_back(PATIENCE);
        match with {
            With::Explorer | With::Keeper(_) => guard::start(),
            With::Clock(minutes) => {
                let done = if guard::start_alone(minutes) { alone::begin(quit) } else { Err("The guard did not start, or Ctrl+Alt+Shift+E is taken") };
                if let Err(e) = done {
                    // The guard notices that we are gone, and starts the usual copy.
                    alone::bring_back();
                    return install::failed(&windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e));
                }
            }
        }
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let text = format!("{} {}\n{p}\n{}\n", smooth_core::APP, env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        let _ = std::fs::write(util::data_dir().join("crash.txt"), text);
        before(p);
    }));
    match std::panic::catch_unwind(|| app::start(how)) {
        Ok(Ok(next)) if signin::session() => std::process::exit(signin::code(next)),
        Ok(Ok(_)) => {}
        Ok(Err(e)) => {
            taskbar::give_back(PATIENCE);
            // The keeper tries again, and must not wait for somebody to read this.
            if !signin::session() {
                install::failed(&e);
            }
            std::process::exit(1);
        }
        Err(_) => {
            taskbar::give_back(PATIENCE);
            std::process::exit(guard::PANIC as i32);
        }
    }
}
