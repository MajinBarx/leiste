//! Everything the interface can show, and everything it can ask for.
use crate::call::{Cmd as CallCmd, Voice};
use smooth_compose::Bitmap;
use smooth_core::color::{Color, Palette};
use smooth_core::config::{AppsOn, Config, Island};
use smooth_core::date::{minutes, Date};
use smooth_core::edit::TextBox;
use smooth_core::feeds::{Town, Weather};
use smooth_core::ics::Event;
use smooth_core::release::{Release, Version};
use smooth_core::stash::{Sort, Stash};
use smooth_core::store::{OwnEvent, ScreenTime, Todo};
use smooth_core::tasks::Task;
use smooth_core::web;
use smooth_platform as os;
use smooth_platform::image::Pixels;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Something that can be shown in a piece of glass.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Island(Island),
    Home,
    Start,
    /// The apps and files the user keeps at hand.
    Folder,
    Code,
    /// What was copied, to choose from.
    Clips,
    /// What is running, and what it takes.
    Tasks,
    /// The screenshot that was just taken.
    Shot,
    /// A new version, and what is new in it.
    Update,
    Switcher,
    Quick(Quick),
    Widget(Island),
    Weather,
    /// The windows of one app.
    Windows(String),
    /// One of them, taken from there by the pointer.
    Carried(isize),
    Menu(Menu),
    Tip(String),
    Settings(Page),
    Welcome(u8),
    /// The window that a downloaded copy opens with.
    Setup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quick {
    Main,
    Tray,
    Wifi,
    Bluetooth,
    Sound,
    Power,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Menu {
    App(String),
    StartApp(String),
    /// Asks first: many uninstallers do not.
    Uninstall(String),
    File(String),
    Bar,
    Power,
    /// The languages to choose from.
    Language,
    Stash(u64),
    /// A program that may have nothing but its icon in the notification area.
    Tray(Option<u32>, String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Look,
    Bar,
    Home,
    Search,
    Alerts,
    Keys,
    Feeds,
    Discord,
    Privacy,
    About,
}
impl Page {
    pub const ALL: [Page; 11] = [Page::General, Page::Look, Page::Bar, Page::Home, Page::Search, Page::Alerts, Page::Keys, Page::Feeds, Page::Discord, Page::Privacy, Page::About];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Stash,
    Todo,
    Notes,
    /// The rest only in the notch.
    Media,
    Sound,
    Timer,
    Day,
    Folder,
    Apps,
    /// Only while the browser has any.
    Loads,
    /// Only during a call.
    Call,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Field {
    Search,
    Todo,
    Agenda,
    Timer,
    WifiPassword,
    Town,
    Calendar,
    Name,
    Font,
    Discord,
    Filter,
    /// The search in what was copied.
    Clips,
    /// The search in what is running.
    Tasks,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Slide {
    Volume,
    Brightness(isize),
    App(String),
    /// Somebody in the call.
    Person(String),
    Seek,
    Tint,
    Shadow,
    Rim,
    Gloss,
    Refraction,
    IconSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Lock,
    Sleep,
    SignOut,
    Restart,
    ShutDown,
}

/// A change to the settings.
pub type Change = Rc<dyn Fn(&mut Config)>;

/// What to take from the screen.
#[derive(Clone, Copy, PartialEq)]
pub enum Snip {
    Area,
    Text,
    /// The area of last time, without asking.
    Again,
    Video,
}
/// What happens when something is clicked.
#[derive(Clone)]
pub enum Act {
    None,
    /// A button for the call in Discord.
    Call(CallCmd),
    /// Set how loud somebody in the call is, or stop that.
    Person(Option<String>),
    /// Show others in the call, from this one on.
    Faces(usize),
    Open(What),
    Toggle(What),
    Close,
    /// Put the settings away into the bar.
    Minimize,
    App(String),
    Windows(String),
    Launch(String),
    Admin(String),
    NewWindow(String),
    Pin(String),
    Unpin(String),
    StartPin(String, bool),
    /// Into the folder on the bar, or out of it.
    InFolder(String, bool),
    ChooseForFolder,
    Uninstall(String),
    HideApp(String),
    ChooseIcon(String),
    ResetIcon(String),
    CloseApp(String),
    EndTask(String),
    EndProcess(u32),
    /// Everything that runs from this file.
    EndProgram(String),
    /// Choose one of the running programs.
    Task(String),
    /// Those that take the most memory first, or those that work the hardest.
    TaskSort(bool),
    /// Something from the jump list of an app.
    Jump(os::jump::To),
    /// Windows side by side, or back.
    Arrange,
    Window(isize),
    ShowDesktop,
    CloseWindow(isize),
    Media(os::media::Cmd),
    Timer(i64),
    Focus,
    TimerPause,
    TimerStop,
    Tab(Tab),
    /// Copy it and put it where the user was writing.
    Paste(u64),
    StashCopy(u64),
    StashPin(u64),
    StashDelete(u64),
    StashClear,
    Sort(Sort),
    /// Draw on a picture.
    Edit(String),
    TodoDone(usize),
    TodoDelete(usize),
    NoteOpen(u32),
    NoteDismiss(u32),
    /// To the window of a browser, and which question or download it is about.
    Web(isize, web::Order, u32),
    /// Let Windows know our browser, and open the page where it is chosen.
    OfferBrowser,
    NotesClear,
    CopyCode,
    Day(Date),
    Month,
    EventDelete(usize),
    Field(Field),
    Submit(Field),
    Slide(Slide),
    Result(usize),
    Session(Session),
    Wifi(bool),
    RefreshWifi,
    Bluetooth(bool),
    Connect(String, bool),
    Disconnect,
    Output(String),
    Mixer,
    Mute,
    Microphone,
    MuteApp(String, bool),
    Mode(os::power::Mode),
    Plan(u128),
    Tray(usize),
    TrayMenu(usize),
    Wallpaper(String),
    /// Which screen the next one is for; `None` for all.
    WallpaperFor(Option<isize>),
    ScreenDay(i64),
    Url(String),
    Reveal(String),
    Copy(String),
    Town(Town),
    Set(Change),
    Autostart(bool),
    /// Be the shell from the next sign-in on, or no longer.
    SignIn(bool),
    /// The answer in the setup window: what this program is started with next.
    Setup(&'static str),
    /// Ask for a new version now.
    Snip(Snip),
    /// Film a part of the screen, or stop doing so.
    Record,
    /// Copy the text in this picture.
    ReadText(String),
    LookForUpdate,
    Update,
    ColorPicker,
    Quit,
    RestartExplorer,
    /// Be the shell instead of Explorer for a while, or bring it back.
    Alone(bool),
    /// More time without Explorer.
    AloneMore,
}

#[derive(Clone, Debug, PartialEq)]
pub enum IconRef {
    Glyph(char),
    App(String),
    File(String),
}

#[derive(Clone)]
pub struct Hit {
    pub title: String,
    pub sub: String,
    pub icon: IconRef,
    pub act: Act,
    pub kind: &'static str,
    /// Further things to do: glyph, name, action.
    pub more: Vec<(char, &'static str, Act)>,
    pub score: i32,
}

#[derive(Clone, Debug)]
pub struct Timer {
    pub total: i64,
    pub ends: Instant,
    pub paused: Option<Duration>,
    pub focus: bool,
}
impl Timer {
    pub fn left(&self) -> Duration {
        self.paused.unwrap_or_else(|| self.ends.saturating_duration_since(Instant::now()))
    }
}

/// Something the pill says for a few seconds.
#[derive(Clone, Debug)]
pub struct Toast {
    pub note: os::notify::Note,
    pub until: Instant,
    /// Where a click leads.
    pub to: To,
}
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// Whoever sent it.
    Sender,
    Update,
    /// More time without Explorer.
    Alone,
    /// Where this file is.
    File(String),
}

/// What is known about new versions.
#[derive(Clone, Debug, Default)]
pub struct Update {
    /// The newest one, which may be the one that is running.
    pub release: Option<Release>,
    pub stage: Stage,
    /// When GitHub answered last, in local time.
    pub looked: Option<i64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Stage {
    #[default]
    Rest,
    Looking,
    Fetching(f32),
    /// In place; this copy is about to end.
    Ready,
    Failed(String),
}
impl Update {
    /// A version newer than this one.
    pub fn newer(&self) -> Option<&Release> {
        self.release.as_ref().filter(|r| r.version > Version::own())
    }
    pub fn busy(&self) -> bool {
        matches!(self.stage, Stage::Fetching(_) | Stage::Ready)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub digits: String,
    pub from: String,
    pub copied: bool,
    pub until: Instant,
}

/// A screenshot the pill has on offer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub id: u64,
    pub until: Instant,
    /// Its picture is still on the way there.
    pub away: bool,
}

/// So long before Explorer comes back it is said, and stays in the pill.
pub const ALONE_SOON: Duration = Duration::from_secs(120);

/// What the pill is showing while closed; the first that applies.
#[derive(Clone, Debug, PartialEq)]
pub enum Pill {
    Volume,
    /// A page wants something.
    Ask,
    Toast,
    Shot,
    Code,
    Recording,
    Timer,
    Loads,
    Media,
    /// When it starts, and its title.
    Next(i64, String),
    /// Explorer comes back.
    Alone,
    Idle,
}

pub struct State {
    pub cfg: Config,
    pub look: os::util::SystemLook,
    pub pal: Palette,
    /// The theme, also while everything is black.
    pub dark: bool,
    /// Taken from the wallpaper.
    pub accent: Color,
    /// Local time in seconds.
    pub now: i64,
    pub user: String,

    pub apps: Vec<os::apps::App>,
    pub wins: Vec<os::wins::Win>,
    /// Window → app id.
    pub owner: HashMap<isize, String>,
    pub names: HashMap<String, String>,
    pub active: isize,
    pub attention: HashSet<isize>,
    pub tasks: Vec<Task>,
    pub order: Vec<String>,
    pub taskbar_pins: Vec<String>,
    /// The same pins as Windows keeps them.
    pub shortcuts: Vec<smooth_core::tasks::Shortcut>,
    pub icons: RefCell<HashMap<String, Option<Rc<Bitmap>>>>,
    pub wanted: RefCell<HashSet<String>>,

    pub track: Option<os::media::Track>,
    pub players: Vec<os::media::Player>,
    pub cover: Option<(Arc<Pixels>, Rc<Bitmap>, Option<Color>)>,
    pub levels: [f32; os::audio::BANDS],
    pub sound: os::audio::Sound,
    pub mixer: bool,
    pub net: os::net::Net,
    pub battery: Option<os::power::Battery>,
    pub screens: Vec<os::power::Screen>,
    pub mode: Option<os::power::Mode>,
    pub plans: Vec<os::power::Plan>,
    pub in_use: os::privacy::InUse,
    /// The program of a Discord call, and since when it goes.
    pub call: Option<(String, Instant)>,
    /// What Discord itself says about it, if the user has set that up.
    pub voice: Voice,
    /// Whose volume is being set in the call, and the first of those who are shown.
    pub person: Option<String>,
    pub faces: usize,
    /// The page of the settings that wait in the bar.
    pub minimized: Option<Page>,

    pub stats: os::stats::Stats,
    pub cpu: VecDeque<f32>,
    pub traffic: VecDeque<(f32, f32)>,
    pub top: Vec<os::stats::Process>,
    /// The program chosen in the list of those running, and the order of that list.
    pub task: Option<String>,
    pub by_memory: bool,

    pub notes: Vec<os::notify::Note>,
    pub notes_denied: bool,
    pub toast: Option<Toast>,
    /// What each window of our browser said last.
    pub web: Vec<web::Report>,
    pub code: Option<Code>,
    pub shot: Option<Shot>,
    pub volume_until: Option<Instant>,
    pub tray: Vec<os::tray::Icon>,

    pub weather: Option<Weather>,
    pub towns: Vec<Town>,
    pub events: Vec<Event>,
    pub own: Vec<OwnEvent>,
    pub todos: Vec<Todo>,
    pub stash: Stash,
    pub screen: ScreenTime,
    pub update: Update,
    pub wallpaper: Option<Rc<Bitmap>>,
    pub wallpapers: Vec<String>,
    /// The screens a wallpaper can be chosen for, the main one first, and which one it is; `None` for all.
    pub wall_screens: Vec<(isize, smooth_core::Rect)>,
    pub wall_for: Option<isize>,
    pub recent: Vec<(String, String)>,
    /// The jump list of the app whose menu was open last.
    pub jumps: (String, Vec<os::jump::Jump>),
    pub timer: Option<Timer>,
    /// When Explorer comes back, while there is none.
    pub alone_until: Option<Instant>,
    /// Since when the screen is being filmed.
    pub recording: Option<Instant>,

    // The interface itself.
    pub tab: Tab,
    pub day: Date,
    pub month: bool,
    pub drafts: BTreeMap<Field, TextBox>,
    pub field: Option<Field>,
    pub results: Vec<Hit>,
    /// What the list of copied things shows, and which part of them.
    pub clips: Vec<u64>,
    pub sort: Sort,
    /// Which of them, in search, in that list and in the switcher.
    pub selected: usize,
    pub screen_day: i64,
    pub wifi_ask: Option<String>,
    pub switch: Vec<isize>,
    pub monitor: isize,
    /// The main one of the screens with a bar.
    pub main: isize,
    pub autostart: bool,
    /// Whether Lasur is the shell from the next sign-in on. `None`: it is not installed.
    pub sign_in: Option<bool>,
    /// Whether it is the shell since signing in, not just for a while.
    pub session: bool,
}

/// The colours with what the user set about the glass.
pub fn palette(dark: bool, accent: Color, l: &smooth_core::config::Look) -> Palette {
    let mut p = Palette::new(dark, accent, l.tint);
    p.rim.a = (p.rim.a * l.rim).min(1.0);
    p.gloss.a = l.gloss * 0.34;
    p
}
/// Those of the glass, or white on black under any theme.
pub fn colours(black: bool, dark: bool, accent: Color, l: &smooth_core::config::Look) -> Palette {
    if !black {
        return palette(dark, accent, l);
    }
    let none = Color::BLACK.alpha(0.0);
    Palette { tint: (Color::BLACK, Color::BLACK), solid: Color::BLACK, rim: none, gloss: none, ..palette(true, accent, l) }
}

impl State {
    pub fn new(cfg: Config, look: os::util::SystemLook) -> State {
        let accent = smooth_core::color::rgb(0x7aa2f7);
        let now = os::util::local_now();
        State {
            pal: palette(true, accent, &cfg.look),
            dark: true,
            cfg,
            look,
            accent,
            now,
            user: String::new(),
            apps: vec![],
            wins: vec![],
            owner: Default::default(),
            names: Default::default(),
            active: 0,
            attention: Default::default(),
            tasks: vec![],
            order: vec![],
            taskbar_pins: vec![],
            shortcuts: vec![],
            icons: Default::default(),
            wanted: Default::default(),
            track: None,
            players: vec![],
            cover: None,
            levels: Default::default(),
            sound: Default::default(),
            mixer: false,
            net: Default::default(),
            battery: None,
            screens: vec![],
            mode: None,
            plans: vec![],
            in_use: Default::default(),
            call: None,
            voice: Voice::Off,
            person: None,
            faces: 0,
            minimized: None,
            stats: Default::default(),
            cpu: Default::default(),
            traffic: Default::default(),
            top: vec![],
            notes: vec![],
            notes_denied: false,
            toast: None,
            web: vec![],
            code: None,
            shot: None,
            volume_until: None,
            tray: vec![],
            weather: None,
            towns: vec![],
            events: vec![],
            own: vec![],
            todos: vec![],
            stash: Default::default(),
            screen: Default::default(),
            update: Update::default(),
            wallpaper: None,
            wallpapers: vec![],
            wall_screens: vec![],
            wall_for: None,
            task: None,
            by_memory: true,
            recent: vec![],
            timer: None,
            alone_until: None,
            recording: None,
            jumps: Default::default(),
            tab: Tab::Stash,
            day: Date::of(now),
            month: false,
            drafts: Default::default(),
            field: None,
            results: vec![],
            clips: vec![],
            sort: Sort::All,
            selected: 0,
            screen_day: 0,
            wifi_ask: None,
            switch: vec![],
            monitor: 0,
            main: 0,
            autostart: false,
            sign_in: None,
            session: false,
        }
    }
    pub fn today(&self) -> Date {
        Date::of(self.now)
    }
    pub fn h24(&self) -> bool {
        use smooth_core::config::Clock;
        match self.cfg.general.clock {
            Clock::Auto => self.look.h24,
            Clock::H24 => true,
            Clock::H12 => false,
        }
    }
    pub fn clock(&self, minutes: i64) -> String {
        smooth_core::date::clock(minutes, self.h24())
    }
    pub fn draft(&self, f: Field) -> &str {
        self.drafts.get(&f).map_or("", |t| t.text.as_str())
    }
    /// Which of the listed clips to begin with: the one copied last. Those kept for good stand above
    /// it. In a search the best is always the first.
    pub fn newest(&self) -> usize {
        let kept = |id: &u64| self.stash.get(*id).is_some_and(|i| i.pinned);
        self.clips.iter().position(|id| !kept(id)).filter(|_| self.draft(Field::Clips).trim().is_empty()).unwrap_or(0)
    }
    /// The picture for an app or file, or nothing yet; a missing one is asked for.
    pub fn icon(&self, key: &str) -> Option<Rc<Bitmap>> {
        let icons = self.icons.borrow();
        match icons.get(key) {
            Some(i) => i.clone(),
            None => {
                self.wanted.borrow_mut().insert(key.to_string());
                None
            }
        }
    }
    /// The app behind a notification. Some programs send theirs under a name of their own.
    pub fn sender(&self, n: &os::notify::Note) -> String {
        let (id, name) = (&n.aumid, &n.app);
        let under = |a: &str| id.strip_prefix(a).is_some_and(|r| r.starts_with('.'));
        let app = self.apps.iter().find(|a| a.id == *id).or_else(|| self.apps.iter().filter(|a| under(&a.id)).max_by_key(|a| a.id.len()));
        app.or_else(|| self.apps.iter().find(|a| !name.is_empty() && a.name == *name)).map_or(id, |a| &a.id).clone()
    }
    pub fn app_name(&self, id: &str) -> String {
        if let Some(a) = self.app(id) {
            return a.name.clone();
        }
        self.names.get(id).cloned().unwrap_or_else(|| os::util::file_stem(id))
    }
    pub fn app(&self, id: &str) -> Option<&os::apps::App> {
        self.apps.iter().find(|a| a.id == id)
    }
    pub fn pins(&self) -> &[String] {
        self.cfg.bar.pins.as_deref().unwrap_or(&self.taskbar_pins)
    }
    /// Whether the bar of a screen leaves out what is on the others.
    fn own_only(&self, monitor: isize) -> bool {
        let b = &self.cfg.bar;
        b.all_screens && (b.apps_on == AppsOn::Own || b.apps_on == AppsOn::MainAndOwn && monitor != self.main)
    }
    /// The app buttons of one screen.
    pub fn tasks_on(&self, monitor: isize) -> Vec<Task> {
        if !self.own_only(monitor) {
            return self.tasks.clone();
        }
        smooth_core::tasks::only(&self.tasks, monitor == self.main, |h| self.wins.iter().any(|w| w.hwnd == h && w.monitor == monitor))
    }
    /// The windows an app button of that screen stands for, front to back. If they are all elsewhere, those.
    pub fn windows_on(&self, id: &str, monitor: isize) -> Vec<&os::wins::Win> {
        let all: Vec<_> = self.wins.iter().filter(|w| self.owner.get(&w.hwnd).is_some_and(|o| o == id)).collect();
        let own: Vec<_> = all.iter().copied().filter(|w| w.monitor == monitor).collect();
        if own.is_empty() || !self.own_only(monitor) {
            all
        } else {
            own
        }
    }
    /// The tab the notch opens with: what it is showing, or else the last one.
    pub fn notch_tab(&self) -> Tab {
        match self.pill() {
            _ if self.call.is_some() => Tab::Call,
            Pill::Media => Tab::Media,
            Pill::Timer => Tab::Timer,
            Pill::Loads => Tab::Loads,
            Pill::Next(..) => Tab::Day,
            _ => self.tab,
        }
    }
    /// Who uses the microphone has changed.
    pub fn listening(&mut self, v: os::privacy::InUse) {
        self.in_use = v;
        self.calls();
    }
    /// Discord knows best whether there is a call. If it does not tell, its use of the microphone does.
    // shortcut: it opens that for a test too, and then both look the same.
    pub fn calls(&mut self) {
        let discord = |p: &&String| matches!(os::util::file_stem(p).to_lowercase().as_str(), "discord" | "discordptb" | "discordcanary");
        let exe = self.in_use.microphone.iter().find(discord).cloned();
        let on = if let Voice::In { room, .. } = &self.voice { room.is_some() } else { exe.is_some() };
        let app = || self.apps.iter().find(|a| a.name == "Discord").map_or("Discord".into(), |a| a.id.clone());
        self.call = on.then(|| (exe.unwrap_or_else(app), self.call.as_ref().map_or_else(Instant::now, |c| c.1)));
    }
    pub fn recolour(&mut self, dark: bool, accent: Color) {
        self.dark = dark;
        self.pal = colours(self.cfg.bar.black, dark, accent, &self.cfg.look);
    }
    pub fn notch_pal(&self) -> Palette {
        colours(!self.cfg.bar.notch_glass, self.dark, self.pal.accent, &self.cfg.look)
    }
    pub fn pill(&self) -> Pill {
        let now = Instant::now();
        let toast = self.toast.as_ref().map(|t| t.until).filter(|t| *t > now);
        let shot = self.shot.map(|s| s.until).filter(|t| *t > now);
        if self.volume_until.is_some_and(|t| t > now) {
            Pill::Volume
        } else if self.question().is_some() {
            Pill::Ask
        } else if shot.is_some() && shot > toast {
            // Of these two whichever came last.
            Pill::Shot
        } else if toast.is_some() {
            Pill::Toast
        } else if self.code.as_ref().is_some_and(|c| c.until > now) {
            Pill::Code
        } else if self.recording.is_some() {
            Pill::Recording
        } else if self.alone_until.is_some_and(|t| t <= now + ALONE_SOON) {
            Pill::Alone
        } else if self.timer.is_some() {
            Pill::Timer
        } else if web::progress(self.loads().map(|l| l.1)).is_some() {
            Pill::Loads
        } else if self.track.as_ref().is_some_and(|t| t.playing) {
            Pill::Media
        } else if let Some((start, title)) = self.next_event() {
            Pill::Next(start, title.into())
        } else if self.track.is_some() {
            Pill::Media
        } else if self.alone_until.is_some() {
            Pill::Alone
        } else {
            Pill::Idle
        }
    }
    /// The first question of a page, and the window to answer.
    pub fn question(&self) -> Option<(isize, &web::Question)> {
        self.web.iter().find_map(|r| Some((r.window, r.ask.as_ref()?)))
    }
    /// The downloads of all windows, the last one first.
    pub fn loads(&self) -> impl Iterator<Item = (isize, &web::Load)> {
        self.web.iter().flat_map(|r| r.loads.iter().rev().map(|l| (r.window, l)))
    }
    /// How long there is no Explorer yet, in words. Rounded up, so that it never says nothing.
    pub fn alone_left(&self) -> Option<String> {
        let s = self.alone_until?.saturating_duration_since(Instant::now()).as_secs() as i64;
        Some(smooth_core::i18n::span((s / 60 + 1) * 60))
    }
    /// Does a program want the user?
    pub fn alert(&self, t: &Task) -> bool {
        t.windows.iter().any(|w| self.attention.contains(w))
    }
    /// The first event starting within the hour, own ones included.
    fn next_event(&self) -> Option<(i64, &str)> {
        let events = self.events.iter().filter(|e| !e.all_day).map(|e| (e.start, e.title.as_str()));
        // Without a time they are kept at midnight.
        let own = self.own.iter().filter(|e| minutes(e.start) != 0).map(|e| (e.start, e.title.as_str()));
        events.chain(own).filter(|e| (self.now - 300..=self.now + 3600).contains(&e.0)).min_by_key(|e| e.0)
    }
    /// Events of one day, own ones included, in order: start, end, title, place, index of an own event.
    pub fn agenda(&self, day: Date) -> Vec<(i64, i64, String, String, Option<usize>)> {
        let (a, b) = (day.at(0), day.add(1).at(0));
        let mut v: Vec<_> = self
            .events
            .iter()
            .filter(|e| e.start < b && e.end.max(e.start + 1) > a)
            .map(|e| (if e.all_day { a } else { e.start }, if e.all_day { b } else { e.end }, e.title.clone(), e.place.clone(), None))
            .collect();
        v.extend(self.own.iter().enumerate().filter(|(_, e)| e.start >= a && e.start < b).map(|(i, e)| (e.start, e.start, e.title.clone(), String::new(), Some(i))));
        v.sort_by(|a, b| a.0.cmp(&b.0).then(a.2.cmp(&b.2)));
        v
    }
    pub fn unread(&self) -> usize {
        self.notes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_second_screen_shows_what_is_on_it() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        st.main = 1;
        for (hwnd, id, monitor) in [(10, "a", 1), (11, "a", 2), (12, "b", 1)] {
            st.wins.push(os::wins::Win { hwnd, title: "x".into(), aumid: id.into(), exe: String::new(), pid: 1, minimized: false, monitor });
            st.owner.insert(hwnd, id.into());
        }
        let task = |id: &str, windows: &[isize], pinned| Task { id: id.into(), windows: windows.to_vec(), pinned };
        st.tasks = vec![task("pin", &[], true), task("a", &[10, 11], false), task("b", &[12], false)];
        let shown = |st: &State, m| st.tasks_on(m).iter().map(|t| format!("{}{}", t.id, t.windows.len())).collect::<Vec<_>>().join(" ");
        let windows = |st: &State, id, m| st.windows_on(id, m).iter().map(|w| w.hwnd).collect::<Vec<_>>();
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "pin0 a2 b1".into()));
        st.cfg.bar.apps_on = AppsOn::MainAndOwn;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a2 b1".into(), "a1".into()));
        assert_eq!((windows(&st, "a", 1), windows(&st, "a", 2)), (vec![10, 11], vec![11]));
        assert_eq!(windows(&st, "b", 2), [12], "better the one elsewhere than a second one");
        st.cfg.bar.apps_on = AppsOn::Own;
        assert_eq!((shown(&st, 1), shown(&st, 2)), ("pin0 a1 b1".into(), "a1".into()));
        // With a single bar nothing may go missing.
        st.cfg.bar.all_screens = false;
        assert_eq!(shown(&st, 1), "pin0 a2 b1");
    }
    #[test]
    fn a_call_is_discord_at_the_microphone() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let by = |all: &[&str]| os::privacy::InUse { microphone: all.iter().map(|s| s.to_string()).collect(), ..Default::default() };
        st.listening(by(&[r"C:\L\Elgato\WaveLink.exe", r"C:\L\ESDDiscord.exe"]));
        assert!(st.call.is_none() && st.notch_tab() != Tab::Call);
        st.listening(by(&[r"C:\L\Elgato\WaveLink.exe", r"C:\L\Discord\app-1\Discord.exe"]));
        let since = st.call.as_ref().unwrap().1;
        assert_eq!(st.notch_tab(), Tab::Call);
        // Somebody else at the microphone does not start it anew.
        st.listening(by(&[r"C:\L\Discord\app-1\Discord.exe", r"C:\obs.exe"]));
        assert_eq!(st.call.as_ref().unwrap().1, since);
        st.listening(by(&[]));
        assert!(st.call.is_none());
        // What Discord says counts more than the microphone.
        st.listening(by(&[r"C:\L\Discord\app-1\Discord.exe"]));
        st.voice = Voice::In { room: None, muted: false, deaf: false, me: String::new() };
        st.calls();
        assert!(st.call.is_none());
        st.listening(by(&[]));
        st.voice = Voice::In { room: Some(Default::default()), muted: false, deaf: false, me: String::new() };
        st.calls();
        assert!(st.call.is_some());
    }
    #[test]
    fn what_a_browser_says_is_in_the_pill() {
        use web::{Load, Order, Question, Report, Stage, Want};
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let load = |id, stage| Load { id, path: "a.zip".into(), got: 1, all: 4, stage };
        st.web = vec![Report { window: 1, loads: vec![load(1, Stage::Done)], ..Default::default() }];
        assert!(st.pill() == Pill::Idle && st.loads().count() == 1);
        st.web.push(Report { window: 2, loads: vec![load(1, Stage::Going)], ..Default::default() });
        assert!(st.pill() == Pill::Loads && st.notch_tab() == Tab::Loads);
        st.web[1].ask = Some(Question { id: 7, host: "a.de".into(), want: Want::Camera });
        assert!(st.pill() == Pill::Ask && st.question().map(|q| (q.0, q.1.id)) == Some((2, 7)));
        st.web[1].sound = Some("Song".into());
        let to = |id| crate::views::home::player_target(&st, id);
        assert!(matches!(to("MSEdgeWebView2.exe"), Some(Act::Web(2, Order::Show, 0))) && to("").is_none());
    }
    #[test]
    fn a_holiday_lasts_all_day() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        st.events = vec![Event { title: "Holiday".into(), place: String::new(), start: d.at(0), end: d.add(2).at(0), all_day: true }];
        for day in [d, d.add(1)] {
            let v = st.agenda(day);
            assert_eq!((v.len(), v[0].0, v[0].1), (1, day.at(0), day.add(1).at(0)));
        }
        assert!(st.agenda(d.add(2)).is_empty());
    }
    #[test]
    fn the_pill_shows_events_of_your_own() {
        let mut st = State::new(Config::default(), os::util::SystemLook { dark: true, transparency: true, animations: true, h24: true, language: "en", accent: None });
        let d = Date::new(2026, 12, 24);
        let own = |title: &str, start| OwnEvent { title: title.into(), start };
        st.now = d.at(14 * 60 + 30);
        st.own = vec![own("Later", d.at(16 * 60)), own("Dentist", d.at(15 * 60))];
        assert_eq!(st.pill(), Pill::Next(d.at(15 * 60), "Dentist".into()));
        st.events = vec![Event { title: "Call".into(), place: String::new(), start: d.at(14 * 60 + 45), end: d.at(15 * 60), all_day: false }];
        assert_eq!(st.pill(), Pill::Next(d.at(14 * 60 + 45), "Call".into()));
        // One without a time is kept at midnight, and does not start then.
        st.now = d.at(23 * 60 + 30);
        st.own = vec![own("Birthday", d.add(1).at(0))];
        assert_eq!(st.next_event(), None);
        // The end of the time without Explorer matters more only when it is near.
        let min = |m: u64| Some(Instant::now() + Duration::from_secs(m * 60));
        (st.own, st.alone_until) = (vec![], min(10));
        assert_eq!((st.pill(), st.alone_left().as_deref()), (Pill::Alone, Some("10m")));
        st.timer = Some(Timer { total: 60, ends: Instant::now(), paused: None, focus: false });
        assert_eq!(st.pill(), Pill::Timer);
        st.alone_until = min(1);
        assert_eq!(st.pill(), Pill::Alone);
    }
}
