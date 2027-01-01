//! What a window with files knows and does, without the window: tabs, what is chosen, the tree beside them, and what is
//! still being fetched. Everything that may take long happens on other threads, whose news arrive in `hear`.
use smooth_compose::{Bitmap, Gfx};
use smooth_core::color::{Color, Palette};
use smooth_core::files::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::fileops::{self, Done, Job};
use smooth_platform::folder::{self, Entry, Id};
use smooth_platform::image::Pixels;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

/// Which picture: that of a kind of file, or of this one as it was then.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Kind(String, u32),
    One(Id, u64, u32),
}
pub enum News {
    /// Where a tab is: its name, the way there, and what to remember its view by.
    Place(u64, String, Vec<(Id, String)>, String),
    Found(u64, Vec<Entry>),
    End(u64, Option<String>),
    Picture(Key, Option<Pixels>),
    Roots(Vec<Entry>),
    Below(Id, Vec<Entry>),
    Told(Id, Vec<(String, String)>),
    /// What is inside of files, for the columns that show it.
    Inside(u64, Vec<(Id, [String; 4])>),
    /// Somebody typed an address, and this is where it leads.
    Go(Id),
    Oops(String),
    /// The colour of the wallpaper.
    Wall(Color),
    /// What was done, and whether that was taking something back or doing it once more.
    Did(Result<Done, String>, Turn),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Turn {
    New,
    Undo,
    Redo,
}
/// Brings news to the window and wakes it.
#[derive(Clone)]
pub struct Post {
    to: Sender<News>,
    window: isize,
}
impl Post {
    pub fn send(&self, n: News) {
        if self.to.send(n).is_ok() {
            super::wake(self.window);
        }
    }
}
/// Work on a thread of its own on which the shell can be used.
fn aside(f: impl FnOnce() + Send + 'static) {
    std::thread::spawn(move || {
        let ole = unsafe { OleInitialize(None) };
        f();
        if ole.is_ok() {
            unsafe { OleUninitialize() };
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pop {
    Sort,
    View,
    More,
    Columns,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Minimize,
    Maximize,
    Close,
    Back,
    Forward,
    Up,
    Reload,
    Crumb(usize),
    Address,
    Search,
    EndSearch,
    NewFolder,
    /// In the bin: what is chosen goes back, or everything goes.
    Restore,
    Empty,
    Cut,
    Copy,
    Paste,
    Rename,
    Delete,
    Pop(Pop),
    Sort(Sort),
    Down,
    Group,
    /// Show a column or not, make one or all as wide as what is in them, or begin anew.
    Column(Sort),
    Fit(Option<usize>),
    Standard,
    /// Every folder is to look like this one.
    Everywhere,
    Mode(Mode),
    Hidden,
    Endings,
    Info,
    All,
    Invert,
    Undo,
    Redo,
    Properties,
    CopyPath,
    Terminal,
    NewWindow,
    Node(usize),
    Fold(usize),
}
pub struct Spot {
    pub r: Rect,
    pub act: Do,
    pub name: String,
    pub on: Option<bool>,
}

/// An id also tells how large and how old a file is, so the same file has another one after a change. Its path is the same.
#[derive(Clone)]
struct Wanted(Id, Option<String>);
impl Wanted {
    fn new(id: Id) -> Wanted {
        let path = id.path();
        Wanted(id, path)
    }
    fn is(&self, e: &Entry) -> bool {
        self.0 == e.id || self.1.is_some() && self.1 == e.path
    }
}

pub struct Tab {
    pub at: Id,
    pub name: String,
    pub crumbs: Vec<(Id, String)>,
    pub key: String,
    back: Vec<Id>,
    forward: Vec<Id>,
    pub all: Vec<Entry>,
    /// Which of them come one after the other, and the name and size of each group.
    pub order: Vec<usize>,
    pub groups: Vec<(String, usize)>,
    pub chosen: HashSet<Id>,
    pub focus: Option<Id>,
    /// Where a choice with Shift begins.
    pub anchor: Option<Id>,
    pub scroll: f32,
    pub to: f32,
    /// How far the columns are moved to the left.
    pub side: f32,
    pub words: String,
    pub view: View,
    pub loading: bool,
    pub failed: Option<String>,
    inside: HashMap<Id, [String; 4]>,
    /// The reading it was last looked into files for.
    looked: u64,
    /// Which reading of the folder counts.
    turn: u64,
    live: Arc<AtomicU64>,
    /// Read again, but not whole yet.
    again: Option<Vec<Entry>>,
    /// To be chosen as soon as they are there; `ask` for a name then.
    want: Vec<Wanted>,
    ask: bool,
}
impl Tab {
    pub fn shown(&self, i: usize) -> Option<&Entry> {
        self.all.get(*self.order.get(i)?)
    }
    pub fn place(&self, id: &Id) -> Option<usize> {
        self.order.iter().position(|n| self.all[*n].id == *id)
    }
    pub fn chosen(&self) -> Vec<Entry> {
        if self.chosen.is_empty() {
            return vec![];
        }
        self.order.iter().map(|n| &self.all[*n]).filter(|e| self.chosen.contains(&e.id)).cloned().collect()
    }
    pub fn can(&self, d: Do) -> bool {
        match d {
            Do::Back => !self.back.is_empty(),
            Do::Forward => !self.forward.is_empty(),
            Do::Up => self.at.parent().is_some(),
            Do::Cut | Do::Copy | Do::Delete | Do::CopyPath | Do::Restore => !self.chosen.is_empty(),
            Do::Rename => !self.chosen.is_empty(),
            Do::Pop(Pop::Columns) => self.view.mode == Mode::Details,
            // Without its name there would be no file.
            Do::Column(Sort::Name) => false,
            _ => true,
        }
    }
    /// What a column says about a file.
    pub fn value(&self, e: &Entry, s: Sort) -> String {
        match s {
            Sort::Name => e.name.clone(),
            Sort::Date => folder::date_text(e.date),
            Sort::Created => folder::date_text(e.created),
            Sort::Kind => e.kind.clone(),
            Sort::Ending => ending(e),
            Sort::Size => e.size.map(folder::size_text).or(e.space.map(|x| folder::size_text(x.1))).unwrap_or_default(),
            Sort::From => e.from.clone(),
            s => s.inside().and_then(|i| self.inside.get(&e.id).map(|t| t[i].clone())).unwrap_or_default(),
        }
    }
    pub fn shows_from(&self) -> bool {
        self.all.first().is_some_and(|e| !e.from.is_empty())
    }
    /// What its view is remembered by. Whatever is found has one of its own, wherever it was looked for.
    fn view_key(&self) -> String {
        if self.words.is_empty() {
            self.key.clone()
        } else {
            "search:".into()
        }
    }
    /// In the right order, and in groups.
    pub fn arrange(&mut self) {
        let v = &self.view;
        let today = smooth_core::date::Date::from_days(smooth_platform::util::local_now().div_euclid(86400));
        let groups: Vec<(u32, String)> = self.all.iter().map(|e| if v.group { group(e, v.sort, today, self.value(e, v.sort)) } else { Default::default() }).collect();
        let mut o: Vec<usize> = (0..self.all.len()).collect();
        let found: Vec<String> = if v.sort.inside().is_some() { self.all.iter().map(|e| self.value(e, v.sort)).collect() } else { vec![] };
        let plain = |e: &Entry| if e.space.is_some() { 0 } else { 1 + (!e.folder || e.archive) as u8 };
        o.sort_by(|a, b| {
            let (x, y) = (&self.all[*a], &self.all[*b]);
            let by = match v.sort {
                Sort::Name => std::cmp::Ordering::Equal,
                Sort::Date => x.date.cmp(&y.date),
                Sort::Kind => folder::compare(&x.kind, &y.kind),
                Sort::Size => x.size.or(x.space.map(|s| s.1)).cmp(&y.size.or(y.space.map(|s| s.1))),
                Sort::From => folder::compare(&x.from, &y.from),
                Sort::Created => x.created.cmp(&y.created),
                Sort::Ending => folder::compare(&ending(x), &ending(y)),
                _ => folder::compare(&found[*a], &found[*b]),
            };
            // Drives go by their letter and not by their name.
            let drive = |e: &Entry| e.space.and(e.path.clone()).unwrap_or_default();
            let by = by.then_with(|| folder::compare(&drive(x), &drive(y))).then_with(|| folder::compare(&x.name, &y.name));
            let far = groups[*a].0.cmp(&groups[*b].0).then_with(|| folder::compare(&groups[*a].1, &groups[*b].1));
            let far = if v.down { far.reverse() } else { far };
            far.then_with(|| plain(x).cmp(&plain(y))).then_with(|| if v.down { by.reverse() } else { by })
        });
        self.groups.clear();
        for i in &o {
            match self.groups.last_mut() {
                Some((name, n)) if *name == groups[*i].1 => *n += 1,
                _ => self.groups.push((groups[*i].1.clone(), 1)),
            }
        }
        self.order = o;
    }
}
fn ending(e: &Entry) -> String {
    let p = std::path::Path::new(e.path.as_ref().unwrap_or(&e.name)).extension().filter(|_| !e.folder || e.archive);
    p.map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default()
}
/// The group something is in, and its place among the others.
fn group(e: &Entry, by: Sort, today: smooth_core::date::Date, value: String) -> (u32, String) {
    match by {
        Sort::Name => (0, e.name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()),
        Sort::Size => match e.size {
            None => (0, tr("Folder").into()),
            Some(0) => (1, folder::size_text(0)),
            Some(n) => {
                const STEPS: [u64; 4] = [100 << 10, 10 << 20, 1 << 30, 10 << 30];
                let i = STEPS.iter().position(|s| n <= *s).unwrap_or(STEPS.len());
                (i as u32 + 2, STEPS.get(i).map_or_else(|| format!("> {}", folder::size_text(STEPS[3])), |s| format!("≤ {}", folder::size_text(*s))))
            }
        },
        Sort::Date | Sort::Created => {
            let date = if by == Sort::Date { e.date } else { e.created };
            let days = today.days() - smooth_platform::util::to_local((date / 10_000_000) as i64 - 11_644_473_600).div_euclid(86400);
            match days {
                _ if date == 0 => (0, "–".into()),
                ..=0 => (5, tr("Today").into()),
                1 => (4, tr("Yesterday").into()),
                2..=7 => (3, tr("Last 7 days").into()),
                8..=30 => (2, tr("Last 30 days").into()),
                _ => (1, tr("Earlier").into()),
            }
        }
        _ if value.is_empty() => (0, "–".into()),
        _ => (1, value),
    }
}

pub struct Node {
    pub e: Entry,
    pub depth: usize,
    pub open: bool,
}
/// Pictures wait here for whoever draws them. The last one asked for comes first: that is the one on screen.
type Queue = Arc<(Mutex<Vec<(Key, Entry, u32)>>, Condvar)>;

pub struct Pane {
    pub tabs: Vec<Tab>,
    pub on: usize,
    pub tree: Vec<Node>,
    pub tree_scroll: f32,
    pub prefs: Prefs,
    pub pal: Palette,
    pub gfx: Rc<Gfx>,
    /// Of the window, in units of the interface, and how many pixels one has.
    pub size: (f32, f32),
    pub k: f32,
    pub maximized: bool,
    pub shows: (bool, bool),
    pub spots: Vec<Spot>,
    pub pop: Option<(Pop, Rect)>,
    pub over: (f32, f32),
    /// The frame being drawn around files, in the list.
    pub band: Option<Rect>,
    pub target: Option<Id>,
    /// A column on its way to another place, and where the pointer is.
    pub lifted: Option<(usize, f32)>,
    /// On the way somewhere else.
    pub dragged: HashSet<Id>,
    /// The place around the files that has the keyboard.
    pub ring: Option<usize>,
    pub wall: Color,
    pub cut: HashSet<Id>,
    pub told: Option<(Id, Vec<(String, String)>)>,
    undo: Vec<Done>,
    redo: Vec<Done>,
    pub oops: Option<(String, Instant)>,
    pictures: HashMap<Key, Option<Rc<Bitmap>>>,
    queue: Queue,
    post: Post,
    news: Receiver<News>,
    turns: u64,
}

pub const TABS: f32 = 44.0;
const NAV: f32 = 44.0;
const TOOLS: f32 = 42.0;
const STATUS: f32 = 30.0;
const SIDE: f32 = 216.0;
const INFO: f32 = 264.0;
pub const NODE: f32 = 30.0;
/// The names of the columns above the details.
pub const COLUMNS: f32 = 30.0;
pub struct Areas {
    pub tabs: Rect,
    pub nav: Rect,
    pub tools: Rect,
    pub side: Rect,
    /// The sheet the files lie on, and the part of it that scrolls.
    pub sheet: Rect,
    pub list: Rect,
    pub info: Option<Rect>,
    pub status: Rect,
}

impl Pane {
    pub fn new(gfx: Rc<Gfx>, pal: Palette, prefs: Prefs, window: isize, at: Vec<Id>) -> Pane {
        let (to, news) = channel();
        let post = Post { to, window };
        let queue: Queue = Default::default();
        for _ in 0..3 {
            let (queue, post) = (Arc::downgrade(&queue), post.clone());
            aside(move || {
                while let Some(q) = queue.upgrade() {
                    let mut v = q.0.lock().unwrap();
                    if v.is_empty() {
                        // Looks up now and then whether the window is still there.
                        v = q.1.wait_timeout(v, std::time::Duration::from_secs(2)).unwrap().0;
                    }
                    let next = v.pop();
                    drop(v);
                    if let Some((key, e, px)) = next {
                        post.send(News::Picture(key, folder::picture(&e, px)));
                    }
                }
            });
        }
        let p = post.clone();
        aside(move || {
            let roots = [folder::HOME, folder::PC, folder::NETWORK, &format!("shell:{}", smooth_platform::desk::BIN)].map(|n| Id::parse(n).ok().and_then(|i| folder::look(&i).ok()));
            p.send(News::Roots(roots.into_iter().flatten().collect()));
        });
        let p = post.clone();
        aside(move || {
            let small = smooth_platform::wallpaper::pixels(&smooth_platform::wallpaper::current(0, 0), 320, 180);
            if let Some(c) = smooth_core::color::accent(&small.rgba()) {
                p.send(News::Wall(c));
            }
        });
        let mut me = Pane {
            tabs: vec![],
            on: 0,
            tree: vec![],
            tree_scroll: 0.0,
            prefs,
            pal,
            gfx,
            size: (1100.0, 700.0),
            k: 1.0,
            maximized: false,
            shows: folder::shows(),
            spots: vec![],
            pop: None,
            over: (-1.0, -1.0),
            band: None,
            target: None,
            lifted: None,
            dragged: Default::default(),
            ring: None,
            wall: pal.accent,
            cut: Default::default(),
            told: None,
            undo: vec![],
            redo: vec![],
            oops: None,
            pictures: Default::default(),
            queue,
            post,
            news,
            turns: 0,
        };
        at.into_iter().for_each(|i| me.add_tab(i));
        me.on = 0;
        me
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.on]
    }
    pub fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.on]
    }
    pub fn areas(&self) -> Areas {
        let mut a = rect(0.0, 0.0, self.size.0, self.size.1);
        let (tabs, nav, tools) = (a.cut_top(TABS), a.cut_top(NAV), a.cut_top(TOOLS));
        let status = a.cut_bottom(STATUS);
        // A narrow window has no room for what stands beside the files.
        let side = a.cut_left(if a.w > 620.0 { SIDE } else { 10.0 });
        let info = (self.prefs.info && a.w > 560.0).then(|| a.cut_right(INFO));
        if info.is_none() {
            a.cut_right(10.0);
        }
        let mut list = a.inset(8.0, 6.0);
        if self.tab().view.mode == Mode::Details {
            list.cut_top(COLUMNS);
        }
        Areas { tabs, nav, tools, side, sheet: a, list, info, status }
    }
    pub fn places(&self) -> Places {
        let t = self.tab();
        places(t.view.mode, &t.groups.iter().map(|g| g.1).collect::<Vec<_>>(), (self.areas().list.w - 8.0).max(1.0))
    }
    /// The file at a point of the window, and that point in the list.
    pub fn at(&self, x: f32, y: f32) -> (Option<usize>, (f32, f32)) {
        let a = self.areas().list;
        let p = (x - a.x, y - a.y + self.tab().scroll);
        let hit = a.contains(x, y).then(|| self.places().files.iter().position(|r| r.contains(p.0, p.1))).flatten();
        (hit, p)
    }
    pub fn node_at(&self, x: f32, y: f32) -> Option<usize> {
        let a = self.areas().side;
        let n = ((y - a.y + self.tree_scroll) / NODE).floor();
        (a.w > 20.0 && a.contains(x, y) && (n as usize) < self.tree.len()).then_some(n as usize)
    }
    pub fn spot_at(&self, x: f32, y: f32) -> Option<&Spot> {
        self.spots.iter().rfind(|s| s.r.contains(x, y))
    }

    // Going somewhere.
    pub fn add_tab(&mut self, at: Id) {
        let view = self.prefs.view.clone();
        self.tabs.push(Tab {
            at,
            name: String::new(),
            crumbs: vec![],
            key: String::new(),
            back: vec![],
            forward: vec![],
            all: vec![],
            order: vec![],
            groups: vec![],
            chosen: Default::default(),
            focus: None,
            anchor: None,
            scroll: 0.0,
            to: 0.0,
            side: 0.0,
            words: String::new(),
            view,
            loading: false,
            failed: None,
            inside: Default::default(),
            looked: 0,
            turn: 0,
            live: Default::default(),
            again: None,
            want: vec![],
            ask: false,
        });
        self.on = self.tabs.len() - 1;
        self.load(self.on, false);
    }
    /// `false` when that was the last one.
    pub fn close_tab(&mut self, n: usize) -> bool {
        if self.tabs.len() < 2 {
            return false;
        }
        self.tabs.remove(n).live.store(u64::MAX, SeqCst);
        if self.on > n || self.on == self.tabs.len() {
            self.on -= 1;
        }
        true
    }
    pub fn go(&mut self, to: Id) {
        let t = self.tab_mut();
        if t.at != to || !t.words.is_empty() {
            let from = std::mem::replace(&mut t.at, to);
            t.back.push(from);
            t.forward.clear();
            self.arrive();
        }
    }
    fn arrive(&mut self) {
        let t = self.tab_mut();
        (t.words, t.scroll, t.to, t.side) = (String::new(), 0.0, 0.0, 0.0);
        t.want.clear();
        self.load(self.on, false);
    }
    /// Go wherever this leads, once that is known.
    pub fn visit(&self, typed: String) {
        let (post, dir) = (self.post.clone(), self.tab().at.path());
        aside(move || match folder::visit(&typed, dir) {
            Ok(Some(to)) => post.send(News::Go(to)),
            Ok(None) => {}
            Err(e) => post.send(News::Oops(format!("{typed}: {}", e.message()))),
        });
    }
    pub fn expects(&mut self, id: Option<Id>) {
        self.tab_mut().want.extend(id.map(Wanted::new));
    }
    pub fn in_bin(&self) -> bool {
        self.tab().key.to_uppercase().contains("645FF040-5081-101B-9F08-00AA002F954E")
    }
    fn walk(&mut self, back: bool) {
        let t = self.tab_mut();
        let (from, to) = if back { (&mut t.back, &mut t.forward) } else { (&mut t.forward, &mut t.back) };
        if let Some(next) = from.pop() {
            let left = std::mem::replace(&mut t.at, next);
            to.push(left.clone());
            self.arrive();
            self.tab_mut().want.push(Wanted::new(left));
        }
    }
    pub fn up(&mut self) {
        if let Some(p) = self.tab().at.parent() {
            let left = self.tab().at.clone();
            self.go(p);
            self.tab_mut().want.push(Wanted::new(left));
        }
    }
    pub fn search(&mut self, words: &str) {
        let t = self.tab_mut();
        if t.words != words {
            (t.words, t.scroll, t.to) = (words.to_string(), 0.0, 0.0);
            self.load(self.on, false);
        }
    }
    /// Read the folder of a tab. `quiet`: what is there stays until the new list is whole.
    pub fn load(&mut self, n: usize, quiet: bool) {
        self.turns += 1;
        let turn = self.turns;
        let hidden = self.shows.0;
        let post = self.post.clone();
        let t = &mut self.tabs[n];
        t.turn = turn;
        t.live.store(turn, SeqCst);
        t.again = quiet.then(Vec::new);
        t.loading = true;
        if !quiet {
            (t.all, t.order, t.groups, t.failed) = Default::default();
            t.chosen.clear();
            t.inside.clear();
            (t.focus, t.anchor) = (None, None);
        }
        let (at, words, live) = (t.at.clone(), t.words.clone(), t.live.clone());
        aside(move || {
            let mut way = vec![];
            let mut next = Some(at.clone());
            while let Some(i) = next {
                next = i.parent();
                way.push((i.clone(), i.name()));
            }
            // Everything lies on the desktop, so only the desktop itself says so.
            if way.len() > 1 {
                way.pop();
            }
            way.reverse();
            post.send(News::Place(turn, way.last().map(|w| w.1.clone()).unwrap_or_default(), way, at.key()));
            let from = if words.is_empty() { Ok(at) } else { folder::search(&at, &words) };
            let r = from.and_then(|f| {
                folder::read(&f, hidden, &mut |v| {
                    let on = live.load(SeqCst) == turn;
                    if on && !v.is_empty() {
                        post.send(News::Found(turn, v));
                    }
                    on
                })
            });
            post.send(News::End(turn, r.err().map(|e| e.message())));
        });
    }

    // What the threads have to say.
    pub fn hear(&mut self) {
        while let Ok(n) = self.news.try_recv() {
            self.heard(n);
        }
    }
    /// For a picture of the window: wait until everything is there.
    pub fn hear_all(&mut self, patience: std::time::Duration) {
        while let Ok(n) = self.news.recv_timeout(patience) {
            self.heard(n);
        }
    }
    fn heard(&mut self, n: News) {
        let of = |tabs: &[Tab], turn: u64| tabs.iter().position(|t| t.turn == turn);
        match n {
            News::Place(turn, name, way, key) => {
                let Some(i) = of(&self.tabs, turn) else { return };
                let first = if key.eq_ignore_ascii_case(folder::PC) { View { mode: Mode::Tiles, ..self.prefs.view.clone() } } else { self.prefs.view.clone() };
                let t = &mut self.tabs[i];
                (t.name, t.crumbs, t.key) = (name, way, key);
                t.view = self.prefs.views.get(&t.view_key()).cloned().unwrap_or(first);
                t.arrange();
            }
            News::Found(turn, v) => {
                let Some(i) = of(&self.tabs, turn) else { return };
                let t = &mut self.tabs[i];
                match &mut t.again {
                    Some(a) => a.extend(v),
                    None => {
                        t.all.extend(v);
                        t.arrange();
                    }
                }
                self.settle(i);
            }
            News::End(turn, failed) => {
                let Some(i) = of(&self.tabs, turn) else { return };
                let t = &mut self.tabs[i];
                (t.loading, t.failed) = (false, failed);
                if let Some(a) = t.again.take() {
                    // What was chosen stays so, by its name where the file itself is another one now.
                    let kept: HashMap<&str, &Id> = t.all.iter().filter(|e| t.chosen.contains(&e.id) || t.focus.as_ref() == Some(&e.id)).filter_map(|e| Some((e.path.as_deref()?, &e.id))).collect();
                    let same: HashMap<Id, Id> = a.iter().filter_map(|e| Some(((*kept.get(e.path.as_deref()?)?).clone(), e.id.clone()))).collect();
                    let there: HashSet<&Id> = a.iter().map(|e| &e.id).collect();
                    let now = |i: &Id| same.get(i).or(there.get(i).copied()).cloned();
                    t.chosen = t.chosen.iter().filter_map(now).collect();
                    t.focus = t.focus.as_ref().and_then(now);
                    t.anchor = t.anchor.as_ref().and_then(now).or(t.focus.clone());
                    t.all = a;
                    t.arrange();
                }
                self.settle(i);
                self.look_inside(i);
                self.limit();
                self.tell();
            }
            News::Inside(turn, v) => {
                let Some(i) = of(&self.tabs, turn) else { return };
                let t = &mut self.tabs[i];
                t.inside.extend(v);
                if t.view.sort.inside().is_some() {
                    t.arrange();
                }
            }
            News::Picture(key, p) => {
                self.pictures.insert(key, p.map(|p| Bitmap::new(p.w, p.h, p.bgra)));
            }
            News::Go(to) => self.go(to),
            News::Oops(e) => self.oops = Some((e, Instant::now())),
            News::Wall(c) => self.wall = c,
            News::Roots(v) => {
                self.tree = v.into_iter().map(|e| Node { e, depth: 0, open: false }).collect();
                // Home and the computer show what is in them.
                for i in (0..self.tree.len().min(2)).rev() {
                    self.fold(i);
                }
            }
            News::Below(id, v) => {
                let Some(i) = self.tree.iter().position(|n| n.open && n.e.id == id) else { return };
                let depth = self.tree[i].depth + 1;
                let mut v: Vec<Entry> = v.into_iter().filter(|e| e.folder && !e.archive).collect();
                // Home has an order of its own, and so have the drives.
                if depth > 1 {
                    v.sort_by(|a, b| folder::compare(&a.name, &b.name));
                }
                self.tree.splice(i + 1..i + 1, v.into_iter().map(|e| Node { e, depth, open: false }));
            }
            News::Told(id, v) => self.told = Some((id, v)),
            News::Did(r, turn) => match r {
                Ok(d) => {
                    let made = d.made.clone();
                    let ask = d.ask;
                    if turn == Turn::New {
                        self.redo.clear();
                    }
                    if d.can_undo() {
                        if turn == Turn::Undo { &mut self.redo } else { &mut self.undo }.push(d);
                    }
                    let t = self.tab_mut();
                    if !made.is_empty() {
                        (t.want, t.ask) = (made.into_iter().map(Wanted::new).collect(), ask);
                    }
                    self.load(self.on, true);
                }
                Err(e) => {
                    self.oops = Some((e, Instant::now()));
                    self.load(self.on, true);
                }
            },
        }
    }
    /// Choose what was waited for.
    fn settle(&mut self, n: usize) {
        let t = &mut self.tabs[n];
        if t.want.is_empty() {
            return;
        }
        let there: Vec<Id> = t.want.iter().filter_map(|w| t.all.iter().find(|e| w.is(e)).map(|e| e.id.clone())).collect();
        if let Some(first) = there.first().cloned() {
            t.chosen = there.into_iter().collect();
            (t.focus, t.anchor) = (Some(first.clone()), Some(first));
            t.want.clear();
            if n == self.on {
                self.reveal();
            }
        }
    }
    /// The new thing that wants a name, once it is there.
    pub fn wants_name(&mut self) -> bool {
        let t = self.tab_mut();
        t.ask && t.want.is_empty() && !t.chosen.is_empty() && std::mem::take(&mut t.ask)
    }
    /// After "New" in the menu of Windows: what appears next is what was made.
    pub fn expect(&mut self, before: &HashSet<Id>) -> bool {
        let t = self.tab_mut();
        let new: Vec<Id> = t.all.iter().filter(|e| !before.contains(&e.id)).map(|e| e.id.clone()).collect();
        let one = new.len() == 1;
        if one {
            (t.focus, t.anchor) = (new.first().cloned(), new.first().cloned());
            t.chosen = new.into_iter().collect();
            self.reveal();
        }
        one
    }

    // Choosing.
    pub fn choose(&mut self, i: usize, add: bool, range: bool) {
        let t = self.tab_mut();
        let Some(id) = t.shown(i).map(|e| e.id.clone()) else { return };
        if range {
            let from = t.anchor.as_ref().and_then(|a| t.place(a)).unwrap_or(0);
            let span: Vec<Id> = (from.min(i)..=from.max(i)).filter_map(|n| t.shown(n).map(|e| e.id.clone())).collect();
            if !add {
                t.chosen.clear();
            }
            t.chosen.extend(span);
        } else {
            if !add {
                t.chosen = HashSet::from([id.clone()]);
            } else if !t.chosen.remove(&id) {
                t.chosen.insert(id.clone());
            }
            t.anchor = Some(id.clone());
        }
        t.focus = Some(id);
        self.tell();
    }
    pub fn step(&mut self, way: Way, add: bool, range: bool) {
        let (files, page) = (self.places().files, self.areas().list.h);
        let t = self.tab_mut();
        // Before anything is chosen the first key chooses the first one.
        let from = t.focus.as_ref().and_then(|f| t.place(f));
        let Some(i) = step(&files, from, way, page) else { return };
        if add && !range {
            t.focus = t.shown(i).map(|e| e.id.clone());
        } else {
            self.choose(i, false, range);
        }
        self.reveal();
    }
    /// Typed letters lead to the next name that begins with them.
    pub fn find(&mut self, typed: &str) {
        let t = self.tab();
        let from = t.focus.as_ref().and_then(|f| t.place(f)).unwrap_or(0);
        let low = typed.to_lowercase();
        let same = low.chars().all(|c| low.starts_with(c));
        // The same letter again goes on to the next one.
        let (low, skip) = if same && low.chars().count() > 1 { (low.chars().take(1).collect(), 1) } else { (low.clone(), (low.chars().count() == 1) as usize) };
        let n = t.order.len();
        let hit = (0..n).map(|k| (from + skip + k) % n).find(|i| t.shown(*i).is_some_and(|e| e.name.to_lowercase().starts_with(&low)));
        if let Some(i) = hit {
            self.choose(i, false, false);
            self.reveal();
        }
    }
    pub fn all(&mut self, invert: bool) {
        let t = self.tab_mut();
        let all: HashSet<Id> = t.all.iter().map(|e| e.id.clone()).collect();
        t.chosen = if invert { all.difference(&t.chosen).cloned().collect() } else { all };
    }
    /// Scroll to the one that has the keyboard.
    pub fn reveal(&mut self) {
        let (p, h) = (self.places(), self.areas().list.h);
        let t = self.tab_mut();
        if let Some(r) = t.focus.as_ref().and_then(|f| t.place(f)).and_then(|i| p.files.get(i)) {
            t.to = t.to.min(r.y).max(r.bottom() - h);
        }
        self.limit();
    }
    pub fn scroll(&mut self, by: f32) {
        self.tab_mut().to += by;
        self.limit();
    }
    pub fn limit(&mut self) {
        let wide = self.columns().iter().map(|c| c.w).sum::<f32>() - self.row_width();
        let details = self.tab().view.mode == Mode::Details;
        let t = self.tab_mut();
        t.side = if details { t.side.clamp(0.0, wide.max(0.0)) } else { 0.0 };
        let end = (self.places().height + 12.0 - self.areas().list.h).max(0.0);
        let t = self.tab_mut();
        t.to = t.to.clamp(0.0, end);
        t.scroll = t.scroll.clamp(0.0, end);
        let end = (self.tree.len() as f32 * NODE + 8.0 - self.areas().side.h).max(0.0);
        self.tree_scroll = self.tree_scroll.clamp(0.0, end);
    }
    /// Go on scrolling; `false` when there.
    pub fn glide(&mut self) -> bool {
        let t = self.tab_mut();
        let left = t.to - t.scroll;
        t.scroll = if left.abs() < 0.6 { t.to } else { t.scroll + left * 0.32 };
        t.scroll != t.to
    }

    pub fn fold(&mut self, i: usize) {
        let Some(n) = self.tree.get_mut(i) else { return };
        n.open ^= true;
        if !n.open {
            let depth = n.depth;
            let end = (i + 1..self.tree.len()).find(|k| self.tree[*k].depth <= depth).unwrap_or(self.tree.len());
            self.tree.drain(i + 1..end);
            return;
        }
        let (id, post) = (n.e.id.clone(), self.post.clone());
        aside(move || {
            let mut all = vec![];
            let _ = folder::read(&id, false, &mut |v| {
                all.extend(v);
                true
            });
            post.send(News::Below(id, all));
        });
    }
    pub fn set_view(&mut self, f: impl Fn(&mut View)) {
        let columns = self.columns();
        let t = self.tab_mut();
        let old = t.view.clone();
        // From now on this folder has columns of its own, with all that are shown.
        if !t.view.columns.is_empty() {
            t.view.columns = columns;
        }
        f(&mut t.view);
        if (old.sort, old.down, old.group) != (t.view.sort, t.view.down, t.view.group) {
            t.arrange();
        }
        let (key, view) = (t.view_key(), t.view.clone());
        let same = View { columns: vec![], ..old } == View { columns: vec![], ..view.clone() };
        // shortcut: forgets all of them when there are too many, remember when each was used if somebody misses one.
        if self.prefs.views.len() > 500 {
            self.prefs.views.clear();
        }
        self.prefs.views.insert(key, view);
        if same {
            self.limit();
        } else {
            self.reveal();
        }
        self.look_inside(self.on);
    }
    /// From now on every folder looks like this one.
    pub fn everywhere(&mut self) {
        self.prefs.view = self.tab().view.clone();
        // Where there is something to say about it `columns` adds it.
        self.prefs.view.columns.retain(|c| c.what != Sort::From);
        self.prefs.views.clear();
    }

    // The columns of the details.
    fn row_width(&self) -> f32 {
        (self.areas().list.w - 8.0).max(1.0)
    }
    pub fn columns(&self) -> Vec<Column> {
        let t = self.tab();
        let mut v = t.view.columns.clone();
        if v.is_empty() {
            return standard(self.row_width(), t.shows_from());
        }
        // Those for every folder know nothing of the places in the bin or of what was found.
        if t.shows_from() && !v.iter().any(|c| c.what == Sort::From) && !self.prefs.views.contains_key(&t.view_key()) {
            v.insert(1, Column::new(Sort::From));
        }
        v.iter_mut().for_each(|c| c.w = c.w.clamp(Column::WIDTHS.0, Column::WIDTHS.1));
        v
    }
    pub fn set_columns(&mut self, f: impl Fn(&mut Vec<Column>)) {
        let mut v = self.columns();
        f(&mut v);
        self.set_view(|view| view.columns = v.clone());
    }
    /// Where the names stand in a row, and how wide that column is.
    pub fn name_cell(&self) -> (f32, f32) {
        let mut x = -self.tab().side;
        for c in self.columns() {
            if c.what == Sort::Name {
                return (x, c.w);
            }
            x += c.w;
        }
        (0.0, self.row_width())
    }
    /// The names of the columns, in the window.
    pub fn heads_area(&self) -> Option<Rect> {
        let a = self.areas();
        (self.tab().view.mode == Mode::Details).then(|| rect(a.list.x, a.sheet.y + 4.0, self.row_width(), COLUMNS))
    }
    /// The column whose name or whose right edge is here, and how far in it.
    pub fn head_at(&self, x: f32, y: f32) -> Option<(usize, bool)> {
        let a = self.heads_area().filter(|a| self.pop.is_none() && a.contains(x, y))?;
        let (x, v) = (x - a.x + self.tab().side, self.columns());
        let mut right = 0.0;
        let edges: Vec<f32> = v.iter().map(|c| (right += c.w, right).1).collect();
        let edge = edges.iter().rposition(|e| (x - e).abs() <= 5.0);
        edge.map(|i| (i, true)).or_else(|| edges.iter().position(|e| x < *e).map(|i| (i, false)))
    }
    /// A column, or all of them, as wide as what is in it.
    pub fn fit(&mut self, one: Option<usize>) {
        let (t, mut v) = (self.tab(), self.columns());
        for (_, c) in v.iter_mut().enumerate().filter(|(i, _)| one.is_none_or(|o| o == *i)) {
            let mut all: Vec<String> = t.all.iter().map(|e| t.value(e, c.what)).collect();
            // Measuring takes a while, and the widest is among those with the most letters.
            all.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
            let wide = all.iter().take(60).map(|s| self.gfx.shared.measure(s, 12.5, 400, None).0).fold(0.0, f32::max);
            let head = self.gfx.shared.measure(super::paint::sort_name(c.what), 12.0, 600, None).0 + 20.0;
            let icon = if c.what == Sort::Name { Mode::Details.icon() + 10.0 } else { 0.0 };
            c.w = (wide + icon).max(head).ceil() + 22.0;
        }
        self.set_columns(|c| *c = v.clone());
    }
    /// How many columns cannot be seen shows a thumb below them: where it begins and how wide it is.
    pub fn side_thumb(&self) -> Option<(f32, f32)> {
        let (w, all) = (self.row_width(), self.columns().iter().map(|c| c.w).sum::<f32>());
        let size = (w * w / all).max(30.0).min(w);
        (self.tab().view.mode == Mode::Details && all > w + 0.5).then(|| (self.tab().side / (all - w) * (w - size), size))
    }
    pub fn slide(&mut self, by: f32) {
        self.tab_mut().side += by;
        self.limit();
    }
    /// Look into the files if a column shows what is in there.
    fn look_inside(&mut self, n: usize) {
        let t = &mut self.tabs[n];
        let wanted = t.view.sort.inside().is_some() || t.view.columns.iter().any(|c| c.what.inside().is_some());
        if !wanted || t.loading || t.looked == t.turn {
            return;
        }
        t.looked = t.turn;
        let files: Vec<Entry> = t.order.iter().map(|i| &t.all[*i]).filter(|e| !e.folder && e.path.is_some() && !t.inside.contains_key(&e.id)).cloned().collect();
        let (post, turn, live) = (self.post.clone(), t.turn, t.live.clone());
        aside(move || {
            let (mut out, mut since) = (vec![], Instant::now());
            for e in files {
                out.push((e.id.clone(), folder::inside(&e)));
                if since.elapsed().as_millis() > 250 {
                    since = Instant::now();
                    post.send(News::Inside(turn, std::mem::take(&mut out)));
                    if live.load(SeqCst) != turn {
                        return;
                    }
                }
            }
            post.send(News::Inside(turn, out));
        });
    }

    /// Those that a frame touches are chosen, together with these.
    pub fn framed(&mut self, b: Rect, mut chosen: HashSet<Id>) {
        let files = self.places().files;
        let t = self.tab_mut();
        let touched = files.iter().enumerate().filter(|(_, r)| r.x < b.right() && r.right() > b.x && r.y < b.bottom() && r.bottom() > b.y);
        chosen.extend(touched.filter_map(|(i, _)| t.shown(i).map(|e| e.id.clone())));
        t.chosen = chosen;
    }
    /// In the details: is this to the right of the name?
    pub fn beside(&self, i: usize, x: f32) -> bool {
        let (t, (from, w)) = (self.tab(), self.name_cell());
        let end = |e: &Entry| from + (48.0 + self.gfx.shared.measure(&e.name, 12.5, 400, None).0).min(w);
        t.view.mode == Mode::Details && t.shown(i).is_some_and(|e| x < from || x > end(e))
    }
    /// Where the name of a file stands in the window.
    pub fn name_place(&self, id: &Id) -> Option<Rect> {
        let (t, a) = (self.tab(), self.areas().list);
        let r = (*self.places().files.get(t.place(id)?)?).offset(a.x, a.y - t.scroll);
        let mode = t.view.mode;
        let px = mode.icon();
        Some(match mode {
            m if m.is_grid() => rect(r.x + 4.0, r.y + 11.0 + px, r.w - 8.0, 24.0),
            Mode::Tiles => rect(r.x + px + 16.0, r.y + 8.0, r.w - px - 24.0, 24.0),
            Mode::Details => {
                // Never beside the list, even if the column is.
                let (x, w) = self.name_cell();
                let (from, to) = ((x + px + 14.0).clamp(0.0, (r.w - 120.0).max(0.0)), (x + w - 6.0).min(r.w));
                rect(r.x + from, r.y + 3.0, (to - from).max(120.0), r.h - 6.0)
            }
            _ => rect(r.x + px + 14.0, r.y + 3.0, r.w - px - 20.0, r.h - 6.0),
        })
    }
    /// The thumb beside the list: where it begins and how high it is.
    pub fn thumb(&self) -> (f32, f32) {
        let (h, all) = (self.areas().list.h, self.places().height + 12.0);
        let size = (h * h / all).max(30.0).min(h);
        (self.tab().scroll / (all - h).max(1.0) * (h - size), size)
    }
    /// The keyboard goes to the next place around the files, and back to them at the end.
    pub fn go_around(&mut self, by: isize) {
        let n = self.spots.len() as isize;
        let at = self.ring.map_or(if by > 0 { 0 } else { n - 1 }, |i| i as isize + by);
        self.ring = if self.pop.is_some() { Some(at.rem_euclid(n.max(1)) as usize) } else { (0..n).contains(&at).then_some(at as usize) };
    }

    // Pictures.
    /// All of them are fetched again.
    pub fn forget(&mut self) {
        self.queue.0.lock().unwrap().clear();
        self.pictures.clear();
    }
    pub fn picture(&mut self, e: &Entry, size: f32) -> Option<Rc<Bitmap>> {
        let px = (size * self.k).round() as u32;
        let ending = e.path.as_ref().and_then(|p| std::path::Path::new(p).extension()).map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        // Small ones only show the kind, except where every file has its own.
        let own = e.folder || e.path.is_none() || ["exe", "lnk", "url", "ico", "cur", "ani", "scr", "msc", "cpl", "appref-ms"].contains(&ending.as_str());
        let key = if px <= 32 && !own { Key::Kind(ending, px) } else { Key::One(e.id.clone(), e.date, px) };
        if let Some(p) = self.pictures.get(&key) {
            return p.clone();
        }
        // shortcut: starts over when full; those on screen are back in a moment.
        if self.pictures.len() > 1500 {
            self.pictures.clear();
        }
        self.pictures.insert(key.clone(), None);
        self.queue.0.lock().unwrap().push((key, e.clone(), px));
        self.queue.1.notify_one();
        None
    }
    /// Find out more about what is chosen, for the details.
    pub fn tell(&mut self) {
        let t = self.tab();
        let id = if t.chosen.len() == 1 { t.chosen.iter().next() } else { None };
        let Some(id) = id.cloned().filter(|_| self.prefs.info) else { return };
        if self.told.as_ref().is_none_or(|x| x.0 != id) {
            let post = self.post.clone();
            aside(move || post.send(News::Told(id.clone(), folder::details(&id))));
        }
    }

    // Doing something with files.
    /// One gets the name that was typed for it, several get that name and a number.
    pub fn rename(&mut self, window: isize, files: Vec<Entry>, typed: &str) {
        let Some(first) = files.first() else { return };
        let Some(name) = folder::full_name(first, typed) else { return };
        let names = if files.len() == 1 {
            vec![name]
        } else {
            let taken = self.tab().all.iter().map(|e| e.path.as_deref().and_then(|p| p.rsplit('\\').next()).unwrap_or(&e.name).to_lowercase()).collect();
            numbered(&name, &files.iter().map(|e| (folder::file_name(e), e.folder && !e.archive)).collect::<Vec<_>>(), &taken)
        };
        let all: Vec<_> = files.into_iter().zip(names).filter(|(e, n)| folder::file_name(e) != *n).map(|(e, n)| (e.id, n)).collect();
        if !all.is_empty() {
            self.work(window, Job::Rename(all));
        }
    }
    pub fn work(&mut self, window: isize, job: Job) {
        self.start(window, job, Turn::New);
    }
    fn start(&mut self, window: isize, job: Job, turn: Turn) {
        let post = self.post.clone();
        fileops::start(smooth_platform::util::hwnd(window), job, move |r| post.send(News::Did(r.map_err(|e| e.message()), turn)));
    }
    pub fn take_back(&mut self, window: isize) {
        if let Some(d) = self.undo.pop() {
            self.start(window, Job::Back(d), Turn::Undo);
        }
    }
    pub fn once_more(&mut self, window: isize) {
        if let Some(d) = self.redo.pop() {
            self.start(window, Job::Back(d), Turn::Redo);
        }
    }
    pub fn can(&self, d: Do) -> bool {
        match d {
            Do::Undo => !self.undo.is_empty(),
            Do::Redo => !self.redo.is_empty(),
            d => self.tab().can(d),
        }
    }
    pub fn back(&mut self) {
        self.walk(true);
    }
    pub fn forward(&mut self) {
        self.walk(false);
    }
}
