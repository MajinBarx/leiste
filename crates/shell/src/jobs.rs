//! Work done away from the interface: files, network, pictures. Each job sends its result back.
use crate::snip::Want;
use crate::state::Snip;
use smooth_core::color::Color;
use smooth_core::date::{self, Date};
use smooth_core::feeds::{self, Town, Weather};
use smooth_core::i18n::tr;
use smooth_core::ics::{self, Event};
use smooth_core::removal::Remove;
use smooth_core::stash::{is_shot, Picture, StashKind};
use smooth_platform as os;
use smooth_platform::image::Pixels;
use smooth_platform::util::{data_dir, hwnd, thread, to_local};
use smooth_platform::Post;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Everything that arrives from other threads.
pub enum Msg {
    Key(os::keys::Key),
    Track(Option<os::media::Track>),
    Players(Vec<os::media::Player>),
    Levels([f32; os::audio::BANDS]),
    Sound(os::audio::Sound),
    Net(os::net::Net),
    Screens(Vec<os::power::Screen>),
    Schemes((Option<os::power::Mode>, Vec<os::power::Plan>)),
    InUse(os::privacy::InUse),
    Voice(crate::call::Say),
    Notes(os::notify::Event),
    Tray(os::tray::Event),
    Windows(os::wins::Change),
    Stats(os::stats::Stats, Option<Vec<os::stats::Process>>),
    Copied(Copied),
    /// The pointer moves with something dragged out of the stash.
    Dragged,
    /// It has been let go; `true` when somebody took it.
    Taken(bool),
    Icon(String, Option<Pixels>),
    /// The id and the name of an app that is gone, or what went wrong.
    Uninstalled(String, String, Result<(), String>),
    Apps(Vec<os::apps::App>),
    /// Installed apps changed on this computer.
    AppsChanged,
    /// What is pinned to the Windows taskbar.
    Pins(Vec<smooth_core::tasks::Shortcut>),
    Name(String, String),
    Recent(Vec<(String, String)>),
    /// The jump list of an app.
    Jumps(String, Vec<os::jump::Jump>),
    Files(String, Vec<os::files::Hit>),
    Weather(Option<Weather>),
    Towns(Vec<Town>),
    Events(Vec<Event>),
    Release(crate::update::Answer),
    /// How much of the new version is here, 0–1.
    Fetched(f32),
    /// It is in place, or what went wrong.
    Updated(Result<(), String>),
    /// A small picture of the desktop, its colour, and blurred ones for glass, by screen.
    Wallpaper(Pixels, Option<Color>, Vec<(isize, Pixels)>),
    Wallpapers(Vec<String>),
    ChosenIcon(String, String),
    ForFolder(String),
    /// Our own screenshot is on the clipboard. `None`: and nowhere else.
    Snipped(Result<Option<Copied>, String>),
    /// The text of a picture is on the clipboard, if there was any.
    Read(Result<String, String>),
    /// A video has begun, with sound or without.
    Filming(bool),
    /// It is done: the file, and whether it got as far as it should; or what went wrong.
    Filmed(Result<(String, bool), String>),
    /// Colour under the pointer while picking; `true` when it was clicked.
    Picked(Option<(Color, i32, i32, bool)>),
}

/// A way back to the interface's thread, which it wakes up.
#[derive(Clone)]
pub struct Link {
    tx: Sender<Msg>,
    host: isize,
    woken: Arc<AtomicBool>,
}
impl Link {
    pub fn new(host: isize) -> (Link, Receiver<Msg>) {
        let (tx, rx) = channel();
        (Link { tx, host, woken: Default::default() }, rx)
    }
    pub fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
        // One wake-up is enough for any number of messages.
        if !self.woken.swap(true, SeqCst) {
            unsafe {
                let _ = PostMessageW(Some(hwnd(self.host)), crate::win::WAKE, WPARAM(0), LPARAM(0));
            }
        }
    }
    /// Call before reading the messages.
    pub fn awake(&self) {
        self.woken.store(false, SeqCst);
    }
    pub fn post<T: 'static>(&self, wrap: fn(T) -> Msg) -> Post<T> {
        let me = Mutex::new(self.clone());
        Arc::new(move |v| me.lock().unwrap().send(wrap(v)))
    }
}

/// Loads pictures. Windows takes some 35 ms for one icon of a store app, hence several threads.
pub struct Loader(Sender<(String, Option<isize>)>);
impl Loader {
    pub fn new(link: &Link) -> Loader {
        let (tx, rx) = channel::<(String, Option<isize>)>();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..4 {
            let (rx, link) = (rx.clone(), link.clone());
            thread("pictures", move || loop {
                let Ok((key, window)) = rx.lock().unwrap().recv() else { return };
                let p = crate::icons::load(&key, window);
                link.send(Msg::Icon(key, p));
            });
        }
        Loader(tx)
    }
    pub fn load(&self, key: String, window: Option<isize>) {
        let _ = self.0.send((key, window));
    }
}

pub struct Copied {
    pub kind: StashKind,
    pub picture: Option<Picture>,
    /// A small version of a screenshot, to show at once.
    pub small: Option<Pixels>,
}

/// Reads what was copied, when told that something was. Programs may take their time to hand it over,
/// and a big picture takes a while to save.
pub fn clips(link: &Link) -> Sender<()> {
    let (tx, rx) = channel::<()>();
    let link = link.clone();
    thread("clipboard", move || {
        let mut sequence = 0;
        while rx.recv().is_ok() {
            // Of several in a row only the last is still there.
            while rx.try_recv().is_ok() {}
            // What we copied ourselves is already where it belongs.
            if os::clipboard::owner() == link.host {
                continue;
            }
            // Asked first: the program may be gone once its picture has been read.
            let from = os::clipboard::owner_program().unwrap_or_default();
            let shot = is_shot(&from, os::keys::since_snip());
            let plain = |kind| Some(Copied { kind, picture: None, small: None });
            let c = os::clipboard::read_changed(0, &mut sequence).and_then(|c| match c {
                os::clipboard::Clip::Text(t) => plain(StashKind::Text(t)),
                os::clipboard::Clip::Files(f) => plain(StashKind::Files(f)),
                os::clipboard::Clip::Image(p) => keep_picture(&p, None, shot),
                os::clipboard::Clip::Png(b) => keep_picture(&os::image::decode(&b, 0).ok()?, Some(&b), shot),
            });
            if let Some(c) = c {
                link.send(Msg::Copied(c));
            }
        }
    });
    tx
}
/// Take a screenshot in `wait`, when what is closing now has gone. `keep`: remember it like other copied things.
/// `whole`: all of this screen, without asking.
pub fn snip(link: &Link, accent: Color, keep: bool, sound: bool, wait: std::time::Duration, what: Snip, whole: Option<isize>) {
    let link = link.clone();
    thread("screenshot", move || {
        std::thread::sleep(wait);
        if let Some(p) = (what == Snip::Again).then(crate::snip::again).flatten() {
            return finished(&link, p, keep);
        }
        if let Some(a) = whole.and_then(crate::snip::screen) {
            if what == Snip::Video {
                // Heard before it begins, so that it is not in the video.
                os::util::beep(true);
                std::thread::sleep(Duration::from_millis(600));
                return film(&link, a, sound);
            }
            return match crate::snip::take(a) {
                Some(p) => finished(&link, p, keep),
                None => link.send(Msg::Snipped(Err(String::new()))),
            };
        }
        let want = match what {
            Snip::Text => Want::Text,
            Snip::Video => Want::Video,
            Snip::Area | Snip::Again => Want::Picture,
        };
        match crate::snip::choose(accent, want, sound) {
            Ok(Some(c)) => match c.want {
                Want::Text => read_text(&link, &c.picture),
                Want::Picture => finished(&link, c.picture, keep),
                Want::Video => film(&link, c.at, c.sound),
            },
            Ok(None) => {}
            Err(e) => link.send(Msg::Snipped(Err(e.message()))),
        }
    });
}
/// A screenshot goes to the clipboard, and is offered in the pill if it is kept.
fn finished(link: &Link, p: Pixels, keep: bool) {
    let kept = keep.then(|| keep_picture(&p, None, true)).flatten();
    // Ours, so that it is not taken for something new.
    let ok = os::clipboard::write(link.host, &os::clipboard::Clip::Image(p));
    link.send(Msg::Snipped(if ok || kept.is_some() { Ok(kept) } else { Err(String::new()) }));
}
/// Films until it is told to stop. The file stays in the user's videos, and is on the clipboard.
fn film(link: &Link, a: crate::snip::Area, sound: bool) {
    let done = (|| {
        if !os::record::possible() {
            return Err(tr("Windows needs its Media Feature Pack for that").to_string());
        }
        let dir = os::apps::videos().unwrap_or_else(|| data_dir().join("videos"));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{} {}.mp4", tr("Recording"), date::stamp(os::util::local_now())));
        let whole = os::record::record((a.0, a.1, a.2, a.3), &path, sound, || link.send(Msg::Filming(sound))).map_err(|e| e.message())?;
        let path = path.to_string_lossy().into_owned();
        os::clipboard::write(link.host, &os::clipboard::Clip::Files(vec![path.clone()]));
        Ok((path, whole))
    })();
    link.send(Msg::Filmed(done));
}
fn read_text(link: &Link, p: &Pixels) {
    link.send(Msg::Read(match os::ocr::read(p) {
        Ok(Some(t)) if t.is_empty() || os::clipboard::write(link.host, &os::clipboard::Clip::Text(t.clone())) => Ok(t),
        Ok(Some(_)) => Err(String::new()),
        Ok(None) => Err(tr("Windows has no text recognition for your languages").into()),
        Err(e) => Err(e.message()),
    }));
}
pub fn read_file(link: &Link, path: String) {
    let link = link.clone();
    thread("text", move || match os::image::load(&path, 0) {
        Ok(p) => read_text(&link, &p),
        Err(e) => link.send(Msg::Read(Err(e.message()))),
    });
}
/// Draw on a picture. The result is a new one, and the old one stays as it is.
pub fn draw_on(link: &Link, path: String, accent: Color, keep: bool) {
    let link = link.clone();
    thread("draw", move || match os::image::load(&path, 0).and_then(|p| crate::draw::edit(p, accent)) {
        Ok(Some(p)) => finished(&link, p, keep),
        Ok(None) => {}
        Err(e) => link.send(Msg::Snipped(Err(e.message()))),
    });
}
/// The longer side of a picture that is looked at closely.
pub const BIG: u32 = 720;
/// Save a picture that was copied. It gets a name that says something wherever it is dragged to, in a
/// folder of its own.
fn keep_picture(p: &Pixels, png: Option<&[u8]>, shot: bool) -> Option<Copied> {
    let dir = data_dir().join("stash");
    // The same picture gets the same name, so copying it twice keeps it once.
    let sum = p.bgra.as_chunks::<8>().0.iter().fold(p.w as u64 * 31 + p.h as u64, |h, c| (h.rotate_left(5) ^ u64::from_le_bytes(*c)).wrapping_mul(0x517c_c1b7_2722_0a95));
    let own = dir.join(format!("{sum:016x}"));
    // Versions before 0.4 had no folders.
    let old = own.with_extension("png");
    let there = || std::fs::read_dir(&own).ok()?.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|e| e == "png"));
    let path = match Some(old).filter(|o| o.exists()).or_else(there) {
        Some(p) => p,
        None => {
            std::fs::create_dir_all(&own).ok()?;
            let what = if shot { tr("Screenshot") } else { tr("Picture") };
            let path = own.join(format!("{what} {}.png", date::stamp(os::util::local_now())));
            match png {
                Some(b) => smooth_core::store::write_atomic(&path, b).ok()?,
                None => os::image::save_png(&path, p).ok()?,
            }
            path
        }
    };
    let k = (BIG as f32 / p.w.max(p.h) as f32).min(1.0);
    Some(Copied {
        picture: Some(Picture { w: p.w, h: p.h, bytes: path.metadata().map_or(0, |m| m.len()), shot }),
        small: shot.then(|| p.shrink((p.w as f32 * k) as u32, (p.h as f32 * k) as u32)),
        kind: StashKind::Image(path.to_string_lossy().into_owned()),
    })
}

#[derive(Clone, Copy)]
pub struct StatsAsk {
    pub disks: bool,
    pub disk_activity: bool,
    pub heat: bool,
    pub top: Option<(usize, bool)>,
}

/// Measures the computer when asked: `top` also lists so many programs, by memory or by processor.
pub fn stats(link: &Link) -> Sender<StatsAsk> {
    let (tx, rx) = channel::<StatsAsk>();
    let link = link.clone();
    thread("stats", move || {
        let mut s = os::stats::Sampler::default();
        while let Ok(mut ask) = rx.recv() {
            while let Ok(next) = rx.try_recv() {
                ask = next;
            }
            let now = s.sample(ask.disks, ask.disk_activity, ask.heat);
            let list = match ask.top {
                Some((n, memory)) => Some(s.top(n, memory)),
                None => {
                    s.clear_top();
                    None
                }
            };
            link.send(Msg::Stats(now, list));
        }
    });
    tx
}

static APPS: AtomicU64 = AtomicU64::new(0);
pub fn apps(link: &Link) {
    let link = link.clone();
    let turn = APPS.fetch_add(1, SeqCst) + 1;
    thread("apps", move || {
        // Quick to read, so the bar does not wait for the list of apps to have its pins.
        link.send(Msg::Pins(os::apps::taskbar_pins()));
        let mut v = os::apps::installed();
        v.push(os::apps::App { id: smooth_core::tasks::BROWSER.into(), name: "Lasur Browser".into(), ..Default::default() });
        for g in os::apps::steam() {
            // Keep the Start shortcut and let the manifest supply the game folder.
            if let Some(a) = v.iter_mut().find(|a| smooth_core::tasks::same_steam_game(&a.id, &a.name, &g.id, &g.name)) {
                if a.id == g.id && a.place.is_empty() {
                    a.place = g.place;
                }
            } else {
                v.push(g);
            }
        }
        v.sort_by_key(|a| a.name.chars().flat_map(|c| smooth_core::search::fold(c).to_lowercase()).collect::<String>());
        // A newer scan has started in the meantime.
        if APPS.load(SeqCst) == turn {
            link.send(Msg::Apps(v));
        }
    });
}
/// Remove an app, and tell when it is gone. An uninstaller asks questions and starts others to do the
/// work, so what counts is the list of Windows. After ten minutes nobody waits any more.
pub fn uninstall(link: &Link, a: os::apps::App) {
    let link = link.clone();
    thread("uninstall", move || {
        let there = || match &a.remove {
            Remove::Entry(e) => os::apps::listed(e),
            Remove::Steam(_) => os::apps::steam().iter().any(|g| g.id == a.id),
            _ => false,
        };
        let done = match os::apps::uninstall(&a.remove) {
            Ok(false) => return,
            Ok(true) => {
                let mut turns = 0;
                while there() {
                    turns += 1;
                    if turns > 300 {
                        return;
                    }
                    std::thread::sleep(Duration::from_secs(2));
                }
                Ok(())
            }
            Err(e) => Err(e),
        };
        link.send(Msg::Uninstalled(a.id, a.name, done));
    });
}
pub fn describe(link: &Link, programs: Vec<String>) {
    let link = link.clone();
    thread("names", move || {
        for exe in programs {
            let name = os::wins::describe(&exe);
            link.send(Msg::Name(exe, name));
        }
    });
}
pub fn recent(link: &Link) {
    let link = link.clone();
    thread("recent", move || link.send(Msg::Recent(os::apps::recent(6))));
}
pub fn jumps(link: &Link, id: String) {
    let link = link.clone();
    os::jump::read(id, move |id, v| link.send(Msg::Jumps(id, v)));
}
pub fn wallpapers(link: &Link) {
    let link = link.clone();
    thread("wallpapers", move || link.send(Msg::Wallpapers(os::wallpaper::choices(60))));
}

static QUERY: AtomicU64 = AtomicU64::new(0);
pub fn files(link: &Link, query: String) {
    let link = link.clone();
    let turn = QUERY.fetch_add(1, SeqCst) + 1;
    thread("files", move || {
        const MAX: usize = 8;
        // Something else may be typed in the meantime.
        let current = || QUERY.load(SeqCst) == turn;
        let mut hits = os::files::search(&query, MAX).unwrap_or_default();
        if current() {
            link.send(Msg::Files(query.clone(), hits.clone()));
        }
        if hits.len() < MAX && current() {
            let more = os::files::elsewhere(&query, MAX - hits.len());
            if !more.is_empty() && current() {
                hits.extend(more);
                link.send(Msg::Files(query, hits));
            }
        }
    });
}

pub fn weather(link: &Link, t: &Town) {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.3}&longitude={:.3}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&hourly=temperature_2m,weather_code,precipitation_probability&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=7",
        t.lat, t.lon
    );
    let link = link.clone();
    thread("weather", move || link.send(Msg::Weather(os::web::get(&url).ok().and_then(|j| feeds::weather(&j)))));
}
pub fn towns(link: &Link, name: &str) {
    // It knows `zh`, but not `zh-tw`.
    let lang = smooth_core::i18n::language_code().split('-').next().unwrap_or("en");
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?count=6&language={lang}&name={}", smooth_core::search::encode(name));
    let link = link.clone();
    thread("towns", move || link.send(Msg::Towns(os::web::get(&url).map(|j| feeds::towns(&j)).unwrap_or_default())));
}
/// Calendars from last year to next year; a calendar that cannot be fetched keeps its last copy.
pub fn calendars(link: &Link, urls: Vec<String>) {
    let link = link.clone();
    thread("calendars", move || {
        let today = Date::of(os::util::local_now());
        let dir = data_dir().join("calendars");
        let _ = std::fs::create_dir_all(&dir);
        let mut all = vec![];
        for u in &urls {
            let copy = dir.join(format!("{:016x}.ics", hash(u)));
            let text = match os::web::get(u) {
                Ok(t) if t.contains("BEGIN:VCALENDAR") => {
                    let _ = smooth_core::store::write_atomic(&copy, t.as_bytes());
                    t
                }
                _ => std::fs::read_to_string(&copy).unwrap_or_default(),
            };
            all.extend(ics::events(&text, today.add(-60), today.add(370), &to_local));
        }
        all.sort_by_key(|e| e.start);
        link.send(Msg::Events(all));
    });
}
fn hash(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}
/// `screens`: the ones that need a blurred picture, as id, x, y, width, height.
pub fn wallpaper(link: &Link, main: (i32, i32), screens: Vec<(isize, i32, i32, i32, i32)>, sharp: bool) {
    let link = link.clone();
    thread("wallpaper", move || {
        let small = os::wallpaper::pixels(&os::wallpaper::current(main.0, main.1), 320, 180);
        let accent = smooth_core::color::accent(&small.rgba());
        let (part, radius) = if sharp { (4, 3) } else { (8, 9) };
        let blurred = screens
            .into_iter()
            .map(|(id, x, y, w, h)| {
                let mut p = os::wallpaper::pixels(&os::wallpaper::current(x + w / 2, y + h / 2), (w / part).max(1) as u32, (h / part).max(1) as u32);
                p.blur(radius);
                (id, p)
            })
            .collect();
        link.send(Msg::Wallpaper(small, accent, blurred));
    });
}

/// Let the user choose something for the folder on the bar.
pub fn choose_for_folder(link: &Link) {
    let link = link.clone();
    thread("file", move || {
        if let Some(p) = crate::pick::file(false) {
            link.send(Msg::ForFolder(p));
        }
    });
}
/// Let the user choose a picture for an app.
pub fn choose_icon(link: &Link, id: String) {
    let link = link.clone();
    thread("icon", move || {
        if let Some(p) = crate::pick::file(true) {
            link.send(Msg::ChosenIcon(id, p));
        }
    });
}
