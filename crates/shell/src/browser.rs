//! Our own browser. Like the windows for files and videos it is a process of its own. Pages come from the engine that is
//! part of Windows; tabs, addresses and everything around them is ours, and lists lie on the page as glass.
//!
//! What a page asks for and what is being downloaded goes to the notch. If there is none, the window shows it itself.
use crate::extras::{self, Found};
use crate::files::{colours, fill, look, Look};
use crate::ui::{g, Role};
use crate::uia::{self, Ask as Asked, Thing};
use smooth_compose::{Align, Backdrop, Bitmap, Gfx, Glass, GlassStyle, Layer, Painter, Shape, TextStyle};
use smooth_core::color::{Color, Palette};
use smooth_core::ext::{self, Right};
use smooth_core::i18n::tr;
use smooth_core::web::{self, Book, Load, Order, Question, Report, Site, Stage};
use smooth_core::{rect, store, Rect};
use smooth_platform::pages::{Ask, Download, Engine, Extension, Ground, Page, Popup, Said, Say, Stroke};
use smooth_platform::util::{self, hwnd};
use smooth_platform::{folder, pages, rename};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{OleInitialize, RevokeDragDrop};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::ContainerVisual;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows_numerics::{Vector2, Vector3};

const NEWS: u32 = WM_APP + 1;
const TYPED: u32 = WM_APP + 3;
/// From the notch: an `Order`, and the number of what it is about.
pub const ORDER: u32 = WM_APP + 9;
/// From the bar: the notch is somewhere else now.
pub const NOTCH: u32 = WM_APP + 10;
/// Timers: write down what changed, tell about downloads, and take a note away.
const KEEP: usize = 1;
const TELL: usize = 2;
const NOTE: usize = 3;
/// Look how large the small page of an extension wants to be.
const MEASURE: usize = 4;
pub const CLASS: PCWSTR = w!("LasurBrowser");
const PRIVATE: PCWSTR = w!("LasurPrivate");
const SMALLEST: (f32, f32) = (520.0, 320.0);
const TABS: f32 = 42.0;
const HEAD: f32 = 88.0;
/// Room for closing, maximizing and minimizing.
const SIGNS: f32 = 132.0;
/// How far beside the row a tab has to be dragged to leave it.
const AWAY: f32 = 24.0;
const ROW: f32 = 40.0;
/// The colour of the wallpaper is only known to the bar.
const WALL: Color = smooth_core::color::rgb(0x7aa2f7);

mod s {
    pub const FORWARD: char = '\u{E72A}';
    pub const STAR: char = '\u{E734}';
    pub const STARRED: char = '\u{E735}';
    pub const MAX: char = '\u{E922}';
    pub const RESTORE: char = '\u{E923}';
    pub const PRINT: char = '\u{E749}';
    pub const SMALL: char = '\u{EE49}';
    pub const WINDOW: char = '\u{E78B}';
    pub const PUZZLE: char = '\u{EA86}';
    pub const WARN: char = '\u{E7BA}';
}

#[derive(Clone, Debug, PartialEq)]
enum Do {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Window,
    Private,
    Back,
    Forward,
    /// Load it again, or stop loading.
    Reload,
    Address,
    Star,
    Guard,
    Silence(usize),
    Menu(Kind),
    Visit(String),
    Unmark(String),
    Forget(String),
    Open(u32),
    Cancel(u32),
    Reveal(u32),
    Answer(u32, bool),
    Small,
    /// Open what an extension shows when it is clicked, or its settings.
    Extra(String),
    Options(String),
    Switch(String, bool),
    /// Put it beside the address, or take it away from there.
    Pin(String, bool),
    /// Ask whether it may be added, updated or removed, and the answer.
    Fetch(String),
    Renew(String),
    Drop(String),
    Sure(bool),
    /// Only to be read.
    Nothing,
    Print,
    Clear,
    Minimize,
    Maximize,
    Close,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Menu,
    Marks,
    Visits,
    Loads,
    Extras,
    /// The small page of an extension.
    Card,
    /// Whether an extension may come or go.
    Sure,
    /// What was meant, while somebody types an address.
    Guess,
    Ask,
    Note,
}
struct Spot {
    r: Rect,
    act: Do,
    name: String,
}
struct Row {
    glyph: char,
    icon: Option<Rc<Bitmap>>,
    text: String,
    sub: String,
    act: Do,
    /// More buttons, from the end on.
    more: Vec<(char, Do, &'static str)>,
    /// How far something has come.
    part: Option<f32>,
}
impl Row {
    fn new(glyph: char, text: &str, act: Do) -> Row {
        Row { glyph, icon: None, text: text.into(), sub: String::new(), act, more: vec![], part: None }
    }
    fn site(s: &Site, glyph: char) -> Row {
        let text = if s.title.is_empty() { web::host(&s.url) } else { &s.title };
        Row { sub: web::host(&s.url).into(), ..Row::new(glyph, text, Do::Visit(s.url.clone())) }
    }
}
/// A list, a question or a note that lies on the page.
struct Pop {
    kind: Kind,
    head: String,
    rows: Vec<Row>,
    /// The row that Enter takes.
    on: Option<usize>,
    top: f32,
}
struct Tab {
    id: u32,
    /// The window it is in. What the page says goes there.
    home: Rc<Cell<isize>>,
    page: Option<Rc<Page>>,
    visual: ContainerVisual,
    /// It is being made.
    made: bool,
    /// Who opened it, and wants to know the page.
    from: Option<Popup>,
    /// The number of that tab.
    by: u32,
    url: String,
    title: String,
    icon: Option<Rc<Bitmap>>,
    loading: bool,
    way: (bool, bool),
    sound: bool,
    /// Its process has ended.
    dead: bool,
}
impl Tab {
    fn name(&self) -> &str {
        match () {
            _ if !self.title.is_empty() => &self.title,
            _ if self.url.is_empty() => tr("New tab"),
            _ => web::host(&self.url),
        }
    }
}
/// An extension, and what the engine knows of it once there is a page.
struct Extra {
    found: Found,
    icon: Option<Rc<Bitmap>>,
    it: Option<Extension>,
}
impl Extra {
    fn on(&self) -> bool {
        self.it.as_ref().is_none_or(|i| i.on)
    }
    /// What a click on it does.
    fn act(&self) -> Do {
        let (id, m) = (self.found.id.clone(), &self.found.m);
        match () {
            _ if !self.on() => Do::Nothing,
            _ if m.popup.is_some() => Do::Extra(id),
            _ if m.options.is_some() => Do::Options(id),
            _ => Do::Nothing,
        }
    }
}
#[derive(Default)]
struct Extras {
    list: Vec<Extra>,
    /// Newer versions that may more than the user said yes to.
    waiting: Vec<Found>,
    /// Whether the engine was given what it did not know.
    told: bool,
}
impl Extras {
    fn get(&self, id: &str) -> Option<&Extra> {
        self.list.iter().find(|e| e.found.id == id)
    }
    /// Read again what is there.
    fn read(&mut self, known: Option<&[Extension]>) {
        let it = |id: &str| match known {
            Some(all) => all.iter().find(|e| e.id == id).cloned(),
            None => self.get(id).and_then(|e| e.it.clone()),
        };
        let icon = |f: &Found| smooth_platform::image::load(f.dir.join(f.m.icon.as_ref()?).to_str()?, 48).ok().map(|i| Bitmap::new(i.w, i.h, i.bgra));
        let all = extras::all().into_iter().map(|f| Extra { it: it(&f.id), icon: icon(&f), found: f });
        // What the engine does not have was not finished.
        self.list = all.filter(|e| known.is_none() || e.it.is_some()).collect();
    }
}
enum Sure {
    Add(Found),
    Drop(String),
}
/// The small page of an extension, on a list without rows.
struct Card {
    id: u32,
    url: String,
    visual: ContainerVisual,
    page: Option<Rc<Page>>,
    /// How large it wants to be, and how often that was asked.
    size: (f32, f32),
    asked: u8,
}
enum News {
    Said(u32, Said),
    Engine(Result<Engine>),
    Page(u32, Result<Page>),
    Small(bool),
    Cleared(bool),
    Extras(Vec<Extension>),
    /// Whether the engine took it, and whether nobody has to be told.
    Added(Found, bool, bool),
    Got(Got),
    Size(u32, String),
}
#[derive(Clone, PartialEq)]
enum Press {
    None,
    Spot(Do),
    Page,
    /// A tab is moved along the row: its number, and where in it the pointer is.
    Drag(u32, (f32, f32)),
}
/// What a movement of the mouse makes of a pressed tab.
enum Pull {
    Begin(usize),
    /// It is the only one, so the window goes along.
    Window,
    Out(u32, (f32, f32)),
}
/// The row at the top: where it begins, where the signs of the window are, how wide a tab is, and where each of them
/// begins. The last place is the one for a new tab.
#[derive(Default)]
struct Lane {
    start: f32,
    end: f32,
    w: f32,
    xs: Vec<f32>,
}

struct Win {
    h: HWND,
    root: ContainerVisual,
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    glass: Glass,
    /// Tabs and the address, and what a tab without a page shows.
    chrome: Layer,
    still: Layer,
    stage: ContainerVisual,
    pop: (Glass, Layer),
    engine: Option<Engine>,
    /// Why there is none.
    oops: Option<String>,
    private: bool,
    search: smooth_core::config::Engine,
    /// One for all windows.
    book: Rc<RefCell<Book>>,
    tabs: Vec<Tab>,
    on: usize,
    /// Pages that are closed but still download something.
    rest: Vec<(u32, Rc<Page>)>,
    gone: Rc<RefCell<Vec<Site>>>,
    asks: Vec<(u32, u32, Ask)>,
    /// The page that made a sound last. It stays so while it is paused.
    sounded: Option<u32>,
    /// Of which tab it is, and when it was heard of.
    loads: Vec<(u32, u32, Download)>,
    told: Report,
    /// The notch has taken the question.
    notch: bool,
    list: Option<Pop>,
    /// One for all windows.
    extras: Rc<RefCell<Extras>>,
    card: Option<Card>,
    sure: Option<Sure>,
    typing: Option<isize>,
    k: f32,
    size: (f32, f32),
    placed: (f32, f32, f32, bool),
    look: Look,
    pal: Palette,
    spots: Vec<Spot>,
    /// Where the address stands.
    field: Rect,
    dirty: bool,
    over: (f32, f32),
    hot: Option<usize>,
    press: Press,
    /// Where the button went down.
    down: (f32, f32),
    lane: Lane,
    /// From where to where the notch lies over the tabs.
    gap: Option<(f32, f32)>,
    /// The window hangs on a tab that is dragged, and can be put in with others.
    loose: bool,
    /// Where a tab that is held over this window would go.
    mark: Option<usize>,
    on_page: bool,
    ring: Option<usize>,
    /// When the middle button was last let go over the page: what opens then stays behind.
    middle: Option<Instant>,
    maximized: bool,
    full: Option<WINDOWPLACEMENT>,
    /// The window is gone, and only waits for downloads.
    closing: bool,
}
thread_local! {
    static WINS: RefCell<Vec<Win>> = const { RefCell::new(vec![]) };
    /// The window whose turn it is.
    static NOW: Cell<isize> = const { Cell::new(0) };
    static COUNT: Cell<u32> = const { Cell::new(0) };
    /// Work on other threads, and whom it is for.
    static LATER: RefCell<Vec<(isize, std::sync::mpsc::Receiver<Got>)>> = const { RefCell::new(vec![]) };
    static HEARD: RefCell<VecDeque<(isize, News)>> = const { RefCell::new(VecDeque::new()) };
}
/// Something with all windows. The same is forbidden in here as in `with`.
fn all<T>(f: impl FnOnce(&mut Vec<Win>) -> T) -> Option<T> {
    WINS.try_with(|w| w.try_borrow_mut().ok().map(|mut w| f(&mut w))).ok().flatten()
}
/// Nothing in here may move the window, close a page, give it the keyboard or wait for a message.
fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    let now = NOW.get();
    all(|w| w.iter_mut().find(|w| util::id(w.h) == now).map(f)).flatten()
}
/// Do it as this window.
fn inside<T>(h: HWND, f: impl FnOnce() -> T) -> T {
    let was = NOW.replace(util::id(h));
    let r = f();
    NOW.set(was);
    r
}
/// Tabs, questions and downloads have numbers that no other window has.
fn number() -> u32 {
    COUNT.set(COUNT.get() + 1);
    COUNT.get()
}
/// Another window that is open.
fn other(h: HWND) -> Option<HWND> {
    all(|w| w.iter().find(|w| w.h != h && !w.closing).map(|w| w.h)).flatten()
}
/// How wide a tab is, and where each of `n` and the button for a new one begin, without anything under the gap.
fn slots(n: usize, (start, end): (f32, f32), gap: Option<(f32, f32)>) -> (f32, Vec<f32>) {
    let mut w = 220.0;
    loop {
        let mut x = start;
        let xs = (0..=n)
            .map(|i| {
                let wide = if i == n { 38.0 } else { w };
                if let Some((_, b)) = gap.filter(|(a, b)| x < *b && x + wide > *a) {
                    x = b;
                }
                x += wide;
                x - wide
            })
            .collect();
        // Some of the row stays free to move the window.
        if x + 52.0 <= end || w <= 10.0 {
            return (w, xs);
        }
        w -= 1.0;
    }
}
/// What another thread has found.
enum Got {
    One(Option<Found>),
    Newer(Vec<Found>),
}
fn testing() -> bool {
    cfg!(test) || std::env::var_os("SMOOTH_TEST").is_some()
}
fn news(h: isize, n: News) {
    // A page may still say something while the thread ends.
    let _ = HEARD.try_with(|q| q.borrow_mut().push_back((h, n)));
    unsafe {
        if PostMessageW(Some(hwnd(h)), NEWS, WPARAM(0), LPARAM(0)).is_err() {
            // That window is gone, but others may wait for the same.
            if let Some(h) = other(hwnd(h)) {
                let _ = PostMessageW(Some(h), NEWS, WPARAM(0), LPARAM(0));
            }
        }
    }
}

fn words(size: f32, weight: u16, align: Align, color: Color) -> TextStyle {
    TextStyle { size, weight, align, color, wrap: false }
}
fn want(w: web::Want) -> &'static str {
    use web::Want::*;
    match w {
        Camera => tr("wants to use your camera"),
        Microphone => tr("wants to use your microphone"),
        Location => tr("wants to know where you are"),
        Notifications => tr("wants to send you notifications"),
        Clipboard => tr("wants to read what you copied"),
    }
}
/// What is said about a question, here and in the notch.
pub fn question(q: &Question) -> String {
    // The end says whose it is, so a long one loses its beginning.
    let n = q.host.chars().count();
    let host = if n > 32 { format!("…{}", q.host.chars().skip(n - 31).collect::<String>()) } else { q.host.clone() };
    format!("{host} {}", want(q.want))
}
/// The sign of what it wants.
pub fn wants(w: web::Want) -> char {
    match w {
        web::Want::Camera => g::CAMERA,
        web::Want::Microphone => g::MIC,
        web::Want::Location => g::GLOBE,
        web::Want::Notifications => g::BELL,
        web::Want::Clipboard => g::PASTE,
    }
}
/// How far a download is, in words.
pub fn progress(l: &Load) -> String {
    let size = |n: i64| folder::size_text(n.max(0) as u64);
    match l.stage {
        Stage::Going if l.all > 0 => format!("{:.0} % · {}", l.part() * 100.0, size(l.all)),
        Stage::Going => size(l.got),
        Stage::Done => size(l.got.max(l.all)),
        Stage::Failed => tr("Not finished").into(),
    }
}
/// The keys that are ours. All others belong to the page, and the engine has its own, such as Ctrl+F and F5.
fn mine((k, ctrl, shift, alt): Stroke) -> bool {
    let k = VIRTUAL_KEY(k);
    match k {
        VK_F11 | VK_F6 => true,
        VK_TAB | VK_F4 => ctrl,
        VK_D if alt => true,
        VK_T | VK_W | VK_L | VK_D | VK_H | VK_J if ctrl && !alt => true,
        VK_N | VK_PRIOR | VK_NEXT if ctrl && !alt => true,
        VK_O if ctrl && shift => true,
        _ if (VK_1.0..=VK_9.0).contains(&k.0) => ctrl && !alt && !shift,
        _ => false,
    }
}

fn right(r: &Right) -> Row {
    let (glyph, text, sub) = match r {
        Right::Everywhere => (s::WARN, tr("Reads and changes everything on all websites"), ""),
        Right::Sites(s) => (g::GLOBE, tr("Reads and changes these websites"), s.as_str()),
        Right::Visits => (g::CLOCK, tr("Sees which pages you visit"), ""),
        Right::Copied => (g::FILE, tr("Reads what you copied"), ""),
        Right::Programs => (s::WARN, tr("Talks to other programs on this computer"), ""),
        Right::Way => (s::WARN, tr("Changes how you reach the internet"), ""),
    };
    Row { sub: sub.into(), ..Row::new(glyph, text, Do::Nothing) }
}

impl Win {
    fn style(&mut self) -> Result<()> {
        self.pal = colours(&self.look, WALL);
        let solid = self.look.2 || self.look.3;
        let backdrop = || if solid { Backdrop::Solid } else { Backdrop::Live };
        self.glass.style(&GlassStyle::new(&self.gfx, backdrop(), self.k, 0.0, 0.0)?, &self.pal)?;
        self.pop.0.style(&GlassStyle::new(&self.gfx, backdrop(), self.k, 0.6, 0.0)?, &self.pal)?;
        for p in self.tabs.iter().filter_map(|t| t.page.as_ref()) {
            p.dark(self.pal.dark);
        }
        self.dirty = true;
        Ok(())
    }
    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.on)
    }
    fn page(&self) -> Option<Rc<Page>> {
        self.tab().filter(|t| !t.dead).and_then(|t| t.page.clone())
    }
    fn of(&mut self, id: u32) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    /// The page that gets the mouse and the keyboard, and where it is.
    fn aimed(&self) -> Option<(Rc<Page>, Rect)> {
        match self.card_place() {
            Some(r) => Some((self.card.as_ref()?.page.clone()?, r)),
            None => Some((self.page()?, self.ground())),
        }
    }
    /// Is this the extension whose small page is open?
    fn showing(&self, id: &str) -> bool {
        self.card.as_ref().is_some_and(|c| c.url.split('/').nth(2) == Some(id))
    }
    fn card_place(&self) -> Option<Rect> {
        let r = self.list_place(self.list.as_ref().filter(|l| l.kind == Kind::Card && self.card.is_some())?);
        Some(rect(r.x + 6.0, r.y + 40.0, r.w - 12.0, r.h - 46.0))
    }
    /// Where the page lies.
    fn ground(&self) -> Rect {
        let top = if self.full.is_some() { 0.0 } else { HEAD };
        rect(0.0, top, self.size.0, (self.size.1 - top).max(1.0))
    }
    fn load_of(&self, id: u32, d: &Download) -> Load {
        let (got, all) = d.bytes();
        Load { id, path: d.path(), got, all, stage: d.stage() }
    }
    fn loads(&self) -> Vec<Load> {
        self.loads.iter().map(|(id, _, d)| self.load_of(*id, d)).collect()
    }
    fn going(&self, tab: u32) -> bool {
        self.loads.iter().any(|l| l.1 == tab && l.2.stage() == Stage::Going)
    }

    /// Put the page where it belongs, and hide the others.
    fn place(&mut self) -> Result<()> {
        let (k, (w, h), full) = (self.k, self.size, self.full.is_some());
        if self.placed != (w, h, k, full) {
            self.placed = (w, h, k, full);
            self.dirty = true;
            for g in [&self.glass, &self.pop.0] {
                g.resize_overlay(w * k, h * k)?;
            }
            self.glass.move_to(Shape { rect: rect(0.0, 0.0, w * k, h * k), radius: 0.0 }, None)?;
        }
        let r = self.ground().scale(k);
        let at = RECT { left: 0, top: r.y.round() as i32, right: (w * k).round() as i32, bottom: (h * k).round() as i32 };
        for (i, t) in self.tabs.iter().enumerate() {
            let on = i == self.on && !t.dead && t.page.is_some();
            t.visual.SetIsVisible(on)?;
            if on {
                t.visual.SetOffset(Vector3 { X: 0.0, Y: at.top as f32, Z: 0.0 })?;
                t.visual.SetSize(Vector2 { X: at.right as f32, Y: (at.bottom - at.top) as f32 })?;
                t.page.as_ref().unwrap().place(at, k)?;
            }
        }
        Ok(())
    }
    /// How much of the row says that the window is private.
    fn label(&self) -> f32 {
        if self.private {
            self.gfx.shared.measure(tr("Private"), 12.0, 600, None).0 + 44.0
        } else {
            0.0
        }
    }
    /// Share out the row at the top.
    fn lay(&mut self) {
        let (mut start, mut end) = (8.0, self.size.0 - SIGNS);
        let label = self.label();
        if let Some((a, b)) = self.gap {
            // In a window on one half of the screen the notch lies over an end of the row.
            if b > end && a - SIGNS > start + 200.0 {
                end = a - SIGNS;
            }
            if a < start + label + 60.0 && b + label + 200.0 < end {
                start = b;
            }
        }
        let (w, xs) = slots(self.tabs.len(), (start + label, end), self.gap.filter(|g| g.1 + 90.0 < end));
        self.lane = Lane { start, end, w, xs };
    }
    /// Where a tab goes that is held here.
    fn slot_at(&self, x: f32) -> usize {
        let n = self.tabs.len();
        self.lane.xs.iter().take(n).filter(|s| **s + self.lane.w / 2.0 < x).count()
    }
    fn paint(&mut self) -> Result<()> {
        self.place()?;
        if !std::mem::take(&mut self.dirty) {
            return Ok(());
        }
        let (k, w) = (self.k, self.size.0);
        self.lay();
        let mut spots = std::mem::take(&mut self.spots);
        spots.clear();
        let chrome = self.full.is_none();
        self.chrome.visual.SetIsVisible(chrome)?;
        // What lies on the page comes first: it is found first.
        let list = self.list.as_ref().map(|p| self.list_place(p));
        if let Some(r) = list {
            let (glass, ink) = &self.pop;
            ink.paint(r.w, r.h, k, |p| self.draw_list(p, r, &mut spots))?;
            ink.visual.SetOffset(Vector3 { X: (r.x * k).round(), Y: (r.y * k).round(), Z: 0.0 })?;
            glass.move_to(Shape { rect: rect((r.x * k).round(), (r.y * k).round(), (r.w * k).ceil(), (r.h * k).ceil()), radius: 16.0 * k }, None)?;
            glass.show()?;
            if let (Some(c), Some(r)) = (&self.card, self.card_place()) {
                let r = r.scale(k);
                let at = RECT { left: r.x.round() as i32, top: r.y.round() as i32, right: r.right().round() as i32, bottom: r.bottom().round() as i32 };
                c.visual.SetOffset(Vector3 { X: at.left as f32, Y: at.top as f32, Z: 0.0 })?;
                c.visual.SetSize(Vector2 { X: (at.right - at.left) as f32, Y: (at.bottom - at.top) as f32 })?;
                let (w, h, round) = ((at.right - at.left) as f32, (at.bottom - at.top) as f32, Vector2 { X: 9.0 * k, Y: 9.0 * k });
                c.visual.SetClip(&self.gfx.compositor.CreateRectangleClipWithSidesAndRadius(0.0, 0.0, w, h, round, round, round, round)?)?;
                if let Some(p) = &c.page {
                    p.place(at, k)?;
                }
            }
        } else {
            self.pop.0.hide()?;
        }
        if chrome {
            self.chrome.paint(w, HEAD, k, |p| self.draw_chrome(p, &mut spots))?;
        }
        let empty = self.page().is_none();
        self.still.visual.SetIsVisible(empty)?;
        if empty {
            let r = self.ground();
            self.still.paint(r.w, r.h, k, |p| self.draw_still(p, r, &mut spots))?;
            self.still.visual.SetOffset(Vector3 { X: 0.0, Y: (r.y * k).round(), Z: 0.0 })?;
        } else {
            self.still.paint(1.0, 1.0, 1.0, |_| {})?;
        }
        if let Some(s) = spots.iter().find(|s| s.act == Do::Address && s.r.y < HEAD) {
            self.field = s.r;
        }
        self.spots = spots;
        self.ring = self.ring.filter(|i| *i < self.spots.len());
        self.hot = self.find(self.over.0, self.over.1);
        Ok(())
    }
    fn find(&self, x: f32, y: f32) -> Option<usize> {
        let under = self.list.as_ref().is_some_and(|p| self.list_place(p).contains(x, y));
        let many = if under { self.spots.iter().position(|s| matches!(s.act, Do::Tab(_))).unwrap_or(self.spots.len()) } else { self.spots.len() };
        // The last that was drawn lies on top, such as the cross on a tab.
        self.spots[..many].iter().rposition(|s| s.r.contains(x, y)).filter(|i| !under || *i < many)
    }
    /// A place that can be clicked. Says whether the pointer is on it, and shows where the keyboard is.
    fn spot(&self, p: &Painter, spots: &mut Vec<Spot>, r: Rect, from: (f32, f32), act: Do, name: &str) -> bool {
        if self.ring == Some(spots.len()) {
            p.stroke(r.inset(1.0, 1.0), 9.0, 2.0, self.pal.accent);
        }
        let there = r.offset(from.0, from.1);
        spots.push(Spot { r: there, act, name: name.into() });
        there.contains(self.over.0, self.over.1)
    }
    #[allow(clippy::too_many_arguments)]
    fn button(&self, p: &Painter, spots: &mut Vec<Spot>, r: Rect, glyph: char, act: Do, name: &str, can: bool) {
        let c = &self.pal;
        if can && self.spot(p, spots, r, (0.0, 0.0), act, name) {
            p.fill(r, 9.0, c.track);
        }
        p.icon(glyph, r, 14.0, if can { c.text } else { c.faint.alpha(c.faint.a * 0.6) });
    }
    fn draw_chrome(&self, p: &Painter, spots: &mut Vec<Spot>) {
        let c = &self.pal;
        let none = (0.0, 0.0);
        let lane = &self.lane;
        // First the tabs, as `find` takes them for the end of the list.
        let mut signs = rect(lane.end, 0.0, SIGNS, TABS);
        if self.private {
            let name = tr("Private");
            let r = rect(lane.start, 0.0, self.label(), TABS).center_y(26.0).inset(3.0, 0.0);
            p.fill(r, 13.0, c.accent);
            p.icon(g::HIDE, rect(r.x + 6.0, r.y, 22.0, r.h), 12.0, c.on_accent);
            p.text(name, rect(r.x + 28.0, r.y, r.w - 32.0, r.h), words(12.0, 600, Align::Left, c.on_accent));
        }
        let w = lane.w;
        let held = match self.press {
            Press::Drag(id, grab) => self.tabs.iter().position(|t| t.id == id).map(|i| (i, grab.0)),
            _ => None,
        };
        // The one that is moved lies on the others.
        let order = (0..self.tabs.len()).filter(|i| held.is_none_or(|h| h.0 != *i)).chain(held.map(|h| h.0));
        for i in order {
            let tab = &self.tabs[i];
            let x = match held {
                Some((h, grab)) if h == i => (self.over.0 - grab - 2.0).clamp(0.0, (lane.end - w).max(0.0)),
                _ => lane.xs[i],
            };
            let r = rect(x, 0.0, w, TABS).center(w - 4.0, 32.0);
            let on = i == self.on;
            if held.is_some_and(|h| h.0 == i) {
                p.fill(r, 10.0, c.solid.alpha(1.0));
            }
            let over = self.spot(p, spots, r, none, Do::Tab(i), tab.name());
            if on || over {
                p.fill(r, 10.0, if on { c.raised } else { c.glow });
            }
            let mut q = r.inset(9.0, 0.0);
            let icon = q.cut_left(16.0).center(16.0, 16.0);
            match &tab.icon {
                _ if tab.loading => p.arc(icon.cx(), icon.cy(), 6.0, 2.0, 0.0, 0.7, c.accent),
                Some(b) => p.image(b, icon, 3.0, 1.0),
                None => p.icon(if tab.dead { s::WARN } else { g::GLOBE }, icon, 13.0, c.dim),
            }
            q.cut_left(7.0);
            if (on && w > 60.0) || w > 110.0 {
                let x = q.cut_right(20.0).offset(5.0, 0.0).center(22.0, 22.0);
                if self.spot(p, spots, x, none, Do::CloseTab(i), tr("Close tab")) {
                    p.fill(x, 7.0, c.track);
                }
                p.icon(g::CLOSE, x, 8.5, c.dim);
            }
            let muted = tab.page.as_ref().is_some_and(|p| p.muted());
            if (tab.sound || muted) && w > 90.0 {
                let x = q.cut_right(22.0).center(22.0, 22.0);
                if self.spot(p, spots, x, none, Do::Silence(i), if muted { tr("Unmute") } else { tr("Mute") }) {
                    p.fill(x, 7.0, c.track);
                }
                p.icon(if muted { g::MUTE } else { g::VOLUME[2] }, x, 12.0, c.dim);
            }
            p.text(tab.name(), q, words(12.5, if on { 600 } else { 400 }, Align::Left, if on { c.text } else { c.dim }));
        }
        if let Some(x) = self.mark.and_then(|i| lane.xs.get(i)) {
            p.fill(rect(x - 1.5, 6.0, 3.0, TABS - 12.0), 1.5, c.accent);
        }
        self.button(p, spots, rect(lane.xs[self.tabs.len()], 0.0, 38.0, TABS).center(30.0, 30.0), g::ADD, Do::NewTab, tr("New tab"), true);
        for (glyph, act, name) in [(g::CLOSE, Do::Close, tr("Close")), (if self.maximized { s::RESTORE } else { s::MAX }, Do::Maximize, tr("Maximize")), (g::MINIMIZE, Do::Minimize, tr("Minimize"))] {
            let r = signs.cut_right(44.0).center(38.0, 30.0);
            if self.spot(p, spots, r, none, act.clone(), name) {
                p.fill(r, 9.0, if act == Do::Close { c.bad.alpha(0.8) } else { c.track });
            }
            p.icon(glyph, r, 11.0, c.text);
        }

        let mut n = rect(8.0, TABS, self.size.0 - 16.0, HEAD - TABS - 2.0);
        let (way, loading, url) = self.tab().map_or(Default::default(), |t| (t.way, t.loading, t.url.as_str()));
        let mut left = |glyph, act, name: &str, can| self.button(p, spots, n.cut_left(38.0).center(34.0, 34.0), glyph, act, name, can);
        left(g::BACK, Do::Back, tr("Back"), way.0);
        left(s::FORWARD, Do::Forward, tr("Forward"), way.1);
        left(if loading { g::CLOSE } else { g::REFRESH }, Do::Reload, if loading { tr("Stop") } else { tr("Refresh") }, !url.is_empty());
        let more = n.cut_right(38.0).center(34.0, 34.0);
        self.button(p, spots, more, g::MORE, Do::Menu(Kind::Menu), tr("More"), true);
        if !self.loads.is_empty() {
            let r = n.cut_right(38.0).center(34.0, 34.0);
            self.button(p, spots, r, g::DOWNLOAD, Do::Menu(Kind::Loads), tr("Downloads"), true);
            if let Some((_, part)) = web::progress(self.loads().iter()) {
                p.ring(r.cx(), r.cy(), 15.0, 2.0, part, c.accent, c.track);
            }
        }
        if !self.private && !self.extras.borrow().list.is_empty() {
            let r = n.cut_right(38.0).center(34.0, 34.0);
            self.button(p, spots, r, s::PUZZLE, Do::Menu(Kind::Extras), tr("Extensions"), true);
            let (all, book) = (self.extras.borrow(), self.book.borrow());
            // The address keeps its room, whatever is pinned.
            let room = ((n.w - 300.0) / 38.0).max(0.0) as usize;
            let pins: Vec<&Extra> = book.pins.iter().filter_map(|id| all.get(id)).filter(|e| e.act() != Do::Nothing).take(room).collect();
            for e in pins.into_iter().rev() {
                let r = n.cut_right(38.0).center(34.0, 34.0);
                if self.showing(&e.found.id) {
                    p.fill(r, 9.0, c.track);
                }
                let sign = if e.icon.is_some() { ' ' } else { s::PUZZLE };
                self.button(p, spots, r, sign, e.act(), &e.found.m.name, true);
                if let Some(b) = &e.icon {
                    p.image(b, r.center(18.0, 18.0), 3.0, 1.0);
                }
            }
        }
        n.cut_left(6.0);
        n.cut_right(6.0);
        let q = n.center_y(34.0);
        p.fill(q, 17.0, c.well);
        if self.spot(p, spots, q, none, Do::Address, tr("Address or search")) {
            p.fill(q, 17.0, c.glow);
        }
        let mut r = q.inset(6.0, 0.0);
        if url.is_empty() {
            p.icon(g::SEARCH, r.cut_left(28.0), 13.0, c.dim);
            p.text(tr("Address or search"), r, words(13.5, 400, Align::Left, c.faint));
            return;
        }
        let wanted = ext::store_id(url).filter(|id| !self.private && self.extras.borrow().get(id).is_none());
        if let Some(id) = wanted {
            let label = tr("Add to Lasur");
            let b = r.cut_right(p.measure(label, 12.5, 600) + 28.0).center_y(26.0);
            p.fill(b, 13.0, c.accent);
            if self.spot(p, spots, b, none, Do::Fetch(id.into()), label) {
                p.fill(b, 13.0, c.glow);
            }
            p.text(label, b, words(12.5, 600, Align::Center, c.on_accent));
            r.cut_right(4.0);
        }
        let star = r.cut_right(30.0).center(28.0, 28.0);
        let marked = self.book.borrow().marked(url);
        if self.spot(p, spots, star, none, Do::Star, if marked { tr("Remove bookmark") } else { tr("Add bookmark") }) {
            p.fill(star, 8.0, c.track);
        }
        p.icon(if marked { s::STARRED } else { s::STAR }, star, 13.0, if marked { c.accent } else { c.dim });
        let (guard, out) = (self.book.borrow().blocks_on(url), self.tab().and_then(|t| t.page.as_ref()).map_or(0, |p| p.blocked()));
        let count = if guard && out > 0 { out.to_string() } else { String::new() };
        let wide = if count.is_empty() { 30.0 } else { 36.0 + p.measure(&count, 11.5, 600) };
        let mut shield = r.cut_right(wide).center_y(28.0);
        let name = if guard { tr("Advertising is blocked here") } else { tr("Advertising is allowed here") };
        if self.spot(p, spots, shield, none, Do::Guard, name) {
            p.fill(shield, 8.0, c.track);
        }
        p.icon(g::SHIELD, shield.cut_left(28.0), 13.0, if guard { c.accent } else { c.faint });
        p.text(&count, shield, words(11.5, 600, Align::Left, c.dim));
        // Who the page is from stands out; the rest matters less.
        let safe = url.starts_with("https://") || url.starts_with("chrome-extension://");
        p.icon(if safe { g::LOCK } else { s::WARN }, r.cut_left(28.0), 12.0, if safe { c.dim } else { c.warn });
        let rest = url.split_once("://").map_or(url, |u| u.1);
        let rest = rest.strip_prefix("www.").unwrap_or(rest).trim_end_matches('/');
        let host = web::host(url);
        let wide = p.measure(host, 13.5, 500).min(r.w);
        p.text(host, r.cut_left(wide.ceil() + 1.0), words(13.5, 500, Align::Left, c.text));
        p.text(rest.strip_prefix(host).unwrap_or(""), r, words(13.5, 400, Align::Left, c.faint));
    }
    /// A tab without a page: where to go, or what went wrong.
    fn draw_still(&self, p: &Painter, all: Rect, spots: &mut Vec<Spot>) {
        let c = &self.pal;
        let from = (all.x, all.y);
        let free = rect(0.0, 0.0, all.w, all.h);
        let dead = self.tab().is_some_and(|t| t.dead);
        if let Some(text) = self.oops.as_deref().or(dead.then(|| tr("This page has stopped working"))) {
            let w = (free.w - 48.0).clamp(80.0, 420.0);
            let h = p.height(text, 14.0, 500, w);
            let at = free.center(w, h + 56.0);
            p.text(text, Rect { h, ..at }, TextStyle { wrap: true, ..words(14.0, 500, Align::Center, c.text) });
            if dead {
                let label = tr("Load it again");
                let b = rect(at.x, at.bottom() - 36.0, at.w, 36.0).center(p.measure(label, 13.0, 600) + 36.0, 36.0);
                p.fill(b, 18.0, c.accent);
                p.text(label, b, words(13.0, 600, Align::Center, c.on_accent));
                self.spot(p, spots, b, from, Do::Reload, label);
            }
            return;
        }
        if self.tab().is_none_or(|t| !t.url.is_empty()) {
            return;
        }
        // The bookmarks, and then where somebody goes most.
        let book = self.book.borrow();
        let mut often: Vec<&Site> = book.visits.iter().filter(|v| !self.private && !book.marked(&v.url) && !v.title.is_empty()).collect();
        often.sort_by_key(|v| std::cmp::Reverse((v.times, v.at)));
        let sites: Vec<&Site> = book.marks.iter().chain(often.into_iter().take(10)).collect();
        let w = (free.w - 60.0).min(740.0);
        let across = ((w / 124.0) as usize).max(1);
        let down = (((free.h - 150.0) / 104.0).max(0.0) as usize).min(3);
        let n = sites.len().min(across * down);
        let lines = n.div_ceil(across);
        let mut a = free.center(w, 92.0 + lines as f32 * 104.0);
        a.y = (a.y * 0.8).max(10.0);
        let title = if self.private { tr("Nothing of this window is kept") } else { tr("Where to?") };
        p.text(title, a.cut_top(34.0), words(22.0, 650, Align::Center, c.text));
        a.cut_top(10.0);
        let q = a.cut_top(44.0).center(w.min(520.0), 44.0);
        p.fill(q, 22.0, c.well);
        if self.spot(p, spots, q, from, Do::Address, tr("Address or search")) {
            p.fill(q, 22.0, c.glow);
        }
        p.icon(g::SEARCH, rect(q.x + 8.0, q.y, 34.0, q.h), 15.0, c.dim);
        p.text(tr("Address or search"), rect(q.x + 46.0, q.y, q.w - 60.0, q.h), words(14.5, 400, Align::Left, c.faint));
        a.cut_top(4.0);
        for line in sites[..n].chunks(across) {
            let r = a.cut_top(104.0);
            for (i, site) in line.iter().enumerate() {
                let t = rect(r.cx() - line.len() as f32 * 62.0 + i as f32 * 124.0, r.y, 124.0, r.h).inset(5.0, 5.0);
                let host = web::host(&site.url);
                let name = if site.title.is_empty() { host } else { &site.title };
                if self.spot(p, spots, t, from, Do::Visit(site.url.clone()), name) {
                    p.fill(t, 14.0, c.glow);
                }
                let b = rect(t.cx() - 23.0, t.y + 9.0, 46.0, 46.0);
                p.fill(b, 14.0, c.card);
                p.text(&host.chars().next().unwrap_or('?').to_uppercase().to_string(), b, words(20.0, 650, Align::Center, c.accent));
                p.text(name, rect(t.x + 6.0, b.bottom() + 6.0, t.w - 12.0, 20.0), words(12.0, 500, Align::Center, c.text));
            }
        }
    }
    fn list_height(&self, l: &Pop) -> f32 {
        let head = if l.head.is_empty() { 0.0 } else { 40.0 };
        if let Some(c) = self.card.as_ref().filter(|_| l.kind == Kind::Card) {
            return head + c.size.1 + 6.0;
        }
        let rows = if l.kind == Kind::Ask { 44.0 } else { l.rows.len() as f32 * ROW };
        head + rows + 12.0
    }
    fn list_place(&self, l: &Pop) -> Rect {
        let (w, h) = self.size;
        let most = (h - HEAD - 20.0).max(60.0);
        let high = self.list_height(l).min(most);
        match l.kind {
            Kind::Guess => rect(self.field.x, HEAD - 2.0, self.field.w, high),
            Kind::Ask | Kind::Note => {
                let wide = (w - 24.0).min(430.0);
                rect((w - wide) / 2.0, HEAD + 10.0, wide, high)
            }
            k => {
                let wide = (w - 16.0).min(match k {
                    Kind::Menu => 300.0,
                    Kind::Card => self.card.as_ref().map_or(0.0, |c| c.size.0).max(160.0) + 12.0,
                    _ => 400.0,
                });
                rect(w - wide - 8.0, HEAD + 2.0, wide, high)
            }
        }
    }
    fn draw_list(&self, p: &mut Painter, place: Rect, spots: &mut Vec<Spot>) {
        let Some(l) = &self.list else { return };
        let (c, from) = (self.pal, (place.x, place.y));
        let mut a = rect(0.0, 0.0, place.w, place.h).inset(6.0, 6.0);
        if !l.head.is_empty() {
            let r = a.cut_top(40.0).inset(12.0, 0.0);
            let middle = matches!(l.kind, Kind::Ask | Kind::Note);
            p.text(&l.head, r, words(if middle { 13.5 } else { 14.5 }, 650, if middle { Align::Center } else { Align::Left }, c.text));
        }
        if l.kind == Kind::Ask {
            for (r, row) in a.columns(l.rows.len().max(1), 8.0).into_iter().zip(&l.rows) {
                let (r, yes) = (r.inset(6.0, 4.0), matches!(row.act, Do::Answer(_, true)));
                p.fill(r, r.h / 2.0, if yes { c.accent } else { c.track });
                if self.spot(p, spots, r, from, row.act.clone(), &row.text) {
                    p.fill(r, r.h / 2.0, c.glow);
                }
                p.text(&row.text, r, words(13.0, 600, Align::Center, if yes { c.on_accent } else { c.text }));
            }
            return;
        }
        p.clip(a);
        for (i, row) in l.rows.iter().enumerate() {
            let r = rect(a.x, a.y + i as f32 * ROW - l.top, a.w, ROW);
            if r.bottom() < a.y + 1.0 || r.y > a.bottom() - 1.0 {
                continue;
            }
            // What is half hidden can only be clicked where it is seen.
            let seen = Rect { y: r.y.max(a.y), h: r.bottom().min(a.bottom()) - r.y.max(a.y), ..r };
            let over = self.spot(p, spots, seen, from, row.act.clone(), &row.text);
            if over || l.on == Some(i) {
                p.fill(r.inset(0.0, 1.0), 10.0, if over { c.glow } else { c.raised });
            }
            let mut q = r.inset(10.0, 0.0);
            let sign = q.cut_left(20.0);
            match &row.icon {
                Some(b) => p.image(b, sign.center(18.0, 18.0), 3.0, 1.0),
                None => p.icon(row.glyph, sign, 14.0, c.dim),
            }
            q.cut_left(10.0);
            for (glyph, act, name) in &row.more {
                let x = q.cut_right(28.0).center(28.0, 28.0);
                if x.y >= a.y && x.bottom() <= a.bottom() {
                    if self.spot(p, spots, x, from, act.clone(), name) {
                        p.fill(x, 8.0, c.track);
                    }
                    p.icon(*glyph, x, 11.0, c.dim);
                }
            }
            if l.kind == Kind::Menu {
                let keys = q.cut_right(p.measure(&row.sub, 11.5, 400) + 2.0);
                p.text(&row.sub, keys, words(11.5, 400, Align::Right, c.dim));
            }
            if row.sub.is_empty() || l.kind == Kind::Menu {
                p.text(&row.text, q, words(13.0, 500, Align::Left, c.text));
            } else {
                let up = q.cut_top(ROW * 0.56);
                p.text(&row.text, rect(up.x, up.y + 3.0, up.w, up.h - 3.0), words(13.0, 500, Align::Left, c.text));
                p.text(&row.sub, rect(q.x, q.y - 2.0, q.w, q.h - 2.0), words(11.5, 400, Align::Left, c.dim));
            }
            if let Some(v) = row.part {
                let bar = rect(r.x + 40.0, r.bottom() - 4.0, r.w - 80.0, 2.0);
                p.fill(bar, 1.0, c.track);
                p.fill(Rect { w: bar.w * v, ..bar }, 1.0, c.accent);
            }
        }
        p.unclip();
    }

    fn list_of(&self, kind: Kind) -> Pop {
        let url = self.tab().map_or("", |t| t.url.as_str());
        let mut head = String::new();
        let rows: Vec<Row> = match kind {
            Kind::Menu => {
                let mut all = vec![
                    Row { sub: "Ctrl+T".into(), ..Row::new(g::ADD, tr("New tab"), Do::NewTab) },
                    Row { sub: "Ctrl+N".into(), ..Row::new(s::WINDOW, tr("New window"), Do::Window) },
                    Row { sub: "Ctrl+Shift+N".into(), ..Row::new(g::HIDE, tr("New private window"), Do::Private) },
                    Row { sub: "Ctrl+Shift+O".into(), ..Row::new(s::STAR, tr("Bookmarks"), Do::Menu(Kind::Marks)) },
                    Row { sub: "Ctrl+H".into(), ..Row::new(g::CLOCK, tr("History"), Do::Menu(Kind::Visits)) },
                    Row { sub: "Ctrl+J".into(), ..Row::new(g::DOWNLOAD, tr("Downloads"), Do::Menu(Kind::Loads)) },
                ];
                if self.page().is_some() && !url.is_empty() {
                    all.push(Row::new(s::SMALL, tr("Video in a small window"), Do::Small));
                    all.push(Row { sub: "Ctrl+P".into(), ..Row::new(s::PRINT, tr("Print"), Do::Print) });
                }
                if !self.private {
                    all.insert(6, Row::new(s::PUZZLE, tr("Extensions"), Do::Menu(Kind::Extras)));
                    all.push(Row::new(g::DELETE, tr("Clear browsing data"), Do::Clear));
                }
                all
            }
            Kind::Marks => {
                head = tr("Bookmarks").into();
                self.book.borrow().marks.iter().map(|m| Row { more: vec![(g::CLOSE, Do::Unmark(m.url.clone()), tr("Remove bookmark"))], ..Row::site(m, s::STARRED) }).collect()
            }
            Kind::Visits => {
                head = tr("History").into();
                self.book.borrow().visits.iter().rev().take(300).map(|v| Row { more: vec![(g::CLOSE, Do::Forget(v.url.clone()), tr("Remove"))], ..Row::site(v, g::CLOCK) }).collect()
            }
            Kind::Loads => {
                head = tr("Downloads").into();
                let row = |l: &Load| Row {
                    sub: progress(l),
                    more: vec![if l.stage == Stage::Going { (g::CLOSE, Do::Cancel(l.id), tr("Cancel")) } else { (g::FOLDER, Do::Reveal(l.id), tr("Show in folder")) }],
                    part: (l.stage == Stage::Going).then(|| l.part()),
                    ..Row::new(g::FILE, l.name(), Do::Open(l.id))
                };
                self.loads().iter().rev().map(row).collect()
            }
            Kind::Extras => {
                head = tr("Extensions").into();
                let (all, pins) = (self.extras.borrow(), &self.book.borrow().pins);
                let row = |e: &Extra| {
                    let (id, m) = (e.found.id.clone(), &e.found.m);
                    let mut more = vec![];
                    if e.it.is_some() {
                        more.push((g::DELETE, Do::Drop(id.clone()), tr("Remove")));
                        more.push((g::POWER, Do::Switch(id.clone(), !e.on()), if e.on() { tr("Turn off") } else { tr("Turn on") }));
                    }
                    if e.on() && m.options.is_some() {
                        more.push((g::SETTINGS, Do::Options(id.clone()), tr("Settings")));
                    }
                    let newer = all.waiting.iter().any(|w| w.id == id);
                    if e.act() != Do::Nothing {
                        let on = pins.contains(&id);
                        let (glyph, name) = if on { (g::UNPIN, tr("Unpin")) } else { (g::PIN, tr("Pin beside the address")) };
                        more.push((glyph, Do::Pin(id.clone(), !on), name));
                    }
                    let (sub, act) = match () {
                        _ if newer => (tr("An update wants to be allowed more").into(), Do::Renew(id)),
                        _ if !e.on() => (tr("Off").into(), Do::Nothing),
                        _ => (m.version.clone(), e.act()),
                    };
                    Row { icon: e.icon.clone(), sub, more, ..Row::new(s::PUZZLE, &m.name, act) }
                };
                let mut rows: Vec<Row> = all.list.iter().map(row).collect();
                rows.push(Row::new(g::ADD, tr("More from the Chrome Web Store"), Do::Visit(ext::STORE.into())));
                rows
            }
            _ => vec![],
        };
        if rows.is_empty() {
            head = format!("{head}: {}", tr("Nothing here yet"));
        }
        Pop { kind, head, rows, on: None, top: 0.0 }
    }
    fn note(&mut self, text: &str) {
        self.list = Some(Pop { kind: Kind::Note, head: text.into(), rows: vec![], on: None, top: 0.0 });
        self.dirty = true;
        unsafe { SetTimer(Some(self.h), NOTE, 3000, None) };
    }
    /// Ask whether an extension may come or go, and say what it may do then.
    fn sure(&mut self, what: Sure) {
        let (head, mut rows, yes) = match &what {
            Sure::Add(f) => {
                let mut rows: Vec<Row> = f.m.rights.iter().map(right).collect();
                if rows.is_empty() {
                    rows.push(Row::new(g::CHECK, tr("Needs no special rights"), Do::Nothing));
                }
                (tr("Add {}?").replace("{}", &f.m.name), rows, Row::new(g::ADD, tr("Add to Lasur"), Do::Sure(true)))
            }
            Sure::Drop(id) => {
                let name = self.extras.borrow().get(id).map_or(String::new(), |e| e.found.m.name.clone());
                (tr("Remove {}?").replace("{}", &name), vec![], Row::new(g::DELETE, tr("Remove"), Do::Sure(true)))
            }
        };
        rows.push(yes);
        rows.push(Row::new(g::CLOSE, tr("Cancel"), Do::Sure(false)));
        self.list = Some(Pop { kind: Kind::Sure, head, rows, on: None, top: 0.0 });
        (self.sure, self.dirty) = (Some(what), true);
    }
    /// The first question nobody has answered, unless the notch asks it.
    fn ask(&mut self) {
        let here = self.list.as_ref().is_some_and(|l| l.kind == Kind::Ask);
        match self.asks.first() {
            Some((id, _, a)) if !self.notch => {
                let q = Question { id: *id, host: web::host(&a.url).into(), want: a.want };
                let rows = vec![Row::new(g::CLOSE, tr("Block"), Do::Answer(*id, false)), Row::new(g::CHECK, tr("Allow"), Do::Answer(*id, true))];
                self.list = Some(Pop { kind: Kind::Ask, head: question(&q), rows, on: None, top: 0.0 });
                self.dirty = true;
            }
            _ if here => {
                self.list = None;
                self.dirty = true;
            }
            _ => {}
        }
    }
    fn report(&self) -> Report {
        // The number of the window keeps apart what two of them say.
        Report {
            window: util::id(self.h),
            sound: self.sounded.and_then(|id| self.tabs.iter().find(|t| t.id == id)).map(|t| t.name().into()),
            loads: self.loads(),
            ask: self.asks.first().map(|(id, _, a)| Question { id: *id, host: web::host(&a.url).into(), want: a.want }),
        }
    }
    fn publish(&self) {
        let role = |d: &Do| match d {
            Do::Tab(i) => Role::Radio(*i == self.on),
            Do::Address => Role::Field,
            Do::Star => Role::Toggle(self.tab().is_some_and(|t| self.book.borrow().marked(&t.url))),
            Do::Guard => Role::Toggle(self.tab().is_some_and(|t| self.book.borrow().blocks_on(&t.url))),
            _ => Role::Button,
        };
        let things = self.spots.iter().enumerate().map(|(i, s)| Thing { id: uia::number(1, i), name: s.name.clone(), role: role(&s.act), r: s.r.scale(self.k) }).collect();
        let mut o = POINT::default();
        let _ = unsafe { ClientToScreen(self.h, &mut o) };
        let name = self.list.as_ref().filter(|l| !l.head.is_empty()).map_or(self.tab().map_or("", |t| t.name()), |l| &l.head).to_string();
        uia::show(util::id(self.h), (o.x, o.y), vec![(1, name, rect(0.0, 0.0, self.size.0, self.size.1).scale(self.k), things)], self.ring.map(|i| uia::number(1, i)));
    }

    /// A new tab after `at`. Its page is made once it is in front, or at once for one that was opened by another.
    fn add(&mut self, at: usize, url: &str, title: &str, from: Option<Popup>) -> Result<()> {
        let visual = self.gfx.compositor.CreateContainerVisual()?;
        visual.SetIsVisible(false)?;
        self.stage.Children()?.InsertAtTop(&visual)?;
        let at = at.min(self.tabs.len());
        let t = Tab {
            id: number(),
            home: Rc::new(Cell::new(util::id(self.h))),
            page: None,
            visual,
            made: false,
            from,
            by: 0,
            url: url.into(),
            title: title.into(),
            icon: None,
            loading: false,
            way: (false, false),
            sound: false,
            dead: false,
        };
        self.tabs.insert(at, t);
        if at <= self.on && self.tabs.len() > 1 {
            self.on += 1;
        }
        self.dirty = true;
        Ok(())
    }
    /// Move a tab within the row.
    fn shift(&mut self, from: usize, to: usize) {
        let front = self.tab().map(|t| t.id);
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
        self.on = self.tabs.iter().position(|t| Some(t.id) == front).unwrap_or(0);
        self.dirty = true;
        self.keep_soon();
    }
    /// The mouse was moved while a tab is pressed.
    fn pull(&mut self, x: f32, y: f32) -> Option<Pull> {
        match self.press {
            Press::Spot(Do::Tab(i)) if (x - self.down.0).abs().max((y - self.down.1).abs()) > 6.0 => {
                let (id, r) = (self.tabs.get(i)?.id, self.spots.iter().find(|s| s.act == Do::Tab(i))?.r);
                self.press = Press::Drag(id, (self.down.0 - r.x, self.down.1 - r.y));
                Some(if self.tabs.len() == 1 { Pull::Window } else { Pull::Begin(i) })
            }
            Press::Drag(id, grab) => {
                self.dirty = true;
                if !(-AWAY..TABS + AWAY).contains(&y) || !(-AWAY..self.size.0 + AWAY).contains(&x) {
                    return Some(Pull::Out(id, grab));
                }
                let (left, n) = (x - grab.0, self.tabs.len());
                let far = |i: &usize| ((self.lane.xs[*i] - left).abs() * 8.0) as i32;
                let (from, to) = (self.tabs.iter().position(|t| t.id == id)?, (0..n.min(self.lane.xs.len())).min_by_key(far)?);
                if from != to {
                    self.shift(from, to);
                }
                None
            }
            _ => None,
        }
    }
    /// Have a page made for a tab that needs one.
    fn make(&mut self, i: usize) {
        let (h, dark) = (self.h, self.pal.dark);
        let (Some(e), Some(t)) = (&self.engine, self.tabs.get_mut(i)) else { return };
        if t.made || t.page.is_some() || (t.url.is_empty() && t.from.is_none()) {
            return;
        }
        t.made = true;
        let (id, to, home) = (t.id, t.home.clone(), t.home.clone());
        let say: Say = Rc::new(move |s| news(to.get(), News::Said(id, s)));
        if let Err(e) = e.page(h, &t.visual, dark, mine, say, move |r| news(home.get(), News::Page(id, r))) {
            news(util::id(h), News::Page(id, Err(e)));
        }
    }
    fn keep_soon(&self) {
        if !self.private {
            unsafe { SetTimer(Some(self.h), KEEP, 2000, None) };
        }
    }
}

/// Everything that is left to do once a message is dealt with.
fn settle(h: HWND) {
    // What belongs to a list goes with it.
    let old = with(|w| {
        let kind = w.list.as_ref().map(|l| l.kind);
        let card = w.card.take_if(|_| kind != Some(Kind::Card));
        if let (Some(c), Ok(k)) = (&card, w.pop.0.content.Children()) {
            let _ = k.Remove(&c.visual);
        }
        (card, w.sure.take_if(|_| kind != Some(Kind::Sure)))
    });
    if let Some((card, sure)) = old {
        drop(card);
        refuse(sure);
    }
    let Some((title, dirty)) = with(|w| {
        w.make(w.on);
        for i in 0..w.tabs.len() {
            if w.tabs[i].from.is_some() {
                w.make(i);
            }
        }
        (w.tab().map_or(String::new(), |t| t.name().into()), w.dirty)
    }) else {
        return;
    };
    unsafe {
        let mut now = [0u16; 512];
        let n = GetWindowTextW(h, &mut now) as usize;
        if String::from_utf16_lossy(&now[..n]) != title {
            let _ = SetWindowTextW(h, &HSTRING::from(title));
        }
        if dirty {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
}
/// The keyboard goes to the page in front.
fn focus() {
    if let Some((p, _)) = with(|w| w.aimed().filter(|_| w.typing.is_none() && !w.closing)).flatten() {
        p.focus();
    }
}
/// Bring this tab to the front.
fn select(h: HWND, i: usize) {
    let pages = with(|w| {
        if i >= w.tabs.len() {
            return None;
        }
        let was = w.page();
        w.on = i;
        w.list = w.list.take().filter(|l| l.kind == Kind::Ask);
        w.ring = None;
        w.dirty = true;
        let _ = w.place();
        w.keep_soon();
        Some((was, w.page()))
    });
    if let Some((was, now)) = pages.flatten() {
        if let Some(p) = was.filter(|w| !now.as_ref().is_some_and(|n| Rc::ptr_eq(w, n))) {
            p.show(false);
        }
        match now {
            Some(p) => {
                p.show(true);
                // The mouse must not get lost on the way.
                if with(|w| matches!(w.press, Press::Drag(..))) != Some(true) {
                    p.focus();
                }
            }
            None => _ = unsafe { SetFocus(Some(h)) },
        }
    }
    settle(h);
}
fn open_tab(h: HWND, url: &str) {
    let at = with(|w| {
        let _ = w.add(w.tabs.len(), url, "", None);
        w.tabs.len() - 1
    });
    if let Some(i) = at {
        select(h, i);
    }
    if url.is_empty() {
        address(h);
    }
}
/// Take a page away. One that still downloads something stays until that is done.
fn part(t: Tab) -> Option<Rc<Page>> {
    // A page that it opened and that is not there yet goes its own way: nobody can answer a page that is closed.
    let waiting: Option<Vec<Popup>> = all(|w| w.iter_mut().flat_map(|w| &mut w.tabs).filter(|o| o.by == t.id).filter_map(|o| o.from.take()).collect());
    drop(waiting);
    let p = t.page?;
    let _ = with(|w| {
        // Questions of a page that is gone are answered with no.
        w.asks.retain(|a| a.1 != t.id);
        if w.going(t.id) {
            w.rest.push((t.id, p.clone()));
        } else {
            w.loads.iter_mut().filter(|l| l.1 == t.id).for_each(|l| l.1 = 0);
        }
    });
    p.show(false);
    p.mute(true);
    let _ = p.go("about:blank");
    Some(p)
}
fn close_tab(h: HWND, i: usize) {
    let Some((t, last)) = with(|w| {
        if i >= w.tabs.len() {
            return None;
        }
        let t = w.tabs.remove(i);
        if let Ok(k) = w.stage.Children() {
            let _ = k.Remove(&t.visual);
        }
        if !t.url.is_empty() {
            w.gone.borrow_mut().push(Site { url: t.url.clone(), title: t.title.clone(), ..Default::default() });
        }
        if w.on > i || w.on == w.tabs.len() {
            w.on = w.on.saturating_sub(1);
        }
        w.dirty = true;
        Some((t, w.tabs.is_empty()))
    })
    .flatten() else {
        return;
    };
    drop(part(t));
    if last {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        return;
    }
    select(h, with(|w| w.on).unwrap_or(0));
    tell(h);
}
/// Go there in the tab in front.
fn go(h: HWND, url: &str) {
    let p = with(|w| {
        w.list = None;
        w.dirty = true;
        let on = w.on;
        let blocks = w.book.borrow().blocks_on(url);
        let t = w.tabs.get_mut(on)?;
        t.url = url.into();
        t.dead = false;
        if let Some(p) = &t.page {
            p.block(blocks);
        }
        t.page.clone()
    });
    if let Some(p) = p.flatten() {
        if p.go(url).is_ok() {
            p.focus();
        }
    }
    settle(h);
}
/// Tell the notch what there is to tell, if anything changed.
fn tell(h: HWND) {
    let Some(r) = with(|w| {
        let r = w.report();
        (r != w.told).then(|| {
            w.told = r.clone();
            r
        })
    }) else {
        return;
    };
    if let Some(r) = r {
        let heard = crate::win::report(&r);
        with(|w| {
            w.notch = heard;
            w.ask();
            if let Some(l) = w.list.as_ref().filter(|l| l.kind == Kind::Loads) {
                let top = l.top;
                w.list = Some(Pop { top, ..w.list_of(Kind::Loads) });
            }
            w.dirty = true;
        });
    }
    let (going, done) = with(|w| {
        let old: Vec<u32> = w.rest.iter().map(|r| r.0).filter(|id| !w.going(*id)).collect();
        let (out, rest) = std::mem::take(&mut w.rest).into_iter().partition(|r| old.contains(&r.0));
        w.rest = rest;
        let out: Vec<(u32, Rc<Page>)> = out;
        (w.loads.iter().any(|l| l.2.stage() == Stage::Going), (out, w.closing && w.rest.is_empty()))
    })
    .unwrap_or((false, (vec![], false)));
    unsafe {
        if going {
            SetTimer(Some(h), TELL, 300, None);
        }
    }
    drop(done.0);
    if done.1 {
        close(h);
    }
    settle(h);
}

/// What the engine had to say. A tab may be in another window by now.
fn hear() {
    LATER.with_borrow_mut(|l| {
        l.retain(|(to, rx)| match rx.try_recv() {
            Ok(n) => {
                HEARD.with_borrow_mut(|q| q.push_back((*to, News::Got(n))));
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        })
    });
    while let Some((to, n)) = HEARD.with_borrow_mut(|q| q.pop_front()) {
        let id = match &n {
            News::Said(id, _) | News::Page(id, _) => *id,
            _ => 0,
        };
        let to = all(|w| w.iter().find(|w| w.tabs.iter().any(|t| t.id == id)).map(|w| w.h)).flatten().unwrap_or(hwnd(to));
        inside(to, || heard(to, n));
    }
}
fn heard(h: HWND, n: News) {
    match n {
        News::Engine(e) => {
            let missing = e.is_err().then(|| tr("The browser needs WebView2 from Microsoft, which is part of Windows 11. It is missing here or does not start").to_string());
            let e = e.ok();
            // It is the same for all windows.
            let all = all(|w| {
                for w in w.iter_mut() {
                    (w.engine, w.oops, w.dirty) = (e.clone(), missing.clone(), true);
                }
                w.iter().map(|w| w.h).collect::<Vec<_>>()
            });
            for h in all.unwrap_or_default() {
                inside(h, || settle(h));
            }
        }
        News::Page(id, Ok(p)) => arrived(h, id, Rc::new(p)),
        News::Page(id, Err(_)) => {
            with(|w| {
                if let Some(t) = w.of(id) {
                    (t.made, t.dead, t.from) = (false, true, None);
                }
                w.dirty = true;
            });
        }
        News::Small(true) => {}
        News::Small(false) => _ = with(|w| w.note(tr("There is no video here that can be shown small"))),
        News::Cleared(ok) => _ = with(|w| w.note(if ok { tr("Browsing data is cleared") } else { tr("That did not work") })),
        News::Extras(all) => {
            let first = with(|w| {
                let mut e = w.extras.borrow_mut();
                e.read(Some(&all));
                !std::mem::replace(&mut e.told, true)
            });
            changed();
            // The engine goes by the whole path, so after the folder has moved it knows none of them.
            if first == Some(true) {
                for f in extras::all().into_iter().filter(|f| !all.iter().any(|e| e.id == f.id)) {
                    take_in(h, f, true);
                }
            }
        }
        News::Got(Got::One(Some(f))) => _ = with(|w| w.sure(Sure::Add(f))),
        News::Got(Got::One(None)) => _ = with(|w| w.note(tr("This extension cannot be added. It may be too old or no longer offered"))),
        News::Added(f, ok, quiet) => {
            if ok {
                f.alone();
            } else {
                let _ = std::fs::remove_dir_all(&f.dir);
            }
            if !quiet {
                let text = if ok { tr("{} is added").replace("{}", &f.m.name) } else { tr("That did not work").into() };
                with(|w| w.note(&text));
            }
            count_extras();
        }
        News::Got(Got::Newer(all)) => {
            for f in all {
                // More rights than before need another yes.
                // One that is off stays as it is until it is on again.
                let fine = with(|w| w.extras.borrow().get(&f.id).filter(|e| e.on()).map(|e| f.m.rights.iter().all(|r| e.found.m.rights.contains(r)))).flatten();
                match fine {
                    Some(true) => take_in(h, f, true),
                    Some(false) => _ = with(|w| w.extras.borrow_mut().waiting.push(f)),
                    None => refuse(Some(Sure::Add(f))),
                }
            }
            changed();
        }
        News::Size(id, text) => {
            let more = with(|w| {
                let (most, c) = ((w.size.0 - 40.0, w.size.1 - HEAD - 80.0), w.card.as_mut().filter(|c| c.id == id)?);
                let (x, y) = text.trim_matches('"').split_once(' ')?;
                let size = (x.parse::<f32>().ok()?.clamp(160.0, 780.0).min(most.0), y.parse::<f32>().ok()?.clamp(40.0, 600.0).min(most.1.max(40.0)));
                w.dirty |= c.size != size;
                (c.size, c.asked) = (size, c.asked.saturating_add(1));
                Some(c.asked < 8)
            });
            // Much of it is only built by its scripts, and it may grow with every click.
            if let Some(new) = more.flatten() {
                unsafe { SetTimer(Some(h), MEASURE, if new { 200 } else { 500 }, None) };
            }
        }
        News::Said(id, s) => said(h, id, s),
    }
    settle(h);
}
/// The list of extensions is another one: every window shows it.
fn changed() {
    let all = all(|w| {
        for w in w.iter_mut() {
            w.dirty = true;
            refresh(w, Kind::Extras);
        }
        w.iter().map(|w| w.h).collect::<Vec<_>>()
    });
    for h in all.unwrap_or_default() {
        inside(h, || settle(h));
    }
}
/// Any page of any window that is not private: the engine only tells through one.
fn any_page() -> Option<Rc<Page>> {
    all(|w| w.iter().filter(|w| !w.private).flat_map(|w| &w.tabs).find_map(|t| t.page.clone())).flatten()
}
/// With the first page the engine can be asked what it has.
fn count_if_new() {
    if with(|w| !w.private && w.extras.borrow().list.iter().any(|e| e.it.is_none())) == Some(true) {
        count_extras();
        renew();
    }
}
fn count_extras() {
    let to = NOW.get();
    if let Some(p) = any_page() {
        let _ = p.extensions(move |l| news(to, News::Extras(l)));
    }
}
fn take_in(h: HWND, f: Found, quiet: bool) {
    let to = util::id(h);
    let added = match (any_page(), f.clone().settle()) {
        (Some(p), Ok(f)) => {
            let (dir, g) = (f.dir.clone(), f.clone());
            p.add(&dir, move |r| news(to, News::Added(g, r.is_ok(), quiet))).is_ok()
        }
        _ => false,
    };
    if !added {
        news(to, News::Added(f, false, quiet));
    }
}
/// Nobody said yes.
fn refuse(s: Option<Sure>) {
    if let Some(Sure::Add(f)) = s {
        let _ = std::fs::remove_dir_all(f.dir);
    }
}
/// Look for newer versions, once a day.
fn renew() {
    let due = with(|w| {
        let (now, mut b) = (util::now(), w.book.borrow_mut());
        let due = !w.private && !w.extras.borrow().list.is_empty() && (now - b.looked).abs() > 86400;
        if due {
            b.looked = now;
        }
        due
    });
    if due == Some(true) && !testing() {
        let to = NOW.get();
        later(to, || Got::Newer(extras::updates()));
    }
}
/// Something that takes a while. What comes of it is heard as news.
fn later(to: isize, f: impl FnOnce() -> Got + Send + 'static) {
    let (tx, rx) = std::sync::mpsc::channel();
    LATER.with_borrow_mut(|l| l.push((to, rx)));
    util::thread("extensions", move || {
        let _ = tx.send(f());
        let _ = unsafe { PostMessageW(Some(hwnd(to)), NEWS, WPARAM(0), LPARAM(0)) };
    });
}
/// Open the small page of an extension.
fn open_card(h: HWND, id: &str) {
    let made = with(|w| {
        let (url, name) = {
            let all = w.extras.borrow();
            let f = &all.get(id)?.found;
            (f.page(f.m.popup.as_ref()?), f.m.name.clone())
        };
        let (number, visual) = (number(), w.gfx.compositor.CreateContainerVisual().ok()?);
        w.pop.0.content.Children().ok()?.InsertAtTop(&visual).ok()?;
        w.card = Some(Card { id: number, url, visual: visual.clone(), page: None, size: (360.0, 200.0), asked: 0 });
        w.list = Some(Pop { kind: Kind::Card, head: name, rows: vec![], on: None, top: 0.0 });
        w.dirty = true;
        Some((w.engine.clone()?, visual, w.pal.dark, number))
    });
    let Some((e, visual, dark, id)) = made.flatten() else { return };
    let to = util::id(h);
    let say: Say = Rc::new(move |s| news(to, News::Said(id, s)));
    if e.page(h, &visual, dark, mine, say, move |r| news(to, News::Page(id, r))).is_err() {
        with(|w| w.list = None);
    }
}
/// What the small page has to say. False if it is not the one.
fn card_said(h: HWND, id: u32, s: &mut Option<Said>) -> bool {
    if with(|w| w.card.as_ref().is_some_and(|c| c.id == id)) != Some(true) {
        return false;
    }
    match s.take() {
        Some(Said::Loading(false)) => _ = unsafe { SetTimer(Some(h), MEASURE, 30, None) },
        Some(Said::Close | Said::Died(_)) => {
            with(|w| (w.list, w.dirty) = (None, true));
            focus();
        }
        Some(Said::Opened(p)) => {
            let at = with(|w| {
                let at = w.on + 1;
                let _ = w.add(at, &p.url, "", None);
                at
            });
            // The small page goes away now, so the tab cannot belong to it.
            drop(p);
            if let Some(i) = at {
                select(h, i);
            }
        }
        Some(Said::Cursor) => cursor(),
        // A download or a key is no different from elsewhere.
        other => {
            *s = other;
            return !matches!(s, Some(Said::Load(_) | Said::Key(_) | Said::Leave(_)));
        }
    }
    true
}
fn measure(h: HWND) {
    let to = util::id(h);
    if let Some((id, p)) = with(|w| w.card.as_ref().and_then(|c| Some((c.id, c.page.clone()?)))).flatten() {
        let _ = p.run(
            "(()=>{const d=document.documentElement,b=document.body;if(!b)return'0 0';const [w,h]=globalThis.lasurSize||[0,0];const was=d.style.cssText;d.style.cssText=was+';width:max-content!important;height:max-content!important;min-height:0!important';const r=d.getBoundingClientRect(),q=Math.ceil(Math.max(w,r.width,b.offsetWidth))+' '+Math.ceil(Math.max(h,r.height,b.offsetHeight));d.style.cssText=was;return q})()",
            move |t| news(to, News::Size(id, t)),
        );
    }
}
fn arrived(h: HWND, id: u32, p: Rc<Page>) {
    let card = with(|w| {
        let front = w.tab().map_or(String::new(), |t| t.url.clone());
        let c = w.card.as_mut().filter(|c| c.id == id)?;
        (c.page, w.dirty) = (Some(p.clone()), true);
        Some((front, c.url.clone()))
    });
    if let Some((front, url)) = card.flatten() {
        p.block(false);
        let q = p.clone();
        if p.before(&ext::bridge(&front), move || _ = q.go(&url)).is_ok() {
            p.show(true);
            p.focus();
        }
        return settle(h);
    }
    let front = with(|w| {
        let (on, block) = (w.on, w.tabs.iter().find(|t| t.id == id).map(|t| w.book.borrow().blocks_on(&t.url)));
        let i = w.tabs.iter().position(|t| t.id == id)?;
        p.block(block.unwrap_or(true));
        let t = &mut w.tabs[i];
        (t.page, t.made, t.dead) = (Some(p.clone()), false, false);
        let from = t.from.take();
        let url = t.url.clone();
        w.dirty = true;
        let _ = w.place();
        Some((i == on, from, url))
    });
    // The tab may have been closed meanwhile.
    let Some((front, from, url)) = front.flatten() else { return };
    // The tab may have been moved meanwhile too.
    p.adopt(h);
    let _ = match from {
        Some(f) => f.give(&p),
        None => p.go(&url),
    };
    p.show(front);
    if front {
        focus();
    }
    count_if_new();
    settle(h);
}
fn said(h: HWND, id: u32, s: Said) {
    let mut s = Some(s);
    if card_said(h, id, &mut s) {
        return;
    }
    let (Some(s), now) = (s, util::now()) else { return };
    match s {
        Said::Url(u) => {
            with(|w| {
                let (private, blocks) = (w.private, w.book.borrow().blocks_on(&u));
                let Some(t) = w.of(id) else { return };
                if u == "about:blank" && t.url.is_empty() {
                    return;
                }
                if web::host(&u) != web::host(&t.url) {
                    t.icon = None;
                }
                t.url = u.clone();
                if let Some(p) = &t.page {
                    p.block(blocks);
                }
                if !private {
                    w.book.borrow_mut().visit(&u, "", now);
                }
                w.dirty = true;
                w.keep_soon();
            });
        }
        Said::Title(name) => {
            with(|w| {
                let Some(t) = w.of(id) else { return };
                t.title = if name == "about:blank" { String::new() } else { name };
                let (url, title) = (t.url.clone(), t.title.clone());
                w.book.borrow_mut().named(&url, &title);
                w.dirty = true;
                w.keep_soon();
            });
        }
        Said::Icon(i) => {
            with(|w| {
                if let Some(t) = w.of(id) {
                    t.icon = i.map(|i| Bitmap::new(i.w, i.h, i.bgra));
                }
                w.dirty = true;
            });
        }
        Said::Loading(on) => {
            with(|w| {
                if let Some(t) = w.of(id) {
                    t.loading = on;
                }
                w.dirty = true;
            });
        }
        Said::Way(back, forward) => {
            with(|w| {
                if let Some(t) = w.of(id) {
                    t.way = (back, forward);
                }
                w.dirty = true;
            });
        }
        Said::Sound(on) => {
            with(|w| {
                if let Some(t) = w.of(id) {
                    t.sound = on;
                }
                if on {
                    w.sounded = Some(id);
                }
                w.dirty = true;
            });
            tell(h);
        }
        Said::Full(on) => {
            if with(|w| w.tab().is_some_and(|t| t.id == id) && w.full.is_some() != on) == Some(true) {
                full(h);
            }
        }
        Said::Cursor => cursor(),
        Said::Opened(p) => {
            // What opens by itself is mostly advertising.
            if !p.by_hand {
                with(|w| w.note(tr("A window that wanted to open by itself was blocked")));
                return;
            }
            let at = with(|w| {
                let i = w.tabs.iter().position(|t| t.id == id).unwrap_or(w.on);
                let behind = w.middle.take().is_some_and(|m| m.elapsed() < Duration::from_millis(800)) || unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                let url = p.url.clone();
                let _ = w.add(i + 1, &url, "", Some(p));
                if let Some(t) = w.tabs.get_mut(i + 1) {
                    t.by = id;
                }
                (!behind).then_some(i + 1)
            });
            if let Some(i) = at.flatten() {
                select(h, i);
            }
        }
        Said::Ask(a) => {
            with(|w| {
                // The same question twice is one question.
                if w.tabs.iter().any(|t| t.id == id) && !w.asks.iter().any(|q| q.1 == id && q.2.want == a.want && q.2.url == a.url) {
                    w.asks.push((number(), id, a));
                }
            });
            tell(h);
        }
        Said::Load(d) => {
            let to = with(|w| w.of(id).map(|t| t.home.clone())).flatten().unwrap_or(Rc::new(Cell::new(util::id(h))));
            // One timer for all: large files have news many times in a second.
            let _ = d.listen(Rc::new(move || _ = unsafe { SetTimer(Some(hwnd(to.get())), TELL, 300, None) }));
            with(|w| {
                w.loads.push((number(), id, d));
            });
            tell(h);
        }
        Said::Key((k, ctrl, shift, alt)) => _ = key(h, VIRTUAL_KEY(k), ctrl, shift, alt),
        Said::Leave(forward) => {
            let _ = unsafe { SetFocus(Some(h)) };
            walk(h, forward);
        }
        Said::Close => {
            if let Some(i) = with(|w| w.tabs.iter().position(|t| t.id == id)).flatten() {
                close_tab(h, i);
            }
        }
        Said::Died(all) => {
            let (gone, had) = crate::browser::all(|w| {
                let (mut gone, mut had) = (vec![], false);
                // With the engine the pages of all windows are gone.
                for w in w.iter_mut().filter(|w| all || w.h == h) {
                    w.dirty = true;
                    if all {
                        had |= w.engine.take().is_some();
                    }
                    for t in w.tabs.iter_mut().filter(|t| all && t.page.is_some() || t.id == id) {
                        t.dead = true;
                        (t.loading, t.sound) = (false, false);
                        gone.extend(t.page.take());
                    }
                }
                (gone, had)
            })
            .unwrap_or_default();
            drop(gone);
            // Each page tells of it, and one new engine is enough.
            if had {
                start(h);
            }
        }
    }
}
fn start(h: HWND) {
    let Some(private) = with(|w| w.private) else { return };
    let to = util::id(h);
    let dir = util::data_dir().join("web");
    let quiet = testing() && std::env::var_os("SMOOTH_HEAR").is_none();
    let _ = std::fs::create_dir_all(&dir);
    if let Err(e) = Engine::start(&dir, smooth_core::i18n::tag(), private, quiet, move |r| news(to, News::Engine(r))) {
        news(to, News::Engine(Err(e)));
    }
}
fn cursor() {
    let p = with(|w| w.aimed().filter(|_| w.on_page)).flatten();
    unsafe { SetCursor(p.map(|p| p.0.cursor()).filter(|c| !c.is_invalid()).or(LoadCursorW(None, IDC_ARROW).ok())) };
}
fn full(h: HWND) {
    fill(h, with(|w| w.full.take()).flatten(), |p| _ = with(|w| w.full = Some(p)));
    with(|w| {
        w.list = None;
        w.dirty = true;
    });
    settle(h);
}
/// Type an address, right where it stands.
fn address(h: HWND) {
    let Some((text, r, k)) = with(|w| {
        if w.typing.is_some() || w.full.is_some() {
            return None;
        }
        w.dirty = true;
        let _ = w.paint();
        let r = w.spots.iter().find(|s| s.act == Do::Address && s.r.y < HEAD)?.r.inset(12.0, 4.0);
        Some((w.tab()?.url.clone(), r, w.k))
    })
    .flatten() else {
        return;
    };
    let mut p = POINT { x: (r.x * k).round() as i32, y: (r.y * k).round() as i32 };
    let _ = unsafe { ClientToScreen(h, &mut p) };
    let place = RECT { left: p.x, top: p.y, right: p.x + (r.w * k) as i32, bottom: p.y + (r.h * k) as i32 };
    if let Ok(e) = rename::field(&text, None, place, k, false, h, TYPED) {
        with(|w| {
            w.typing = Some(util::id(e));
            w.list = w.list.take().filter(|l| l.kind == Kind::Ask);
            w.dirty = true;
        });
    }
}
/// `how` as in `rename::field`.
fn typed(h: HWND, how: usize) {
    let text = if matches!(how, 2 | 4 | 5) { with(|w| w.typing).flatten().map(|e| rename::typed(hwnd(e))) } else { rename::answer().map(|a| a.1) };
    match how {
        2 => {
            with(|w| {
                let rows: Vec<Row> =
                    w.book.borrow().suggest(&text.unwrap_or_default(), util::now(), 7).iter().map(|s| Row::site(s, if w.book.borrow().marked(&s.url) { s::STARRED } else { g::CLOCK })).collect();
                w.list = (!rows.is_empty()).then(|| Pop { kind: Kind::Guess, head: String::new(), rows, on: None, top: 0.0 });
                w.dirty = true;
            });
        }
        4 | 5 => {
            with(|w| {
                if let Some(l) = w.list.as_mut().filter(|l| l.kind == Kind::Guess) {
                    let n = l.rows.len();
                    l.on = match (l.on, how) {
                        (None, 5) => Some(0),
                        (None, _) => Some(n - 1),
                        (Some(i), 5) => (i + 1 < n).then_some(i + 1),
                        (Some(i), _) => i.checked_sub(1),
                    };
                    w.dirty = true;
                }
            });
        }
        _ => {
            let to = with(|w| {
                w.typing = None;
                w.dirty = true;
                let list = w.list.take_if(|l| l.kind == Kind::Guess);
                let text = text.filter(|t| how == 1 && !t.trim().is_empty())?;
                let chosen = list.and_then(|l| l.on.map(|i| l.rows[i].act.clone()));
                Some(match chosen {
                    Some(Do::Visit(u)) => u,
                    _ => web::target(&text, w.search),
                })
            });
            match to.flatten() {
                Some(u) => go(h, &u),
                None if how == 0 => focus(),
                None => {}
            }
        }
    }
    settle(h);
}

fn act(h: HWND, d: Do) {
    let page = with(|w| w.page()).flatten();
    // A list goes once something was taken from it, unless it only got shorter.
    let shown = matches!(&d, Do::Extra(id) if with(|w| w.showing(id)) == Some(true));
    let stays = matches!(d, Do::Nothing | Do::Pin(..) | Do::Switch(..) | Do::Unmark(_) | Do::Forget(_) | Do::Cancel(_) | Do::Menu(_) | Do::Answer(..));
    if !stays {
        with(|w| {
            w.list = w.list.take().filter(|l| l.kind == Kind::Ask);
            w.dirty = true;
        });
    }
    match d {
        Do::Tab(i) => select(h, i),
        Do::CloseTab(i) => close_tab(h, i),
        Do::NewTab => open_tab(h, ""),
        Do::Window => _ = another(h),
        Do::Private => run_private(),
        Do::Back => _ = page.map(|p| p.back()),
        Do::Forward => _ = page.map(|p| p.forward()),
        Do::Reload => match page {
            Some(p) if with(|w| w.tab().is_some_and(|t| t.loading)) == Some(true) => p.stop(),
            Some(p) => p.reload(),
            // Its page is made anew.
            None => {
                _ = with(|w| {
                    let on = w.on;
                    if let Some(t) = w.tabs.get_mut(on) {
                        t.dead = false;
                    }
                })
            }
        },
        Do::Address => address(h),
        Do::Star => {
            with(|w| {
                if let Some((u, t)) = w.tab().map(|t| (t.url.clone(), t.title.clone())) {
                    w.book.borrow_mut().mark(&u, &t);
                    w.keep_soon();
                }
            });
        }
        Do::Guard => {
            with(|w| {
                let Some(url) = w.tab().map(|t| t.url.clone()) else { return };
                let host = web::host(&url).to_string();
                if w.book.borrow().blocks_on(&url) {
                    w.book.borrow_mut().spared.push(host);
                } else {
                    w.book.borrow_mut().block = true;
                    w.book.borrow_mut().spared.retain(|s| *s != host);
                }
                w.keep_soon();
                if let Some(p) = w.page() {
                    p.block(w.book.borrow().blocks_on(&url));
                }
            });
            if let Some(p) = page {
                p.reload();
            }
        }
        Do::Silence(i) => {
            if let Some(p) = with(|w| w.tabs.get(i).and_then(|t| t.page.clone())).flatten() {
                p.mute(!p.muted());
            }
        }
        Do::Menu(k) => {
            with(|w| {
                let same = w.list.as_ref().is_some_and(|l| l.kind == k);
                w.list = (!same).then(|| w.list_of(k));
            });
        }
        Do::Visit(u) => go(h, &u),
        Do::Unmark(u) => {
            with(|w| {
                w.book.borrow_mut().marks.retain(|m| m.url != u);
                w.keep_soon();
                refresh(w, Kind::Marks);
            });
        }
        Do::Forget(u) => {
            with(|w| {
                w.book.borrow_mut().visits.retain(|m| m.url != u);
                w.keep_soon();
                refresh(w, Kind::Visits);
            });
        }
        Do::Open(id) => {
            if let Some(path) = finished(id) {
                util::thread("open", move || _ = util::open(&path));
            }
        }
        Do::Reveal(id) => {
            if let Some(path) = finished(id) {
                util::thread("open", move || util::reveal(&path));
            }
        }
        Do::Cancel(id) => {
            let d = with(|w| w.loads.iter().find(|l| l.0 == id).map(|l| l.2.clone())).flatten();
            if let Some(d) = d {
                d.cancel();
            }
            tell(h);
        }
        Do::Answer(id, yes) => {
            let a = with(|w| w.asks.iter().position(|a| a.0 == id).map(|i| w.asks.remove(i).2)).flatten();
            if let Some(a) = a {
                a.answer(yes);
            }
            tell(h);
        }
        Do::Small => {
            let to = util::id(h);
            if let Some(p) = page {
                let _ = p.small(move |ok| news(to, News::Small(ok)));
            }
        }
        Do::Nothing => {}
        // The button it came from closes it, which has happened above.
        Do::Extra(_) if shown => focus(),
        Do::Extra(id) => open_card(h, &id),
        Do::Options(id) => {
            let url = with(|w| w.extras.borrow().get(&id).and_then(|e| Some(e.found.page(e.found.m.options.as_ref()?)))).flatten();
            if let Some(u) = url {
                open_tab(h, &u);
            }
        }
        Do::Switch(id, on) => {
            let it = with(|w| w.extras.borrow().get(&id).and_then(|e| e.it.clone())).flatten();
            if let Some(e) = it {
                let to = util::id(h);
                let _ = e.enable(on, move || inside(hwnd(to), count_extras));
            }
        }
        Do::Pin(id, on) => {
            with(|w| {
                let pins = &mut w.book.borrow_mut().pins;
                pins.retain(|p| *p != id);
                if on {
                    pins.push(id);
                }
                w.keep_soon();
            });
            changed();
        }
        Do::Fetch(id) => {
            with(|w| w.note(tr("The extension is being fetched")));
            later(util::id(h), move || Got::One(extras::fetch(&id)));
        }
        Do::Renew(id) => {
            with(|w| {
                let found = {
                    let mut all = w.extras.borrow_mut();
                    all.waiting.iter().position(|f| f.id == id).map(|i| all.waiting.remove(i))
                };
                if let Some(f) = found {
                    w.sure(Sure::Add(f));
                }
            });
        }
        Do::Drop(id) => _ = with(|w| w.sure(Sure::Drop(id))),
        Do::Sure(yes) => match with(|w| w.sure.take()).flatten() {
            Some(Sure::Add(f)) if yes => take_in(h, f, false),
            Some(Sure::Drop(id)) if yes => {
                let it = with(|w| w.extras.borrow().get(&id).and_then(|e| e.it.clone())).flatten();
                if let Some(e) = it {
                    let to = util::id(h);
                    act(h, Do::Pin(id.clone(), false));
                    let _ = e.remove(move || {
                        extras::forget(&id);
                        inside(hwnd(to), count_extras);
                    });
                }
            }
            other => refuse(other),
        },
        Do::Print => _ = page.map(|p| p.print()),
        Do::Clear => {
            let sure = testing()
                || unsafe {
                    MessageBoxW(
                        Some(h),
                        &HSTRING::from(tr("Clear the history, cookies and saved pages? You will be signed out of websites. Bookmarks and passwords stay.")),
                        &HSTRING::from(tr("Clear browsing data")),
                        MB_OKCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
                    )
                } == IDOK;
            if sure {
                with(|w| {
                    w.book.borrow_mut().visits.clear();
                    w.gone.borrow_mut().clear();
                    w.keep_soon();
                });
                let to = util::id(h);
                // Any page will do: they all keep their things in the same place.
                let any = page.or(with(|w| w.tabs.iter().find_map(|t| t.page.clone())).flatten());
                match any {
                    Some(p) => _ = p.clear(move |ok| news(to, News::Cleared(ok))),
                    None => _ = with(|w| w.note(tr("Open a page first, then the cookies can be cleared too"))),
                }
            }
        }
        Do::Minimize => _ = unsafe { ShowWindow(h, SW_MINIMIZE) },
        Do::Maximize => _ = unsafe { ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }) },
        Do::Close => _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) },
    }
    with(|w| w.dirty = true);
    settle(h);
}
fn refresh(w: &mut Win, k: Kind) {
    if let Some(top) = w.list.as_ref().filter(|l| l.kind == k).map(|l| l.top) {
        w.list = Some(Pop { top, ..w.list_of(k) });
    }
}
fn finished(id: u32) -> Option<String> {
    with(|w| w.loads.iter().find(|l| l.0 == id && l.2.stage() == Stage::Done).map(|l| l.2.path())).flatten()
}
/// A private window is a program of its own, so nothing of it stays here.
fn run_private() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(["--browse", "--private"]).spawn();
    }
}
/// Tab through everything that can be clicked; at the end it is the turn of the page.
fn walk(h: HWND, forward: bool) {
    let page = with(|w| {
        let n = w.spots.len();
        let next = match (w.ring, forward) {
            (None, true) => Some(0),
            (None, false) => n.checked_sub(1),
            (Some(i), true) => (i + 1 < n).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let p = w.page().filter(|_| next.is_none());
        w.ring = next.or(if p.is_none() && n > 0 { Some(if forward { 0 } else { n - 1 }) } else { None });
        w.dirty = true;
        let _ = w.paint();
        w.publish();
        if let Some(i) = w.ring {
            uia::moved_to(util::id(h), uia::number(1, i));
        }
        p
    });
    if let Some(p) = page.flatten() {
        p.focus();
    }
    settle(h);
}
fn key(h: HWND, k: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> bool {
    let Some((on, n, ring, list)) = with(|w| (w.on, w.tabs.len(), w.ring.and_then(|i| w.spots.get(i)).map(|s| s.act.clone()), w.list.is_some())) else { return false };
    let d = match k {
        VK_TAB if ctrl && n > 0 => Do::Tab(if shift { on + n - 1 } else { on + 1 } % n),
        VK_TAB => {
            walk(h, !shift);
            return true;
        }
        VK_RETURN | VK_SPACE if ring.is_some() => ring.unwrap(),
        VK_ESCAPE if ring.is_some() || list => {
            with(|w| {
                (w.ring, w.dirty) = (None, true);
                // A question stays a question.
                w.list = w.list.take().filter(|l| l.kind == Kind::Ask);
            });
            focus();
            settle(h);
            return true;
        }
        VK_T if ctrl && shift => {
            if let Some(s) = with(|w| w.gone.borrow_mut().pop()).flatten() {
                open_tab(h, &s.url);
            }
            return true;
        }
        VK_T if ctrl => Do::NewTab,
        VK_W | VK_F4 if ctrl => Do::CloseTab(on),
        VK_L if ctrl => Do::Address,
        VK_D if alt => Do::Address,
        VK_F6 => Do::Address,
        VK_D if ctrl => Do::Star,
        VK_H if ctrl => Do::Menu(Kind::Visits),
        VK_J if ctrl => Do::Menu(Kind::Loads),
        VK_O if ctrl && shift => Do::Menu(Kind::Marks),
        VK_N if ctrl && shift => Do::Private,
        VK_N if ctrl => Do::Window,
        VK_PRIOR | VK_NEXT if ctrl && shift => {
            with(|w| w.shift(on, if k == VK_PRIOR { on.saturating_sub(1) } else { (on + 1).min(n.saturating_sub(1)) }));
            settle(h);
            return true;
        }
        VK_PRIOR | VK_NEXT if ctrl && n > 0 => Do::Tab(if k == VK_PRIOR { on + n - 1 } else { on + 1 } % n),
        VK_9 if ctrl && n > 0 => Do::Tab(n - 1),
        _ if ctrl && (VK_1.0..=VK_8.0).contains(&k.0) => Do::Tab((k.0 - VK_1.0) as usize),
        VK_F5 => Do::Reload,
        VK_F11 => {
            full(h);
            return true;
        }
        _ => return false,
    };
    act(h, d);
    true
}

/// Things dragged from elsewhere go to the page under them.
struct Here(HWND);
impl Ground for Here {
    fn page(&self, at: (i32, i32)) -> Option<(Rc<Page>, (i32, i32))> {
        inside(self.0, || page_at(at))
    }
}
fn page_at(at: (i32, i32)) -> Option<(Rc<Page>, (i32, i32))> {
    with(|w| {
        let (x, y) = (at.0 as f32 / w.k, at.1 as f32 / w.k);
        let (p, g) = w.aimed()?;
        let free = g.contains(x, y) && !w.list.as_ref().is_some_and(|l| l.kind != Kind::Card && w.list_place(l).contains(x, y));
        free.then(|| (p, within(g, w.k, at)))
    })
    .flatten()
}
fn within(g: Rect, k: f32, at: (i32, i32)) -> (i32, i32) {
    (at.0 - (g.x * k).round() as i32, at.1 - (g.y * k).round() as i32)
}
/// Hand the mouse on to the page, if it is there. Says whether it was.
fn to_page(m: u32, w: WPARAM, at: (i32, i32)) -> bool {
    let held = with(|w| w.press == Press::Page) == Some(true);
    let found = if held {
        with(|w| w.aimed().map(|(p, g)| (p, within(g, w.k, at)))).flatten()
    } else if with(|w| w.press == Press::None) == Some(true) {
        page_at(at)
    } else {
        None
    };
    let was = with(|w| std::mem::replace(&mut w.on_page, found.is_some())) == Some(true);
    match found {
        Some((p, at)) => {
            let data = match m {
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => (w.0 >> 16) as u16 as i16 as i32 as u32,
                WM_XBUTTONDOWN | WM_XBUTTONUP | WM_XBUTTONDBLCLK => (w.0 >> 16 & 0xffff) as u32,
                _ => 0,
            };
            p.mouse(m, (w.0 & 0xffff) as u32, data, at);
            true
        }
        None => {
            if was {
                if let Some((p, _)) = with(|w| w.aimed()).flatten() {
                    p.mouse(WM_MOUSELEAVE, 0, 0, (0, 0));
                }
            }
            false
        }
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    inside(h, || unsafe { turn(h, m, w, l) })
}
unsafe fn turn(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let raw = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
    let k = with(|w| w.k).unwrap_or(1.0);
    let (x, y) = (raw.0 as f32 / k, raw.1 as f32 / k);
    unsafe {
        let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
        match m {
            // As in the window for files: the frame is there for sizing, and cannot be seen.
            WM_NCCALCSIZE if w.0 != 0 => {
                let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = DefWindowProcW(h, m, w, l);
                p.rgrc[0].top = top;
                if IsZoomed(h).as_bool() {
                    let dpi = GetDpiForWindow(h);
                    p.rgrc[0].top += GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) + GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi);
                }
                return r;
            }
            WM_NCHITTEST => {
                let r = DefWindowProcW(h, m, w, l);
                if r.0 != HTCLIENT as isize && r.0 != HTCAPTION as isize {
                    return r;
                }
                let mut p = POINT { x: raw.0, y: raw.1 };
                let _ = ScreenToClient(h, &mut p);
                let (x, y) = (p.x as f32 / k, p.y as f32 / k);
                let (width, full, spot) = with(|w| (w.size.0, w.full.is_some(), w.find(x, y).is_some())).unwrap_or_default();
                let hit = match () {
                    _ if full => HTCLIENT,
                    _ if y < 6.0 && !IsZoomed(h).as_bool() => match x {
                        x if x < 12.0 => HTTOPLEFT,
                        x if x > width - 12.0 => HTTOPRIGHT,
                        _ => HTTOP,
                    },
                    _ if y < TABS && !spot => HTCAPTION,
                    _ => HTCLIENT,
                };
                return LRESULT(hit as isize);
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(h) as f32 / 96.0;
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (SMALLEST.0 * k) as i32, y: (SMALLEST.1 * k) as i32 };
                return LRESULT(0);
            }
            WM_SIZE => {
                let small = w.0 == SIZE_MINIMIZED as usize;
                let p = with(|w| {
                    if !small {
                        w.size = ((raw.0 & 0xffff).max(1) as f32 / k, (raw.1 & 0xffff).max(1) as f32 / k);
                        w.maximized = IsZoomed(h).as_bool();
                        w.list = w.list.take().filter(|l| l.kind == Kind::Ask);
                        w.dirty = true;
                    }
                    w.page().filter(|_| !w.closing)
                });
                if let Some(p) = p.flatten() {
                    p.show(!small);
                }
                look_up(h);
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_MOVE => {
                let pages = with(|w| (w.page(), w.card.as_ref().and_then(|c| c.page.clone())));
                for p in pages.into_iter().flat_map(|p| [p.0, p.1]).flatten() {
                    p.moved();
                }
                look_up(h);
                settle(h);
            }
            NOTCH => {
                look_up(h);
                settle(h);
            }
            // Show where the tab would go.
            WM_MOVING if with(|w| w.loose) == Some(true) => {
                let to = aim(h, cursor_at());
                let marked = all(|w| {
                    for w in w.iter_mut() {
                        let mark = to.filter(|t| t.0 == w.h).map(|t| t.1);
                        w.dirty |= w.mark != mark;
                        w.mark = mark;
                        if w.h == h {
                            let _ = w.root.SetOpacity(if to.is_some() { 0.45 } else { 1.0 });
                        }
                    }
                    w.iter().filter(|w| w.dirty).map(|w| w.h).collect::<Vec<_>>()
                });
                for h in marked.unwrap_or_default() {
                    inside(h, || settle(h));
                }
                return LRESULT(1);
            }
            WM_DPICHANGED => {
                with(|p| {
                    p.k = (w.0 & 0xffff) as f32 / 96.0;
                    _ = p.style();
                });
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                with(|w| {
                    if w.paint().is_err() {
                        // The graphics card may have been reset meanwhile.
                        w.gfx.recover();
                        w.dirty = true;
                    }
                    if uia::listening() {
                        w.publish();
                    }
                });
            }
            WM_MOUSEMOVE => {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                to_page(m, w, raw);
                with(|w| {
                    w.over = (x, y);
                    let hot = w.find(x, y);
                    w.dirty |= w.hot != hot;
                    w.hot = hot;
                });
                let mut at = POINT { x: raw.0, y: raw.1 };
                let _ = ClientToScreen(h, &mut at);
                match with(|w| w.pull(x, y)).flatten() {
                    Some(Pull::Begin(i)) => select(h, i),
                    Some(Pull::Window) => carry(h),
                    Some(Pull::Out(id, grab)) => {
                        if let Ok(new) = tear(h, id, grab, at) {
                            inside(new, || carry(new));
                        }
                    }
                    None => {}
                }
                settle(h);
            }
            WM_MOUSELEAVE => {
                to_page(m, WPARAM(0), (-1, -1));
                with(|w| {
                    // A tab that is held stays where it is.
                    if !matches!(w.press, Press::Drag(..)) {
                        (w.over, w.hot, w.dirty) = ((-1.0, -1.0), None, true);
                    }
                });
                settle(h);
            }
            WM_SETCURSOR if l.0 as u32 & 0xffff == HTCLIENT => {
                cursor();
                return LRESULT(1);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK | WM_MBUTTONDOWN | WM_MBUTTONDBLCLK | WM_XBUTTONDOWN | WM_XBUTTONDBLCLK => {
                let left = matches!(m, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK);
                let now = with(|w| {
                    (w.over, w.down, w.ring) = ((x, y), (x, y), None);
                    let on = w.find(x, y).map(|i| w.spots[i].act.clone());
                    let list = w.list.as_ref().map(|l| (w.list_place(l).contains(x, y), l.kind));
                    // A suggestion is gone before the button is let go, as the box loses the keyboard.
                    if left && list == Some((true, Kind::Guess)) {
                        return on;
                    }
                    // A click beside a list closes it, and a question waits. The button it came from does that itself.
                    let own = |k| on == Some(Do::Menu(k)) || matches!(&on, Some(Do::Extra(id)) if w.showing(id));
                    if matches!(list, Some((false, k)) if k != Kind::Ask && !own(k)) {
                        w.list = None;
                        w.dirty = true;
                    }
                    if let Some(d) = on.filter(|_| left) {
                        w.press = Press::Spot(d);
                    }
                    None
                });
                if let Some(d) = now.flatten() {
                    act(h, d);
                    return LRESULT(0);
                }
                if to_page(m, w, raw) {
                    with(|w| w.press = Press::Page);
                    focus();
                } else {
                    let _ = SetFocus(Some(h));
                }
                SetCapture(h);
                settle(h);
            }
            WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP => {
                if to_page(m, w, raw) && m == WM_MBUTTONUP {
                    with(|w| w.middle = Some(Instant::now()));
                }
                let moved = with(|w| matches!(w.press, Press::Drag(..))) == Some(true);
                let on = with(|w| {
                    w.dirty |= moved;
                    let on = w.find(x, y).map(|i| w.spots[i].act.clone());
                    match (std::mem::replace(&mut w.press, Press::None), on, m) {
                        (Press::Spot(d), Some(o), WM_LBUTTONUP) if d == o => Some(o),
                        (Press::None, Some(Do::Tab(i)), WM_MBUTTONUP) => Some(Do::CloseTab(i)),
                        _ => None,
                    }
                });
                let _ = ReleaseCapture();
                if moved {
                    focus();
                }
                match on.flatten() {
                    Some(d) => act(h, d),
                    None => settle(h),
                }
                if m == WM_XBUTTONUP {
                    return LRESULT(1);
                }
            }
            WM_CAPTURECHANGED => {
                with(|w| w.dirty |= matches!(std::mem::replace(&mut w.press, Press::None), Press::Drag(..)));
                settle(h);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let mut p = POINT { x: raw.0, y: raw.1 };
                let _ = ScreenToClient(h, &mut p);
                let by = (w.0 >> 16) as i16 as f32 / 120.0;
                if !to_page(m, w, (p.x, p.y)) && m == WM_MOUSEWHEEL {
                    with(|w| {
                        let Some(l) = &w.list else { return };
                        let most = (w.list_height(l) - w.list_place(l).h).max(0.0);
                        let top = (l.top - by * ROW * 2.0).clamp(0.0, most);
                        w.list.as_mut().unwrap().top = top;
                        w.dirty = true;
                    });
                    settle(h);
                }
            }
            WM_SETFOCUS => {
                // Not from in here: the page takes the keyboard by asking Windows for it.
                if with(|w| w.ring.is_none() && w.page().is_some()) == Some(true) && !down(VK_LBUTTON) {
                    focus();
                }
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !key(h, VIRTUAL_KEY(w.0 as u16), down(VK_CONTROL), down(VK_SHIFT), m == WM_SYSKEYDOWN && down(VK_MENU)) {
                    return DefWindowProcW(h, m, w, l);
                }
            }
            // On an empty tab one can just begin to type.
            WM_CHAR if with(|w| w.page().is_none() && w.ring.is_none()) == Some(true) => {
                let c = char::from_u32(w.0 as u32).filter(|c| !c.is_control() && *c != ' ');
                if c.is_some() {
                    address(h);
                    if let Some(e) = with(|w| w.typing).flatten() {
                        let _ = PostMessageW(Some(hwnd(e)), WM_CHAR, w, l);
                    }
                }
            }
            WM_CTLCOLOREDIT => return rename::colours(w, with(|w| w.pal.dark).unwrap_or(true)),
            NEWS => hear(),
            TYPED => typed(h, w.0),
            ORDER => {
                let id = l.0 as u32;
                match Order::of(w.0) {
                    Some(Order::Allow) => act(h, Do::Answer(id, true)),
                    Some(Order::Deny) => act(h, Do::Answer(id, false)),
                    Some(Order::Cancel) => act(h, Do::Cancel(id)),
                    Some(Order::Forget) => {
                        with(|w| w.loads.retain(|l| l.0 != id || l.2.stage() == Stage::Going));
                        tell(h);
                    }
                    Some(Order::Show) => {
                        // Of a question its tab, or else the one that plays.
                        let of = |w: &mut Win| w.asks.iter().find(|a| a.0 == id).map(|a| a.1).or(w.sounded);
                        if let Some(i) = with(|w| of(w).and_then(|t| w.tabs.iter().position(|x| x.id == t))).flatten() {
                            select(h, i);
                        }
                        front(h);
                    }
                    None => {}
                }
            }
            WM_TIMER => {
                let _ = KillTimer(Some(h), w.0);
                match w.0 {
                    KEEP => keep(h),
                    TELL => tell(h),
                    MEASURE => measure(h),
                    NOTE => {
                        with(|w| {
                            if w.list.take_if(|l| l.kind == Kind::Note).is_some() {
                                w.dirty = true;
                            }
                        });
                        with(|w| w.ask());
                        settle(h);
                    }
                    _ => {}
                }
            }
            WM_COPYDATA => {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.dwData != 1 || d.cbData > 1 << 20 || (d.lpData.is_null() && d.cbData > 0) {
                    return LRESULT(0);
                }
                // Not every sender takes care that it lies evenly.
                let bytes = if d.cbData == 0 { &[][..] } else { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) };
                let text = String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>());
                // One that only waits for downloads leaves it to another.
                let h = other(h).filter(|_| with(|w| w.closing) == Some(true)).unwrap_or(h);
                inside(h, || {
                    reopen(h);
                    if let Some(u) = wanted(&text) {
                        open_tab(h, &u);
                    }
                    front(h);
                });
                return LRESULT(1);
            }
            WM_ACTIVATE | WM_SETTINGCHANGE => {
                if m == WM_SETTINGCHANGE || w.0 & 0xffff != 0 {
                    look_up(h);
                    let (cfg, new) = look();
                    with(|w| {
                        w.search = cfg.search.engine;
                        if w.look != new {
                            w.look = new;
                            let _ = w.style();
                        }
                        // The notch may have gone away with a question.
                        if !w.asks.is_empty() {
                            w.told = Report::default();
                        }
                    });
                    tell(h);
                    settle(h);
                }
                return DefWindowProcW(h, m, w, l);
            }
            WM_GETOBJECT => {
                with(|w| w.publish());
                return uia::answer(h, w, l).unwrap_or_else(|| DefWindowProcW(h, m, w, l));
            }
            // Somebody asked through the accessibility of Windows.
            WM_NULL => {
                while let Some(e) = crate::win::next() {
                    let crate::win::Ev::Ask(_, id, Asked::Press) = e else { continue };
                    if let Some(d) = with(|w| w.spots.get(uia::number_of(id).1).map(|s| s.act.clone())).flatten() {
                        act(h, d);
                    }
                }
            }
            WM_QUERYENDSESSION => {
                keep(h);
                return LRESULT(1);
            }
            WM_CLOSE => leave(h),
            WM_DESTROY if all(|w| w.is_empty()) == Some(true) => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    LRESULT(0)
}
fn front(h: HWND) {
    if !testing() {
        unsafe {
            let _ = ShowWindow(h, if IsIconic(h).as_bool() { SW_RESTORE } else { SW_SHOW });
        }
        util::foreground(h);
    }
}
/// Write down the tabs, the bookmarks, the history and where the window is.
fn keep(h: HWND) {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let placed = unsafe { GetWindowPlacement(h, &mut p) }.is_ok();
    let book = all(|all| {
        // shortcut: the tabs of all windows come back in one, keep a list of windows if somebody misses them.
        all.sort_by_key(|w| w.h != h);
        let w = all.first().filter(|w| w.h == h && !w.private)?;
        let mut b = w.book.borrow_mut();
        if placed && w.full.is_none() && !w.closing {
            let r = p.rcNormalPosition;
            b.window = Some((r.left, r.top, r.right - r.left, r.bottom - r.top, w.maximized));
        }
        let open = || all.iter().filter(|w| !w.closing);
        if let Some(w) = open().next() {
            b.tabs = open().flat_map(|w| &w.tabs).filter(|t| !t.url.is_empty()).map(|t| Site { url: t.url.clone(), title: t.title.clone(), ..Default::default() }).collect();
            b.on = w.tabs[..w.on.min(w.tabs.len())].iter().filter(|t| !t.url.is_empty()).count();
        }
        Some(b.clone())
    });
    if let Some(b) = book.flatten() {
        let _ = store::save(&crate::app::file("browser.json"), &b);
    }
}
/// The window goes at once. If something is still being downloaded, the program stays until that is done.
fn leave(h: HWND) {
    // The last window is what comes back next time. The tabs of another can be called back.
    let last = other(h).is_none();
    if last {
        keep(h);
    }
    let _ = unsafe { ShowWindow(h, SW_HIDE) };
    let tabs = with(|w| {
        w.closing = true;
        (w.typing, w.on) = (None, 0);
        if !last {
            w.gone.borrow_mut().extend(w.tabs.iter().filter(|t| !t.url.is_empty()).map(|t| Site { url: t.url.clone(), title: t.title.clone(), ..Default::default() }));
        }
        std::mem::take(&mut w.tabs)
    });
    if !last {
        keep(h);
    }
    for t in tabs.unwrap_or_default() {
        if let Some(k) = with(|w| w.stage.Children()).and_then(|k| k.ok()) {
            let _ = k.Remove(&t.visual);
        }
        drop(part(t));
    }
    tell(h);
}
/// Somebody wants the window back that only waited for downloads.
fn reopen(h: HWND) {
    if with(|w| std::mem::take(&mut w.closing)) == Some(true) {
        restore(h, None);
    }
}
/// The tabs of last time, and what was asked for.
fn restore(h: HWND, url: Option<String>) {
    let on = with(|w| {
        let (tabs, mut on) = if w.private {
            (vec![], 0)
        } else {
            {
                let b = w.book.borrow();
                (b.tabs.clone(), b.on)
            }
        };
        for t in &tabs {
            let _ = w.add(w.tabs.len(), &t.url, &t.title, None);
        }
        if url.is_some() || tabs.is_empty() {
            let _ = w.add(w.tabs.len(), url.as_deref().unwrap_or(""), "", None);
            on = w.tabs.len() - 1;
        }
        on.min(w.tabs.len() - 1)
    });
    select(h, on.unwrap_or(0));
}
/// What was given on the command line or by another copy: an address, or something to look for.
fn wanted(text: &str) -> Option<String> {
    let t = text.trim();
    (!t.is_empty()).then(|| web::target(t, look().0.search.engine))
}
/// Give it to the window that is already there.
fn hand_over(text: &str) -> bool {
    unsafe {
        let mut h = HWND::default();
        while let Ok(next) = FindWindowExW(None, Some(h), CLASS, None) {
            h = next;
            if !GetPropW(h, PRIVATE).is_invalid() {
                continue;
            }
            let text: Vec<u16> = text.encode_utf16().collect();
            let data = COPYDATASTRUCT { dwData: 1, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
            let (mut pid, mut out) = (0, 0usize);
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 3000, Some(&mut out));
            return out == 1;
        }
    }
    false
}
/// Comes back when the window is closed, or at once if there is one already.
pub fn run(args: &[String]) -> Result<()> {
    let private = args.first().is_some_and(|a| a == "--private");
    let text = args[private as usize..].join(" ");
    if !private && hand_over(&text) {
        return Ok(());
    }
    unsafe {
        OleInitialize(None)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let h = open_window(wanted(&text), private)?;
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        close(h);
        Ok(())
    }
}
fn close(h: HWND) {
    let Some(w) = all(|w| w.iter().position(|w| w.h == h).map(|i| w.remove(i))).flatten() else { return };
    // The notch forgets what this window said.
    crate::win::report(&Report { window: util::id(h), ..Default::default() });
    uia::forget(util::id(h));
    unsafe {
        let _ = RevokeDragDrop(h);
        let _ = RemovePropW(h, PRIVATE);
    }
    drop(w);
    let _ = unsafe { DestroyWindow(h) };
}
/// The first window, with the tabs of last time.
fn open_window(url: Option<String>, private: bool) -> Result<HWND> {
    let (h, maximized) = make_window(private, None)?;
    // From here on it is the turn of this one.
    NOW.set(util::id(h));
    restore(h, url);
    start(h);
    with(|w| w.paint());
    if !testing() {
        let _ = unsafe { ShowWindow(h, if maximized { SW_MAXIMIZE } else { SW_SHOWNORMAL }) };
        util::foreground(h);
    }
    Ok(h)
}
/// Another window beside this one, with an empty tab.
fn another(h: HWND) -> Result<HWND> {
    let r = normal(h);
    let new = make_window(with(|w| w.private).unwrap_or(false), Some((r.left + 32, r.top + 32, r.right - r.left, r.bottom - r.top)))?.0;
    inside(new, || {
        front(new);
        open_tab(new, "");
    });
    Ok(new)
}
/// Where the window is when it is not maximized.
fn normal(h: HWND) -> RECT {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let _ = unsafe { GetWindowPlacement(h, &mut p) };
    p.rcNormalPosition
}
/// Give a tab a window of its own, so that the pointer at `at` holds it where it did.
fn tear(h: HWND, id: u32, grab: (f32, f32), at: POINT) -> Result<HWND> {
    let (k, private, label) = with(|w| (w.k, w.private, w.label())).ok_or(E_FAIL)?;
    let r = normal(h);
    let (x, y) = (at.x - ((10.0 + label + grab.0) * k) as i32, at.y - ((5.0 + grab.1) * k) as i32);
    let _ = unsafe { ReleaseCapture() };
    let new = make_window(private, Some((x, y, r.right - r.left, r.bottom - r.top)))?.0;
    hand(h, id, new, 0);
    Ok(new)
}
/// Put a tab into another window. Its page goes on with what it does.
fn hand(from: HWND, id: u32, to: HWND, at: usize) {
    let got = inside(from, || {
        let got = with(|w| {
            let i = w.tabs.iter().position(|t| t.id == id)?;
            let t = w.tabs.remove(i);
            if let Ok(k) = w.stage.Children() {
                let _ = k.Remove(&t.visual);
            }
            if w.on > i || w.on == w.tabs.len() {
                w.on = w.on.saturating_sub(1);
            }
            let (asks, rest) = std::mem::take(&mut w.asks).into_iter().partition::<Vec<_>, _>(|a| a.1 == id);
            w.asks = rest;
            let (loads, rest) = std::mem::take(&mut w.loads).into_iter().partition::<Vec<_>, _>(|l| l.1 == id);
            w.loads = rest;
            w.dirty = true;
            Some((t, asks, loads, w.sounded.take_if(|s| *s == id)))
        });
        // Not the other way round: whoever comes last has the keyboard.
        match with(|w| (w.tabs.is_empty(), w.on)) {
            Some((true, _)) => _ = unsafe { ShowWindow(from, SW_HIDE) },
            Some((_, on)) => select(from, on),
            None => {}
        }
        got.flatten()
    });
    let Some((t, asks, loads, sounded)) = got else { return };
    t.home.set(util::id(to));
    let page = t.page.clone();
    inside(to, || {
        let at = with(|w| {
            if let Ok(k) = w.stage.Children() {
                let _ = k.InsertAtTop(&t.visual);
            }
            let at = at.min(w.tabs.len());
            w.tabs.insert(at, t);
            if at <= w.on && w.tabs.len() > 1 {
                w.on += 1;
            }
            w.asks.extend(asks);
            w.loads.extend(loads);
            w.sounded = sounded.or(w.sounded);
            at
        });
        if let Some(p) = page {
            p.adopt(to);
        }
        front(to);
        select(to, at.unwrap_or(0));
        tell(to);
    });
    inside(from, || {
        if with(|w| w.tabs.is_empty()) == Some(true) {
            leave(from);
        } else {
            tell(from);
        }
    });
}
fn cursor_at() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}
/// The window of ours whose row of tabs is at this point, and which place there. `h` itself does not count.
fn aim(h: HWND, at: POINT) -> Option<(HWND, usize)> {
    unsafe {
        let mut next = GetWindow(h, GW_HWNDNEXT);
        while let Ok(x) = next {
            next = GetWindow(x, GW_HWNDNEXT);
            let (mut r, mut cloaked) = (RECT::default(), 0u32);
            let _ = GetWindowRect(x, &mut r);
            let _ = DwmGetWindowAttribute(x, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let over = (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y);
            if !over || cloaked != 0 || !IsWindowVisible(x).as_bool() || IsIconic(x).as_bool() || GetWindowLongW(x, GWL_EXSTYLE) as u32 & (WS_EX_TRANSPARENT | WS_EX_TOPMOST).0 != 0 {
                continue;
            }
            // Whatever is on top there counts, and nothing below it.
            let mut p = at;
            let _ = ScreenToClient(x, &mut p);
            return inside(x, || with(|w| (!w.closing && w.full.is_none() && p.y as f32 <= (TABS + 8.0) * w.k).then(|| (x, w.slot_at(p.x as f32 / w.k))))).flatten();
        }
        None
    }
}
/// Move the window with the mouse that is still pressed, and put its tab where it is let go.
fn carry(h: HWND) {
    with(|w| w.loose = true);
    let (mut was, mut is) = (RECT::default(), RECT::default());
    unsafe {
        let _ = GetWindowRect(h, &mut was);
        let _ = ReleaseCapture();
        if !testing() {
            // Windows does the moving, so the edges of the screen work as always. It comes back when the button is let go.
            let p = cursor_at();
            SendMessageW(h, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(((p.y as u16 as isize) << 16) | p.x as u16 as isize)));
        }
        let _ = GetWindowRect(h, &mut is);
    }
    // Where it was before means Escape.
    dock(h, (was != is).then(cursor_at));
}
fn dock(h: HWND, at: Option<POINT>) {
    let to = at.and_then(|at| aim(h, at));
    all(|w| {
        for w in w.iter_mut() {
            w.dirty |= w.mark.take().is_some();
            if w.h == h {
                w.loose = false;
                let _ = w.root.SetOpacity(1.0);
            }
        }
    });
    if let (Some((to, i)), Some(id)) = (to, with(|w| w.tabs.first().map(|t| t.id)).flatten()) {
        hand(h, id, to, i);
    }
}
/// See where the notch is now. It has words of any length, so the gap grows in steps.
fn look_up(h: HWND) {
    let Some(k) = with(|w| w.k) else { return };
    let gap = crate::win::notch_over(h, (TABS * k) as i32).map(|(a, b)| {
        let (mid, half) = ((a + b) as f32 / 2.0 / k, (b - a) as f32 / 2.0 / k);
        let half = (half / 24.0).ceil() * 24.0 + 10.0;
        (mid - half, mid + half)
    });
    with(|w| {
        w.dirty |= w.gap != gap;
        w.gap = gap;
    });
}
/// A window without tabs, and whether it was maximized last time. Those after the first share everything with it.
fn make_window(private: bool, place: Option<(i32, i32, i32, i32)>) -> Result<(HWND, bool)> {
    let (cfg, l) = look();
    smooth_core::i18n::set_language(smooth_core::i18n::resolve(&cfg.general.language, util::system_look().language));
    let shared = all(|w| w.first().map(|w| (w.gfx.clone(), w.book.clone(), w.gone.clone(), w.engine.clone(), w.extras.clone()))).flatten();
    let first = shared.is_none();
    let (gfx, book, gone, engine, extras) = match shared {
        Some(s) => s,
        None => (Gfx::new()?, Rc::new(RefCell::new(store::load::<Book>(&crate::app::file("browser.json")))), Default::default(), None, Default::default()),
    };
    gfx.shared.set_locale(smooth_core::i18n::tag());
    if !cfg.look.font.is_empty() {
        gfx.shared.set_family(&cfg.look.font);
    }
    let window = book.borrow().window.filter(|_| first);
    unsafe {
        let hi = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: hi.into(),
            lpszClassName: CLASS,
            hIcon: LoadIconW(Some(hi.into()), PCWSTR(1 as _)).unwrap_or_default(),
            ..Default::default()
        });
        let (x, y, w, hh) = place.unwrap_or_else(|| crate::files::placed(window, private));
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, CLASS, w!("Lasur"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, hh, None, None, Some(hi.into()), None)?;
        for (what, value) in [(DWMWA_USE_HOSTBACKDROPBRUSH, 1u32), (DWMWA_USE_IMMERSIVE_DARK_MODE, l.1 as u32), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32)] {
            let _ = DwmSetWindowAttribute(h, what, &value as *const _ as _, 4);
        }
        if private {
            let _ = SetPropW(h, PRIVATE, Some(HANDLE(1 as _)));
        }
        // The bar knows it by this name.
        if let Ok(s) = windows::Win32::UI::Shell::PropertiesSystem::SHGetPropertyStoreForWindow::<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore>(h) {
            let _ = s.SetValue(&windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID, &smooth_core::tasks::BROWSER.into());
        }
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let mut c = RECT::default();
        GetClientRect(h, &mut c)?;
        let k = GetDpiForWindow(h) as f32 / 96.0;
        let size = (c.right.max(1) as f32, c.bottom.max(1) as f32);

        let target = gfx.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, false)?;
        let root: ContainerVisual = gfx.compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;
        let (glass, chrome, still, stage) = (Glass::new(&gfx, size)?, gfx.layer()?, gfx.layer()?, gfx.compositor.CreateContainerVisual()?);
        stage.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let pop = (Glass::new(&gfx, size)?, gfx.layer()?);
        // It lies on the page, which the live backdrop of Windows does not see.
        pop.0.over()?;
        pop.0.content.Children()?.InsertAtTop(&pop.1.visual)?;
        let kids = root.Children()?;
        kids.InsertAtTop(&glass.root)?;
        kids.InsertAtTop(&chrome.visual)?;
        kids.InsertAtTop(&still.visual)?;
        kids.InsertAtTop(&stage)?;
        kids.InsertAtTop(&pop.0.root)?;
        let maximized = window.is_some_and(|w| w.4) && !private;
        let mut w = Win {
            h,
            root,
            gfx,
            _target: target,
            glass,
            chrome,
            still,
            stage,
            pop,
            engine,
            oops: None,
            private,
            search: cfg.search.engine,
            book,
            tabs: vec![],
            on: 0,
            rest: vec![],
            gone,
            asks: vec![],
            sounded: None,
            loads: vec![],
            told: Report::default(),
            notch: false,
            list: None,
            extras,
            card: None,
            sure: None,
            typing: None,
            k,
            size: (size.0 / k, size.1 / k),
            placed: Default::default(),
            pal: colours(&l, WALL),
            look: l,
            spots: vec![],
            field: Rect::default(),
            dirty: true,
            over: (-1.0, -1.0),
            hot: None,
            press: Press::None,
            down: (0.0, 0.0),
            lane: Lane::default(),
            gap: None,
            loose: false,
            mark: None,
            on_page: false,
            ring: None,
            middle: None,
            maximized: false,
            full: None,
            closing: false,
        };
        if first && !private {
            w.extras.borrow_mut().read(None);
        }
        w.style()?;
        w.glass.show()?;
        all(|a| a.push(w));
        pages::accept(h, Box::new(Here(h)))?;
        inside(h, || look_up(h));
        Ok((h, maximized))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::Arc;
    use windows::Win32::System::StationsAndDesktops::*;

    windows::core::link!("user32.dll" "system" fn PrintWindow(h: HWND, to: HDC, how: u32) -> BOOL);

    fn pump() {
        let mut m = MSG::default();
        while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let since = Instant::now();
        while !f() {
            let state = || with(|w| (w.oops.clone(), w.on, w.tabs.iter().map(|t| (t.url.clone(), t.title.clone(), t.page.is_some(), t.loading, t.dead)).collect::<Vec<_>>()));
            assert!(since.elapsed() < Duration::from_secs(15), "waited too long: {what}; {:?}", state());
            pump();
        }
    }
    /// The answer of the page in front, as JSON.
    fn js(script: &str) -> String {
        let got: Rc<RefCell<Option<String>>> = Default::default();
        let to = got.clone();
        with(|w| w.page()).flatten().expect("a page").run(script, move |s| _ = to.replace(Some(s))).unwrap();
        until(script, || got.borrow().is_some());
        got.take().unwrap()
    }
    fn title() -> String {
        with(|w| w.tab().map(|t| t.title.clone())).flatten().unwrap_or_default()
    }
    fn paint() {
        with(|w| {
            w.dirty = true;
            w.paint().unwrap();
            w.publish();
        });
    }
    fn click(h: HWND, d: Do) {
        paint();
        let (r, k) = with(|w| (w.spots.iter().find(|s| s.act == d).unwrap_or_else(|| panic!("no {d:?}")).r, w.k)).unwrap();
        mouse(h, WM_LBUTTONDOWN, WM_LBUTTONUP, (r.cx() * k, r.cy() * k));
    }
    fn press(h: HWND, k: VIRTUAL_KEY, ctrl: bool) {
        assert!(key(h, k, ctrl, false, false));
    }
    fn mouse(h: HWND, down: u32, up: u32, at: (f32, f32)) {
        let l = LPARAM(((at.1 as isize) << 16) | at.0 as isize);
        unsafe {
            SendMessageW(h, WM_MOUSEMOVE, None, Some(l));
            SendMessageW(h, down, Some(WPARAM(1)), Some(l));
            SendMessageW(h, up, None, Some(l));
        }
    }
    /// Pages of our own. Whatever is not known gets the first one.
    fn serve() -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                std::thread::spawn(move || {
                    let (mut b, mut n) = ([0u8; 8192], 0);
                    while !b[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut b[n..]) {
                            Ok(more) if more > 0 => n += more,
                            _ => return,
                        }
                    }
                    let path = String::from_utf8_lossy(&b[..n]).split(' ').nth(1).unwrap_or("").to_string();
                    let send = |s: &mut std::net::TcpStream, head: &str, body: &[u8]| {
                        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\n{head}\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
                        let _ = s.write_all(body);
                    };
                    match path.as_str() {
                        "/file" => {
                            let _ = s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=lasur-test.bin\r\nContent-Length: 400000\r\n\r\n");
                            for _ in 0..40 {
                                let _ = s.write_all(&[7; 10000]);
                                std::thread::sleep(Duration::from_millis(40));
                            }
                        }
                        "/two" => send(&mut s, "Content-Type: text/html", b"<title>Two</title><body style='background:#c33'>second"),
                        "/pop" => send(&mut s, "Content-Type: text/html", b"<title>Pop</title><script>setTimeout(()=>open('/two'),200)</script>"),
                        "/favicon.ico" => send(&mut s, "Content-Type: image/svg+xml", b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 9 9'><circle cx='5' cy='5' r='4' fill='red'/></svg>"),
                        _ => send(
                            &mut s,
                            "Content-Type: text/html",
                            br#"<title>One</title><link rel=icon type=image/svg+xml href=/favicon.ico><body style="margin:0;background:linear-gradient(90deg,#16c,#fc3)">
                            <a id=a href=/two target=_blank style="display:block;height:60px;background:#fff">open</a><div id=d style="height:60px;cursor:pointer;background:#3a3" onclick="document.title='clicked '+event.clientX+' '+event.clientY">hit</div>
                            <input id=i style="height:40px"><canvas id=c width=320 height=180></canvas><video id=v muted></video><h1 style="font-size:90px">Lorem ipsum dolor sit amet consetetur</h1><div style="height:3000px"></div>
                            <script src="https://static.criteo.com/js/x.js" onerror="window.ad='gone'"></script>"#,
                        ),
                    }
                });
            }
        });
        at
    }
    fn picture(h: HWND, name: &str) {
        let Ok(dir) = std::env::var("PICTURES") else { return };
        paint();
        let since = Instant::now();
        while since.elapsed() < Duration::from_millis(700) {
            pump();
        }
        unsafe {
            let mut r = RECT::default();
            GetClientRect(h, &mut r).unwrap();
            let dc = GetDC(None);
            let (mem, bmp) = (CreateCompatibleDC(Some(dc)), CreateCompatibleBitmap(dc, r.right, r.bottom));
            SelectObject(mem, bmp.into());
            // 3: only the inside, and with what the graphics card draws.
            let _ = PrintWindow(h, mem, 3);
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: r.right, biHeight: -r.bottom, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (r.right * r.bottom * 4) as usize];
            GetDIBits(mem, bmp, 0, r.bottom as u32, Some(bgra.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
            bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[3] = 255);
            smooth_platform::image::save_png(&std::path::Path::new(&dir).join(name), &smooth_platform::image::Pixels { w: r.right as u32, h: r.bottom as u32, bgra }).unwrap();
            let _ = DeleteDC(mem);
            let _ = DeleteObject(bmp.into());
            ReleaseDC(None, dc);
        }
    }
    /// On a desktop of its own that nobody sees, with data of its own.
    fn hidden(f: impl FnOnce() + Send + 'static) {
        let home = std::env::temp_dir().join(format!("lasur-web-{}", std::process::id()));
        std::env::set_var("SMOOTH_HOME", &home);
        let r = std::thread::spawn(move || unsafe {
            let d = CreateDesktopW(&HSTRING::from(format!("lasur-web-{}", std::process::id())), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            OleInitialize(None).unwrap();
            let _q = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })
                .unwrap();
            f();
        })
        .join();
        // The engine lets go of its files a moment later.
        for _ in 0..50 {
            if std::fs::remove_dir_all(&home).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        r.unwrap();
    }

    #[test]
    fn a_long_host_cannot_hide_its_end() {
        let q = Question { id: 1, host: format!("accounts.google.com.{}.evil.example", "a".repeat(80)), want: web::Want::Camera };
        let s = question(&q);
        assert!(s.starts_with('…') && s.contains("a.evil.example "), "{s}");
    }

    #[test]
    fn no_tab_lies_under_the_notch() {
        let gap = (500.0, 900.0);
        for n in 1..40 {
            let (w, xs) = slots(n, (8.0, 1400.0), Some(gap));
            assert_eq!(xs.len(), n + 1);
            for (i, x) in xs.iter().enumerate() {
                let wide = if i == n { 38.0 } else { w };
                assert!(x + wide <= gap.0 || *x >= gap.1, "{n}: {x} {w}");
                assert!(x + wide <= 1400.0 && (i == 0 || *x >= xs[i - 1] + w), "{n}: {x} {w}");
            }
        }
        assert_eq!(slots(2, (8.0, 1400.0), Some(gap)), (220.0, vec![8.0, 228.0, 448.0]));
        assert_eq!(slots(3, (8.0, 1400.0), None).1, [8.0, 228.0, 448.0, 668.0]);
    }

    #[test]
    #[ignore]
    fn extensions_work() {
        hidden(|| {
            let at = serve();
            let h = open_window(Some(at.clone()), false).unwrap();
            let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
            until("the first page", || title() == "One" && with(|w| !w.tabs[0].loading).unwrap());
            let dir = util::data_dir().join("ext-try");
            std::fs::create_dir_all(&dir).unwrap();
            let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
            put(
                "manifest.json",
                r#"{"manifest_version":3,"name":"Try","version":"1.0","permissions":["storage","tabs","scripting","activeTab","contextMenus"],"host_permissions":["<all_urls>"],"action":{"default_popup":"pop.html"},"options_ui":{"page":"opt.html"},"background":{"service_worker":"bg.js"},"content_scripts":[{"matches":["<all_urls>"],"js":["c.js"]}]}"#,
            );
            put("c.js", "document.documentElement.dataset.ext='here'");
            put("bg.js", "chrome.runtime.onInstalled.addListener(()=>chrome.storage.local.set({a:1}))");
            put("pop.html", "<title>Pop</title><body style='width:300px;height:200px'>popup<script src=p.js></script>");
            put("p.js", "window.out={};(async()=>{const s=async(k,f)=>{try{out[k]=await f()}catch(e){out[k]='! '+e}};await s('store',()=>chrome.storage.local.get());await s('active',async()=>(await chrome.tabs.query({active:true,currentWindow:true})).map(t=>[t.id,t.windowId,t.url]));await s('all',async()=>(await chrome.tabs.query({})).map(t=>[t.id,t.windowId,t.active,t.url]));await s('exec',async()=>{const t=(await chrome.tabs.query({})).find(t=>(t.url||'').startsWith('http://127'));return (await chrome.scripting.executeScript({target:{tabId:t.id},func:()=>document.title}))[0].result});await s('windows',async()=>(await chrome.windows.getAll()).length);out.api=Object.keys(chrome).join();document.title='done'})();addEventListener('mousedown',e=>window.hit=e.clientX+' '+e.clientY)");
            // Like some real ones: it asks for a size, and then fills what it got.
            put(
                "opt.html",
                "<title>Opt</title><style>:root{--w:600px;--h:430px}html,body{margin:0;width:var(--w)!important;height:var(--h)!important}</style><body>options<script src=o.js defer></script>",
            );
            put("o.js", "document.documentElement.style.cssText='--w:100%;--h:100%'");
            std::fs::create_dir_all(dir.join("_metadata")).unwrap();
            put("_metadata/verified_contents.json", "[]");
            // A package as the store has them.
            let key = b"a key for this test";
            let id: String = util::sha256(key)[..32].chars().map(|c| (b'a' + c.to_digit(16).unwrap() as u8) as char).collect();
            let pack = || {
                let zip = util::data_dir().join("try.zip");
                let tar = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/tar.exe");
                assert!(std::process::Command::new(tar).arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&dir).arg(".").status().unwrap().success());
                let head = [&[0x12, key.len() as u8 + 2, 0x0a, key.len() as u8][..], key].concat();
                [&b"Cr24\x03\0\0\0"[..], &[head.len() as u8, 0, 0, 0], &head, &std::fs::read(&zip).unwrap()].concat()
            };
            let crx = pack();
            let ask = || {
                let f = extras::unpack(&id, &crx).expect("a good package");
                with(|w| w.sure(Sure::Add(f))).unwrap();
            };
            let known = || with(|w| w.extras.borrow().get(&id).map(|e| e.on())).flatten();
            // No is no.
            ask();
            picture(h, "ext-ask.png");
            click(h, Do::Sure(false));
            assert!(known().is_none() && extras::all().is_empty());
            ask();
            click(h, Do::Sure(true));
            until("it is taken in", || known() == Some(true) && with(|w| w.extras.borrow().list[0].it.is_some()).unwrap());
            act(h, Do::Reload);
            until("its script", || js("document.documentElement.dataset.ext") == "\"here\"");
            click(h, Do::Menu(Kind::Extras));
            picture(h, "ext-list.png");
            click(h, Do::Extra(id.clone()));
            until("its small page", || with(|w| w.card.as_ref().is_some_and(|c| c.asked > 2)).unwrap());
            assert_eq!(with(|w| w.card.as_ref().unwrap().size), Some((316.0, 216.0)), "its body and the margin around it");
            picture(h, "ext-card.png");
            let front = with(|w| w.page()).unwrap().unwrap();
            let in_card = |script: &str| {
                let p = with(|w| w.aimed()).flatten().unwrap().0;
                assert!(!Rc::ptr_eq(&p, &front));
                let got: Rc<RefCell<Option<String>>> = Default::default();
                let to = got.clone();
                p.run(script, move |s| _ = to.replace(Some(s))).unwrap();
                until(script, || got.borrow().is_some());
                got.take().unwrap()
            };
            until("its answers", || in_card("!!(window.out&&out.active)") == "true");
            // It knows the page somebody looks at, and can reach into it.
            println!("{}", in_card("JSON.stringify(out)"));
            assert_eq!(in_card("out.active[0][2]"), format!("\"{at}/\""));
            until("into the page", || in_card("out.exec||''") == "\"One\"");
            // The mouse goes to it, and Escape takes it away.
            let r = with(|w| w.card_place().unwrap().scale(w.k)).unwrap();
            mouse(h, WM_LBUTTONDOWN, WM_LBUTTONUP, (r.x + 50.0, r.y + 60.0));
            until("a click in it", || in_card("window.hit||''") == "\"50 60\"");
            in_card("dispatchEvent(new KeyboardEvent('keydown',{key:'Escape'}));1");
            until("it is gone", || with(|w| w.card.is_none() && w.list.is_none()).unwrap());
            // It may open a tab, and goes away with that.
            click(h, Do::Menu(Kind::Extras));
            click(h, Do::Extra(id.clone()));
            until("it is there again", || with(|w| w.card.as_ref().is_some_and(|c| c.asked > 2)).unwrap());
            let tabs = with(|w| w.tabs.len()).unwrap();
            in_card(&format!("chrome.tabs.create({{url:'{at}/'}});1"));
            until("a tab of its own", || with(|w| w.card.is_none() && w.tabs.len() == tabs + 1 && w.tabs[w.on].page.is_some() && !w.tabs[w.on].loading).unwrap());
            // A newer one takes its place without a question, unless it may more.
            let version = || with(|w| w.extras.borrow().get(&id).map(|e| (e.found.m.version.clone(), e.it.is_some()))).flatten();
            let newer = |v: &str, more: &str| {
                let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
                put("manifest.json", &text.replace("\"1.0\"", &format!("\"{v}\"")).replace("\"storage\"", &format!("{more}\"storage\"")));
                let f = extras::unpack(&id, &pack()).unwrap();
                put("manifest.json", &text);
                heard(h, News::Got(Got::Newer(vec![f])));
            };
            newer("1.1", "");
            until("the newer one", || version() == Some(("1.1".into(), true)));
            let folders = || std::fs::read_dir(util::data_dir().join("extensions").join(&id)).unwrap().count();
            assert_eq!(folders(), 1);
            newer("1.2", "\"clipboardRead\",");
            assert_eq!(version().unwrap().0, "1.1");
            act(h, Do::Renew(id.clone()));
            click(h, Do::Sure(true));
            until("the one with more rights", || version() == Some(("1.2".into(), true)));
            // The engine has lost it, as when the folder has moved: it is given back.
            let gone = Rc::new(Cell::new(false));
            let (it, to) = (with(|w| w.extras.borrow().get(&id).unwrap().it.clone()).unwrap().unwrap(), gone.clone());
            it.remove(move || to.set(true)).unwrap();
            until("the engine has lost it", || gone.get());
            with(|w| w.extras.borrow_mut().told = false);
            count_extras();
            until("it is given back", || with(|w| w.extras.borrow().told) == Some(true) && version() == Some(("1.2".into(), true)));
            // The size it asked for first counts.
            open_card(h, &id);
            with(|w| w.card.as_mut().unwrap().url = format!("chrome-extension://{id}/opt.html"));
            until("the size it asked for", || with(|w| w.card.as_ref().is_some_and(|c| c.asked > 4)).unwrap());
            assert_eq!(with(|w| w.card.as_ref().unwrap().size), Some((600.0, 430.0)));
            with(|w| w.list = None);
            settle(h);
            // Beside the address it opens with one click, and the next one closes it.
            let pinned = || with(|w| w.spots.iter().filter(|s| s.act == Do::Extra(id.clone())).count()).unwrap();
            click(h, Do::Menu(Kind::Extras));
            click(h, Do::Pin(id.clone(), true));
            picture(h, "ext-pin.png");
            click(h, Do::Menu(Kind::Extras));
            paint();
            assert_eq!((pinned(), with(|w| w.book.borrow().pins.clone()).unwrap()), (1, vec![id.clone()]));
            click(h, Do::Extra(id.clone()));
            until("open from there", || with(|w| w.card.as_ref().is_some_and(|c| c.asked > 2)).unwrap());
            picture(h, "ext-pinned.png");
            click(h, Do::Extra(id.clone()));
            until("closed from there", || with(|w| w.card.is_none() && w.list.is_none()).unwrap());
            // One that is off has no button.
            act(h, Do::Switch(id.clone(), false));
            until("off", || known() == Some(false));
            paint();
            assert_eq!(pinned(), 0);
            act(h, Do::Switch(id.clone(), true));
            until("on again", || known() == Some(true));
            // Off, on, and away.
            act(h, Do::Switch(id.clone(), false));
            until("it is off", || known() == Some(false));
            act(h, Do::Switch(id.clone(), true));
            until("it is on", || known() == Some(true));
            click(h, Do::Menu(Kind::Extras));
            click(h, Do::Drop(id.clone()));
            picture(h, "ext-drop.png");
            click(h, Do::Sure(true));
            until("it is away", || known().is_none());
            assert!(extras::all().is_empty() && with(|w| w.book.borrow().pins.is_empty()).unwrap());
            with(|w| w.tabs[w.on].url = "https://chromewebstore.google.com/detail/x/eimadpbcbfnmbkopoojfekhnkhdbieeh".into());
            picture(h, "ext-store.png");
            leave(h);
        });
    }

    #[test]
    #[ignore]
    fn tabs_can_be_moved() {
        hidden(|| {
            let at = serve();
            let h = open_window(Some(at.clone()), false).unwrap();
            let show = |h| _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
            show(h);
            until("the first page", || title() == "One" && with(|w| !w.tabs[0].loading).unwrap());
            js("window.kept=7;1");
            open_tab(h, &format!("{at}/two"));
            until("the second page", || title() == "Two");
            let names = || with(|w| w.tabs.iter().map(|t| t.title.clone()).collect::<Vec<_>>()).unwrap();
            let drag = |m: u32, x: f32, y: f32| unsafe { SendMessageW(h, m, Some(WPARAM(1)), Some(LPARAM(((y as i32 as u16 as isize) << 16) | x as i32 as u16 as isize))) };
            // Along the row.
            paint();
            let one = with(|w| w.tabs[0].id).unwrap();
            drag(WM_LBUTTONDOWN, 60.0, 20.0);
            drag(WM_MOUSEMOVE, 90.0, 20.0);
            assert!(with(|w| w.on == 0 && matches!(w.press, Press::Drag(..))).unwrap());
            drag(WM_MOUSEMOVE, 240.0, 22.0);
            picture(h, "web-drag.png");
            assert_eq!(names(), ["Two", "One"]);
            drag(WM_LBUTTONUP, 240.0, 22.0);
            assert!(with(|w| w.on == 1 && w.press == Press::None).unwrap());
            press(h, VK_1, true);
            assert!(key(h, VK_NEXT, true, true, false));
            assert_eq!(names(), ["One", "Two"]);
            // Out of it: a window of its own, and the page does not even notice.
            paint();
            drag(WM_LBUTTONDOWN, 60.0, 20.0);
            drag(WM_MOUSEMOVE, 90.0, 20.0);
            drag(WM_MOUSEMOVE, 100.0, 300.0);
            assert_eq!(names(), ["Two"]);
            let new = other(h).expect("another window");
            show(new);
            NOW.set(util::id(new));
            assert!(with(|w| w.tabs.len() == 1 && w.tabs[0].id == one && !w.tabs[0].loading).unwrap());
            assert_eq!(js("window.kept"), "7");
            mouse(new, WM_LBUTTONDOWN, WM_LBUTTONUP, (200.0, HEAD + 90.0));
            until("a click there", || title() == "clicked 200 90");
            picture(new, "web-torn.png");
            // Windows moves it, and comes back.
            unsafe {
                PostMessageW(Some(new), WM_LBUTTONUP, WPARAM(0), LPARAM(0)).unwrap();
                SendMessageW(new, WM_NCLBUTTONDOWN, Some(WPARAM(HTCAPTION as usize)), Some(LPARAM(0)));
            }
            // All tabs are written down.
            keep(new);
            let b: Book = store::load(&crate::app::file("browser.json"));
            assert_eq!((b.tabs.len(), b.on), (2, 0));
            // A bookmark is known in both.
            press(new, VK_D, true);
            assert_eq!(inside(h, || with(|w| w.book.borrow().marks.len())), Some(1));
            // Back into the row of the other one.
            let mut p = POINT { x: 300, y: 20 };
            unsafe {
                let _ = SetWindowPos(new, Some(HWND_TOP), 700, 500, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                let _ = ClientToScreen(h, &mut p);
            }
            inside(h, paint);
            assert!(aim(new, p).is_some_and(|a| a == (h, 1)), "{:?}", aim(new, p));
            assert_eq!(aim(new, POINT { y: p.y + 200, ..p }), None);
            dock(new, Some(p));
            assert!(unsafe { !IsWindow(Some(new)).as_bool() });
            NOW.set(util::id(h));
            assert!(with(|w| w.on == 1 && w.tabs.len() == 2 && w.tabs[1].id == one).unwrap());
            assert_eq!(js("window.kept"), "7");
            picture(h, "web-docked.png");
            // A window that is closed while there is another: its tabs can be called back.
            let new = another(h).unwrap();
            NOW.set(util::id(new));
            go(new, &format!("{at}/two"));
            until("a page in it", || title() == "Two");
            leave(new);
            assert!(unsafe { !IsWindow(Some(new)).as_bool() });
            NOW.set(util::id(h));
            assert_eq!(with(|w| (w.tabs.len(), w.gone.borrow().len())), Some((2, 1)));
            // The notch lies over the row, and the tabs make room.
            crate::win::register().unwrap();
            let mut r = RECT::default();
            let _ = unsafe { ShowWindow(h, SW_SHOWMAXIMIZED) };
            unsafe { GetClientRect(h, &mut r) }.unwrap();
            let st = crate::state::State::new(Default::default(), util::system_look());
            let screen = util::monitors().into_iter().find(|m| m.primary).unwrap();
            let gfx = with(|w| w.gfx.clone()).unwrap();
            let mut bar = crate::overlay::Overlay::new(&gfx, &st, &screen).unwrap();
            bar.refresh(&st, smooth_motion::Motion::default(), &Default::default(), 0).unwrap();
            pump();
            let (a, b) = with(|w| w.gap).flatten().expect("a gap for the notch");
            let mid = (r.right / 2) as f32;
            assert!(a < mid - 20.0 && b > mid + 20.0 && b - a < 700.0, "{a} {b}");
            crate::win::notch(bar.show, crate::win::pack(mid as u16 - 150, mid as u16 + 150, 36));
            (0..5).for_each(|_| open_tab(h, "about:blank"));
            pump();
            paint();
            let under = || with(|w| w.spots.iter().filter(|s| s.r.y < TABS && s.r.x < mid + 150.0 && s.r.right() > mid - 150.0).count());
            assert_eq!(under(), Some(0));
            picture(h, "web-notch.png");
            // On the left half of the screen it would hide the signs of the window.
            unsafe {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(h, None, 0, 0, mid as i32, 700, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            pump();
            paint();
            assert_eq!(under(), Some(0));
            picture(h, "web-half.png");
            crate::win::notch(bar.show, 0);
            pump();
            assert_eq!(with(|w| w.gap), Some(None));
            leave(h);
            assert!(unsafe { !IsWindow(Some(h)).as_bool() });
        });
    }

    /// Needs WebView2, as every Windows 11 has it.
    #[test]
    #[ignore]
    fn pages_are_shown() {
        hidden(|| {
            let at = serve();
            let h = open_window(Some(at.clone()), false).unwrap();
            let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
            until("the first page", || title() == "One" && with(|w| !w.tabs[0].loading).unwrap());
            picture(h, "web-1.png");
            until("its icon", || with(|w| w.tabs[0].icon.is_some()).unwrap());
            // Advertising never gets on its way.
            until("an advert left out", || js("window.ad||''") == "\"gone\"");
            assert!(with(|w| w.page().unwrap().blocked()).unwrap() > 0);
            // The mouse gets where it points, and the pointer is the one of the page.
            mouse(h, WM_LBUTTONDOWN, WM_LBUTTONUP, (200.0, HEAD + 90.0));
            until("a click", || title().starts_with("clicked"));
            assert_eq!(title(), "clicked 200 90");
            // A list lies on the page, and gets the clicks there.
            click(h, Do::Menu(Kind::Menu));
            picture(h, "web-2.png");
            click(h, Do::Menu(Kind::Visits));
            assert!(with(|w| w.list.as_ref().unwrap().rows.len()).unwrap() == 1);
            unsafe { SendMessageW(h, WM_KEYDOWN, Some(WPARAM(VK_ESCAPE.0 as usize)), None) };
            assert!(with(|w| w.list.is_none()).unwrap());
            // A link that wants a window gets a tab.
            mouse(h, WM_LBUTTONDOWN, WM_LBUTTONUP, (200.0, HEAD + 20.0));
            until("another tab", || title() == "Two");
            assert!(with(|w| w.tabs.len() == 2 && w.on == 1).unwrap());
            picture(h, "web-3.png");
            click(h, Do::CloseTab(1));
            assert!(with(|w| w.tabs.len() == 1 && w.on == 0).unwrap());
            // One that opens by itself gets nothing.
            go(h, &format!("{at}/pop"));
            until("a word about it", || with(|w| w.list.as_ref().is_some_and(|l| l.kind == Kind::Note)).unwrap());
            assert!(with(|w| w.tabs.len()).unwrap() == 1);
            go(h, &at);
            until("the first page again", || title() == "One");
            // Questions: no for the place, yes for notifications. Nothing of this computer is switched on.
            js("navigator.geolocation.getCurrentPosition(()=>document.title='yes',e=>document.title='no '+e.code);1");
            until("a question", || with(|w| w.list.as_ref().is_some_and(|l| l.kind == Kind::Ask)).unwrap());
            picture(h, "web-4.png");
            let id = with(|w| w.asks[0].0).unwrap();
            click(h, Do::Answer(id, false));
            until("a no", || title() == "no 1");
            // With a notch the question is asked there, and the answer comes back.
            let (desk, done) = (unsafe { GetThreadDesktop(windows::Win32::System::Threading::GetCurrentThreadId()) }.unwrap().0 as isize, Arc::new(AtomicBool::new(false)));
            let over = done.clone();
            let notch = std::thread::spawn(move || {
                unsafe { SetThreadDesktop(HDESK(desk as _)) }.unwrap();
                crate::win::register().unwrap();
                crate::win::host().unwrap();
                crate::win::asks(true);
                let mut heard: Vec<Report> = vec![];
                while !over.load(Relaxed) {
                    pump();
                    while let Some(e) = crate::win::next() {
                        if let crate::win::Ev::Web(r) = e {
                            if let Some(q) = &r.ask {
                                crate::win::order(r.window, Order::Allow, q.id);
                            }
                            heard.push(*r);
                        }
                    }
                }
                heard
            });
            std::thread::sleep(Duration::from_millis(300));
            js("Notification.requestPermission().then(r=>document.title=r);1");
            until("a yes", || title() == "granted");
            assert!(with(|w| w.notch && w.list.is_none()).unwrap());
            // A download is followed, and goes on without its tab.
            let to = std::env::temp_dir().join(format!("lasur-web-{}", std::process::id()));
            with(|w| w.page().unwrap().downloads_to(&to.to_string_lossy()));
            js("location='/file';1");
            until("a download", || with(|w| w.loads().first().is_some_and(|l| l.got > 0)).unwrap());
            click(h, Do::Menu(Kind::Loads));
            picture(h, "web-5.png");
            let path = with(|w| w.loads()[0].path.clone()).unwrap();
            assert!(path.contains("lasur-test"), "{path}");
            open_tab(h, &format!("{at}/two"));
            close_tab(h, 0);
            assert!(with(|w| w.rest.len()).unwrap() == 1);
            until("the whole file", || with(|w| w.loads()[0].stage != Stage::Going).unwrap());
            let l = with(|w| w.loads()[0].clone()).unwrap();
            tell(h);
            done.store(true, Relaxed);
            let heard = notch.join().unwrap();
            assert!(heard.iter().any(|r| r.ask.is_some()) && heard.iter().any(|r| r.loads.iter().any(|l| l.stage == Stage::Going)));
            assert_eq!(heard.last().unwrap().loads[0].stage, Stage::Done);
            assert_eq!((l.stage, l.got, std::fs::metadata(&path).map(|m| m.len()).ok()), (Stage::Done, 400000, Some(400000)));
            std::fs::remove_file(&path).unwrap();
            until("nothing left behind", || with(|w| w.rest.is_empty()).unwrap());
            // Typing: what was visited is offered, and the arrow and Enter take it.
            open_tab(h, "");
            picture(h, "web-6.png");
            let type_in = |keys: &[(u32, u16)]| {
                let e = hwnd(with(|w| w.typing).flatten().expect("a box"));
                for (m, k) in keys {
                    unsafe { SendMessageW(e, *m, Some(WPARAM(*k as usize)), None) };
                    (0..5).for_each(|_| pump());
                }
            };
            type_in(&[(WM_CHAR, b't' as u16), (WM_CHAR, b'w' as u16)]);
            until("a suggestion", || with(|w| w.list.as_ref().is_some_and(|l| l.kind == Kind::Guess)).unwrap());
            picture(h, "web-7.png");
            type_in(&[(WM_KEYDOWN, VK_DOWN.0), (WM_KEYDOWN, VK_RETURN.0)]);
            until("what was offered", || title() == "Two" && with(|w| w.list.is_none() && w.typing.is_none() && w.tabs.len() == 2).unwrap());
            press(h, VK_D, true);
            assert!(with(|w| w.book.borrow().marks.len()).unwrap() == 1);
            close_tab(h, 1);
            // Everything is there again next time.
            until("the second page", || title() == "Two");
            keep(h);
            leave(h);
            close(h);
            let h = open_window(None, false).unwrap();
            until("the tab of last time", || title() == "Two" && with(|w| w.page().is_some()).unwrap());
            assert!(with(|w| w.tabs.len() == 1 && w.book.borrow().visits.len() == 3).unwrap(), "{:?}", with(|w| w.book.clone()));
            leave(h);
            close(h);
        });
    }

    /// On its own, because the engine only tells of a sound that it really makes. It is far too quiet to be heard.
    #[test]
    #[ignore]
    fn music_is_heard_of() {
        std::env::set_var("SMOOTH_HEAR", "1");
        hidden(|| {
            let h = open_window(Some(serve()), false).unwrap();
            let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
            until("the first page", || title() == "One" && with(|w| !w.tabs[0].loading).unwrap());
            // Windows hears of music, and a click in the notch leads back to its page.
            js("const n=8000*20,b=new DataView(new ArrayBuffer(44+n)),s=(o,t)=>[...t].forEach((c,i)=>b.setUint8(o+i,c.charCodeAt(0)));s(0,'RIFF');b.setUint32(4,36+n,true);s(8,'WAVEfmt ');b.setUint32(16,16,true);b.setUint16(20,1,true);b.setUint16(22,1,true);b.setUint32(24,8000,true);b.setUint32(28,8000,true);b.setUint16(32,1,true);b.setUint16(34,8,true);s(36,'data');b.setUint32(40,n,true);for(let i=0;i<n;i++)b.setUint8(44+i,128+40*Math.sin(i/3));window.a=new Audio(URL.createObjectURL(new Blob([b],{type:'audio/wav'})));onclick=()=>{navigator.mediaSession.metadata=new MediaMetadata({title:'lasur-tone'});a.volume=.004;a.play()};1");
            mouse(h, WM_LBUTTONDOWN, WM_LBUTTONUP, (200.0, HEAD + 90.0));
            until("a sound", || with(|w| w.report().sound.is_some()).unwrap());
            let mut from = String::new();
            until("Windows hearing of it", || {
                use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;
                let all = Manager::RequestAsync().unwrap().join().unwrap().GetSessions().unwrap();
                let mine = all.into_iter().find(|s| s.TryGetMediaPropertiesAsync().and_then(|m| m.join()).and_then(|m| m.Title()).is_ok_and(|t| t == "lasur-tone"));
                from = mine.and_then(|s| s.SourceAppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
                !from.is_empty()
            });
            println!("plays as {from:?}");
            open_tab(h, "");
            unsafe { SendMessageW(h, ORDER, Some(WPARAM(Order::Show as usize)), None) };
            assert_eq!(with(|w| w.on), Some(0));
            close_tab(h, 1);
            js("a.pause();a=null;1");
            leave(h);
            close(h);
        });
    }

    /// Looks at real pages, and only looks: whether they come, and whether films with copy protection could be shown.
    #[test]
    #[ignore]
    fn the_world_is_out_there() {
        hidden(|| {
            let h = open_window(Some("https://accounts.google.com/".into()), true).unwrap();
            let _ = unsafe { ShowWindow(h, SW_SHOWNOACTIVATE) };
            until("a page", || with(|w| w.page().is_some() && !w.tabs[0].loading && !w.tabs[0].title.is_empty()).unwrap());
            println!("google: {} {}", js("location.host+location.pathname"), js("document.querySelectorAll('input[type=email]').length+' '+navigator.userAgent"));
            picture(h, "web-google.png");
            js("window.drm='';for(const k of ['com.widevine.alpha','com.microsoft.playready.recommendation'])navigator.requestMediaKeySystemAccess(k,[{initDataTypes:['cenc'],videoCapabilities:[{contentType:'video/mp4;codecs=\"avc1.42E01E\"'}]}]).then(()=>drm+=k+' yes ',e=>drm+=k+' '+e.name+' ');1");
            until("an answer about films", || js("drm").matches("com.").count() == 2);
            println!("films: {}", js("drm"));
            // A video that is drawn by the page itself, and has no sound.
            js("const c=document.body.appendChild(document.createElement('canvas')),x=c.getContext('2d'),v=document.body.appendChild(document.createElement('video'));setInterval(()=>{x.fillStyle='hsl('+Date.now()/9%360+',80%,50%)';x.fillRect(0,0,300,150)},30);v.muted=true;v.srcObject=c.captureStream(30);v.play();1");
            until("a video", || js("v.readyState>1") == "true");
            act(h, Do::Small);
            let since = Instant::now();
            until("a small window", || js("!!document.pictureInPictureElement") == "true" || since.elapsed() > Duration::from_secs(4));
            println!("small window: {} {:?}", js("!!document.pictureInPictureElement"), with(|w| w.list.as_ref().map(|l| l.head.clone())));
            act(h, Do::Small);
            go(h, "https://www.heise.de/");
            let since = Instant::now();
            until("news", || title().contains("heise") && with(|w| !w.tabs[0].loading).unwrap() || since.elapsed() > Duration::from_secs(12));
            println!("heise: {} blocked {:?} after {:?}", title(), with(|w| w.page().map(|p| p.blocked())), since.elapsed());
            picture(h, "web-heise.png");
            assert!(with(|w| w.book.borrow().visits.is_empty()).unwrap());
            leave(h);
            close(h);
        });
    }
}
