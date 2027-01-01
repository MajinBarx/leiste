//! Our own window for videos, music and pictures. Like the one for files it is a process of its own, and the bar knows nothing of it:
//! what is on reaches the notch through Windows, as from any other player.
//!
//! What is shown fills the window, and the controls lie on it as glass. Pictures each get a window; what makes a sound shares one.
use crate::files::{colours, fill, look, Look};
use crate::ui::{g, Role};
use crate::uia::{self, Ask, Thing};
use smooth_compose::{Align, Backdrop, Bitmap, Gfx, Glass, GlassStyle, Layer, Painter, Shape, TextStyle};
use smooth_core::color::{Color, Palette};
use smooth_core::i18n::tr;
use smooth_core::play::{self, Kind, Prefs, View};
use smooth_core::{rect, store, Rect};
use smooth_platform::image::{self, Pixels};
use smooth_platform::player::{film, Film, Player, Said};
use smooth_platform::util::{self, hwnd};
use smooth_platform::{folder, Post};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionStretch, ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

const NEWS: u32 = WM_APP + 1;
/// Timers: the time goes on, something fades out, and the window is shown even if the file takes long.
const TICK: usize = 1;
const FADE: usize = 2;
const SHOW: usize = 3;
const CLASS: PCWSTR = w!("LeistePlayer");
/// A window with this property plays something, and takes the next file.
const PLAYS: PCWSTR = w!("LasurPlays");
const SMALLEST: (f32, f32) = (300.0, 170.0);
const PILL: f32 = 52.0;
const HEAD: f32 = 40.0;
const GAP: f32 = 12.0;
/// The colour of the wallpaper is only known to the bar.
const WALL: Color = smooth_core::color::rgb(0x7aa2f7);
/// How long the controls stay after the last movement.
const REST: Duration = Duration::from_millis(2500);

mod s {
    pub const FULL: char = '\u{E740}';
    pub const BACK: char = '\u{E73F}';
    pub const SMALL: char = '\u{EE49}';
    pub const LARGE: char = '\u{EE47}';
    pub const IN: char = '\u{E8A3}';
    pub const OUT: char = '\u{E71F}';
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    Play,
    Step(isize),
    Seek,
    Volume,
    Mute,
    /// The next speed, or the one before.
    Speed(isize),
    Full,
    Small,
    Zoom(bool),
    /// As large as it fits, or as large as it is.
    Whole,
    Elsewhere,
    Minimize,
    Close,
}
struct Spot {
    r: Rect,
    act: Do,
    name: String,
}
enum News {
    Said(Said),
    /// Everything of this kind in the folder.
    Folder(Vec<String>),
    Film(isize, Result<Film>),
    /// As it is, and then always half as large.
    Picture(isize, Result<Vec<Pixels>>),
}
#[derive(Clone, Copy, PartialEq)]
enum Press {
    None,
    Spot(Do),
    /// On the picture: where the pointer was last, and whether it moves the picture.
    Ground((f32, f32), bool),
}

struct Win {
    h: HWND,
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    /// Under everything: glass, and black once the whole screen is ours.
    glass: Glass,
    black: SpriteVisual,
    /// The video, and above it pictures, covers and words.
    stage: SpriteVisual,
    still: Layer,
    pill: (Glass, Layer),
    head: (Glass, Layer),
    tx: Sender<News>,
    rx: Receiver<News>,
    player: Option<Player>,
    kind: Kind,
    list: Vec<String>,
    on: usize,
    /// Counts the files, so that late news of an earlier one is not taken for this one.
    turn: isize,
    title: String,
    artist: String,
    /// The size of the video, and the picture or the cover.
    film: Option<(f32, f32)>,
    picture: Option<Rc<Bitmap>>,
    /// The same picture, always half as large: to make one of 48 megapixels smaller for every frame would take too long.
    less: Vec<Rc<Bitmap>>,
    view: View,
    oops: Option<String>,
    speed: f32,
    prefs: Prefs,
    k: f32,
    /// In units of 1/96 inch, as is everything that is drawn.
    size: (f32, f32),
    placed: (f32, f32, f32),
    look: Look,
    pal: Palette,
    spots: Vec<Spot>,
    dirty: (bool, bool),
    over: (f32, f32),
    press: Press,
    ring: Option<usize>,
    /// When something was last touched, and whether the controls are there.
    touched: Instant,
    shown: bool,
    full: Option<WINDOWPLACEMENT>,
    small: Option<WINDOWPLACEMENT>,
    /// The window is on screen.
    open: bool,
}
thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}
/// Nothing in here may move the window or wait for a message.
fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}
fn testing() -> bool {
    cfg!(test) || std::env::var_os("SMOOTH_TEST").is_some()
}

fn words(size: f32, weight: u16, align: Align, color: Color) -> TextStyle {
    TextStyle { size, weight, align, color, wrap: false }
}

/// What the controls show. Everything that is drawn comes from here, so it can also be drawn without a window.
struct Shown<'a> {
    kind: Kind,
    playing: bool,
    time: (f64, f64),
    volume: f32,
    muted: bool,
    speed: f32,
    percent: f32,
    many: bool,
    full: bool,
    small: bool,
    title: &'a str,
    pal: &'a Palette,
    over: (f32, f32),
}
impl Shown<'_> {
    fn button(&self, p: &Painter, r: Rect, glyph: char, size: f32) {
        if r.contains(self.over.0, self.over.1) {
            p.fill(r, r.h.min(r.w) / 2.0, self.pal.glow);
        }
        p.icon(glyph, r, size, self.pal.text);
    }
    /// The pill below. What does not fit is left out; the keys still do it.
    fn controls(&self, p: &Painter, r: Rect, spots: &mut Vec<Spot>) {
        let c = self.pal;
        let mut put = |r: Rect, act: Do, name: &str| spots.push(Spot { r, act, name: name.into() });
        let mut row = r.inset(8.0, 8.0);
        let b = row.h;
        let screen = row.cut_right(b);
        self.button(p, screen, if self.full { s::BACK } else { s::FULL }, 15.0);
        put(screen, Do::Full, tr("Full screen"));
        if self.kind == Kind::Picture {
            let mut mid = r.inset(8.0, 8.0);
            mid.w -= b;
            if self.many {
                for (to, glyph, name) in [(-1, g::LEFT, tr("Previous")), (1, g::RIGHT, tr("Next"))] {
                    let at = mid.cut_left(b);
                    self.button(p, at, glyph, 15.0);
                    put(at, Do::Step(to), name);
                }
            }
            let mut zoom = mid.center(b * 2.0 + 56.0, b);
            let out = zoom.cut_left(b);
            self.button(p, out, s::OUT, 15.0);
            put(out, Do::Zoom(false), tr("Smaller"));
            let whole = zoom.cut_left(56.0);
            self.button(p, whole, ' ', 1.0);
            p.text(&format!("{:.0} %", self.percent), whole, words(12.5, 600, Align::Center, c.text));
            put(whole, Do::Whole, tr("Fit or actual size"));
            self.button(p, zoom, s::IN, 15.0);
            put(zoom, Do::Zoom(true), tr("Larger"));
            return;
        }
        let small = row.cut_right(b);
        self.button(p, small, if self.small { s::LARGE } else { s::SMALL }, 15.0);
        put(small, Do::Small, tr("Small window on top"));
        let (w, both) = (r.w, self.many);
        if w > 380.0 {
            let speed = row.cut_right(46.0);
            self.button(p, speed, ' ', 1.0);
            p.text(&format!("{}×", self.speed), speed, words(12.5, 600, Align::Center, if self.speed == 1.0 { c.dim } else { c.accent }));
            put(speed, Do::Speed(1), &format!("{} {}", tr("Speed"), self.speed));
        }
        if w > 560.0 {
            row.cut_right(8.0);
            let bar = row.cut_right(72.0).center_y(b);
            self.line(p, bar, if self.muted { 0.0 } else { self.volume });
            put(bar, Do::Volume, tr("Volume"));
            row.cut_right(4.0);
        }
        let mute = row.cut_right(b);
        self.button(p, mute, if self.muted { g::MUTE } else { g::VOLUME[((self.volume * 3.0).ceil() as usize).min(3)] }, 15.0);
        put(mute, Do::Mute, tr("Mute"));
        if both && w > 460.0 {
            let at = row.cut_left(b);
            self.button(p, at, g::PREV, 15.0);
            put(at, Do::Step(-1), tr("Previous"));
        }
        let at = row.cut_left(b);
        self.button(p, at, if self.playing { g::PAUSE } else { g::PLAY }, 19.0);
        put(at, Do::Play, if self.playing { tr("Pause") } else { tr("Play") });
        if both && w > 460.0 {
            let at = row.cut_left(b);
            self.button(p, at, g::NEXT, 15.0);
            put(at, Do::Step(1), tr("Next"));
        }
        let (now, all) = self.time;
        let time = |t: f64| smooth_core::date::countdown(t as i64);
        let wide = p.measure(&time(all.max(now)), 12.5, 500) + 14.0;
        let style = |a| words(12.5, 500, a, c.dim);
        if w > 340.0 {
            p.text(&time(now), row.cut_left(wide), style(Align::Center));
        }
        if w > 380.0 {
            p.text(&time(all), row.cut_right(wide), style(Align::Center));
        }
        let bar = row.inset(4.0, 0.0);
        if bar.w > 20.0 {
            self.line(p, bar, if all > 0.0 { (now / all) as f32 } else { 0.0 });
            put(bar, Do::Seek, tr("Position"));
        }
    }
    fn line(&self, p: &Painter, r: Rect, value: f32) {
        let hot = r.contains(self.over.0, self.over.1);
        let l = r.center_y(if hot { 6.0 } else { 4.0 });
        let to = l.w * value.clamp(0.0, 1.0);
        p.fill(l, l.h / 2.0, self.pal.track);
        p.fill(Rect { w: to.max(l.h), ..l }, l.h / 2.0, self.pal.accent);
        if hot {
            p.circle(l.x + to, l.cy(), 7.0, self.pal.text);
        }
    }
    /// The name above, and what every window has.
    fn heading(&self, p: &Painter, r: Rect, spots: &mut Vec<Spot>) {
        let mut row = r.inset(6.0, 4.0);
        for (act, glyph, name) in [(Do::Close, g::CLOSE, tr("Close")), (Do::Minimize, g::MINIMIZE, tr("Minimize"))] {
            let at = row.cut_right(row.h + 4.0).center(row.h, row.h);
            self.button(p, at, glyph, 12.0);
            spots.push(Spot { r: at, act, name: name.into() });
        }
        p.text(self.title, row.inset(12.0, 0.0), words(13.0, 600, Align::Left, self.pal.text));
    }
    /// What there is to look at besides a video.
    fn still(&self, p: &Painter, win: (f32, f32), picture: Option<(&Bitmap, Rect)>, artist: &str, oops: Option<&str>, spots: &mut Vec<Spot>) {
        let (c, all) = (self.pal, rect(0.0, 0.0, win.0, win.1));
        if let Some(text) = oops {
            let w = (win.0 - 48.0).clamp(80.0, 420.0);
            let h = p.height(text, 14.0, 500, w);
            let at = all.center(w, h + 56.0);
            p.text(text, Rect { h, ..at }, TextStyle { wrap: true, ..words(14.0, 500, Align::Center, c.text) });
            let label = tr("Open with another program");
            let b = rect(at.x, at.bottom() - 36.0, at.w, 36.0).center(p.measure(label, 13.0, 600) + 36.0, 36.0);
            p.fill(b, 18.0, c.accent);
            p.text(label, b, words(13.0, 600, Align::Center, c.on_accent));
            spots.push(Spot { r: b, act: Do::Elsewhere, name: label.into() });
            return;
        }
        match self.kind {
            Kind::Video => {}
            Kind::Picture => {
                if let Some((b, r)) = picture {
                    p.image_fit(b, r, 1.0);
                }
            }
            Kind::Sound => {
                let free = rect(0.0, HEAD + GAP * 2.0, win.0, win.1 - HEAD - PILL - GAP * 4.0);
                let text = if artist.is_empty() { 34.0 } else { 54.0 };
                let side = (free.h - text - 16.0).min(free.w - 48.0).min(360.0);
                let block = free.center(free.w - 32.0, side.max(0.0) + text + 16.0);
                if side > 60.0 {
                    let at = rect(free.cx() - side / 2.0, block.y, side, side);
                    match picture {
                        Some((b, ..)) => p.image(b, at, 18.0, 1.0),
                        None => {
                            p.fill(at, 18.0, c.card);
                            p.icon(g::MUSIC, at, side * 0.34, c.faint);
                        }
                    }
                }
                let line = rect(block.x, block.bottom() - text, block.w, 30.0);
                p.text(self.title, line, words(18.0, 650, Align::Center, c.text));
                p.text(artist, rect(line.x, line.bottom(), line.w, 22.0), words(13.5, 400, Align::Center, c.dim));
            }
        }
    }
}
/// Where the two pieces of glass lie.
fn pieces(kind: Kind, size: (f32, f32)) -> (Rect, Rect) {
    let most = if kind == Kind::Picture { 360.0 } else { 760.0 };
    let w = (size.0 - 2.0 * GAP).min(most).max(1.0);
    (rect((size.0 - w) / 2.0, size.1 - PILL - GAP, w, PILL), rect(GAP, GAP, (size.0 - 2.0 * GAP).max(1.0), HEAD))
}

impl Win {
    fn style(&mut self) -> Result<()> {
        self.pal = colours(&self.look, WALL);
        let solid = self.look.2 || self.look.3;
        let backdrop = || if solid { Backdrop::Solid } else { Backdrop::Live };
        self.glass.style(&GlassStyle::new(&self.gfx, backdrop(), self.k, 0.0, 0.0)?, &self.pal)?;
        // As clear as the bar: there are only a few words on it.
        let clear = Palette { tint: crate::state::colours(self.look.3, self.look.1, self.pal.accent, &self.look.0).tint, ..self.pal };
        for g in [&self.pill.0, &self.head.0] {
            g.style(&GlassStyle::new(&self.gfx, backdrop(), self.k, 0.5, 0.0)?, &clear)?;
        }
        self.dirty = (true, true);
        Ok(())
    }
    fn path(&self) -> &str {
        self.list.get(self.on).map_or("", |s| s)
    }
    fn playing(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.playing())
    }
    /// The size of the picture in our units.
    fn natural(&self) -> Option<(f32, f32)> {
        self.film.or(self.picture.as_ref().filter(|_| self.kind == Kind::Picture).map(|b| (b.w as f32, b.h as f32))).map(|(w, h)| (w / self.k, h / self.k))
    }
    fn paint(&mut self) -> Result<()> {
        let (k, (w, h)) = (self.k, self.size);
        if self.placed != (w, h, k) {
            self.placed = (w, h, k);
            self.dirty = (true, true);
            for g in [&self.glass, &self.pill.0, &self.head.0] {
                g.resize_overlay(w * k, h * k)?;
            }
            self.glass.move_to(Shape { rect: rect(0.0, 0.0, w * k, h * k), radius: 0.0 }, None)?;
            self.black.SetSize(Vector2 { X: w * k, Y: h * k })?;
            if let Some(n) = self.natural() {
                self.view.limit(n, (w, h));
            }
        }
        let (still, controls) = std::mem::take(&mut self.dirty);
        if still {
            self.black.SetIsVisible(self.full.is_some())?;
            self.stage.SetIsVisible(self.film.is_some())?;
            if let Some(f) = self.film {
                // Whole pixels, or a line of the background shines through at the edge.
                let (fw, fh) = play::fit(f, (w * k, h * k));
                let (fw, fh) = (fw.round(), fh.round());
                self.stage.SetSize(Vector2 { X: fw, Y: fh })?;
                self.stage.SetOffset(Vector3 { X: ((w * k - fw) / 2.0).round(), Y: ((h * k - fh) / 2.0).round(), Z: 0.0 })?;
                if let Some(p) = &self.player {
                    p.resize(fw, fh);
                }
            }
        }
        if !still && !controls {
            return Ok(());
        }
        let shape = pieces(self.kind, self.size);
        let natural = self.natural();
        let (pal, title) = (self.pal, self.title.clone());
        let shown = Shown {
            kind: self.kind,
            playing: self.playing(),
            time: self.player.as_ref().map_or((0.0, 0.0), |p| p.time()),
            volume: self.prefs.volume,
            muted: self.prefs.muted,
            speed: self.speed,
            percent: natural.map_or(100.0, |n| self.view.scale(n, self.size) * 100.0),
            many: self.list.len() > 1,
            full: self.full.is_some(),
            small: self.small.is_some(),
            title: &title,
            pal: &pal,
            over: self.over,
        };
        let mut spots = vec![];
        if still {
            let has = self.kind != Kind::Video || self.oops.is_some();
            self.still.visual.SetIsVisible(has)?;
            if has {
                let r = natural.map_or(Rect::default(), |n| self.view.place(n, (w, h)));
                // The smallest that still has a pixel for each of the screen.
                let picture = self.less.iter().rev().find(|b| b.w as f32 >= r.w * k).or(self.picture.as_ref()).cloned();
                self.still.paint(w, h, k, |p| shown.still(p, (w, h), picture.as_deref().map(|b| (b, r)), &self.artist, self.oops.as_deref(), &mut spots))?;
            } else {
                // Nothing to keep the memory for.
                self.still.paint(1.0, 1.0, 1.0, |_| {})?;
            }
        } else {
            spots.extend(self.spots.drain(..).filter(|s| s.act == Do::Elsewhere));
        }
        let over = self.over;
        for (i, r) in [shape.0, shape.1].into_iter().enumerate() {
            let (glass, ink) = if i == 0 { &self.pill } else { &self.head };
            let inside = Shown { over: (over.0 - r.x, over.1 - r.y), ..shown };
            let mut mine = vec![];
            let all = rect(0.0, 0.0, r.w, r.h);
            ink.paint(r.w, r.h, k, |p| if i == 0 { inside.controls(p, all, &mut mine) } else { inside.heading(p, all, &mut mine) })?;
            ink.visual.SetOffset(Vector3 { X: (r.x * k).round(), Y: (r.y * k).round(), Z: 0.0 })?;
            glass.move_to(Shape { rect: rect((r.x * k).round(), (r.y * k).round(), (r.w * k).ceil(), (r.h * k).ceil()), radius: r.h * k / 2.0 }, None)?;
            spots.extend(mine.into_iter().map(|s| Spot { r: s.r.offset(r.x, r.y), ..s }));
        }
        // Where the keyboard is.
        self.spots = spots;
        self.ring = self.ring.filter(|i| *i < self.spots.len());
        if let Some(s) = self.ring.map(|i| &self.spots[i]) {
            let (ink, from) = if shape.1.contains(s.r.cx(), s.r.cy()) { (&self.head.1, shape.1) } else { (&self.pill.1, shape.0) };
            let mut none = vec![];
            let (r, all) = (s.r.offset(-from.x, -from.y), rect(0.0, 0.0, from.w, from.h));
            let inside = Shown { over: (-1.0, -1.0), ..shown };
            ink.paint(from.w, from.h, k, |p| {
                if from == shape.1 {
                    inside.heading(p, all, &mut none)
                } else {
                    inside.controls(p, all, &mut none)
                }
                p.stroke(r, r.h / 2.0, 2.0, pal.accent);
            })?;
        }
        Ok(())
    }

    /// Controls are there while something moves, and where there is nothing to hide.
    fn wants(&self) -> bool {
        let still = self.oops.is_some() || self.kind == Kind::Sound || self.kind == Kind::Video && !self.playing();
        still || self.press != Press::None || self.ring.is_some() || self.touched.elapsed() < REST
    }
    fn reveal(&mut self, on: bool) -> Result<()> {
        if std::mem::replace(&mut self.shown, on) == on {
            return Ok(());
        }
        let quick = !util::system_look().animations;
        for (g, _) in [&self.pill, &self.head] {
            let r = g.target().rect;
            let time = Duration::from_millis(if quick { 0 } else { 180 });
            if on {
                g.pop_in((r.cx(), r.cy()), time)?;
            } else {
                g.pop_out(time)?;
            }
        }
        unsafe { SetTimer(Some(self.h), FADE, 200, None) };
        Ok(())
    }
    fn touch(&mut self) {
        self.touched = Instant::now();
        let _ = self.reveal(true);
    }

    /// Start the file that `on` stands at.
    fn start(&mut self) {
        self.turn += 1;
        let (turn, path, tx, h) = (self.turn, self.path().to_string(), self.tx.clone(), util::id(self.h));
        let Some(kind) = play::kind(&path) else { return };
        if self.kind != Kind::Picture || kind != Kind::Picture {
            // A picture stays until the next one is there.
            self.picture = None;
            self.less.clear();
        }
        (self.kind, self.film, self.oops, self.ring) = (kind, None, None, None);
        (self.title, self.artist) = (util::file_stem(&path), String::new());
        self.dirty = (true, true);
        if let Some(p) = &self.player {
            p.play(false);
        }
        util::thread("media", move || {
            let news = match kind {
                // shortcut: larger pictures are made smaller, as no surface takes more than 16384; cut them into tiles if somebody zooms into maps.
                Kind::Picture => News::Picture(turn, image::photo(&path, 8192).map(smaller)),
                _ => News::Film(turn, film(&path, kind)),
            };
            let _ = tx.send(news);
            wake(h);
        });
    }
    /// Remember where the video is before something else comes.
    fn leave(&mut self) {
        if let (Some(p), Kind::Video, None) = (&self.player, self.kind, &self.oops) {
            let (at, all) = p.time();
            if all > 0.0 {
                let path = self.path().to_string();
                self.prefs.leave(&path, at, all);
            }
        }
    }
    fn step(&mut self, by: isize) -> bool {
        let to = self.on as isize + by;
        if to < 0 || to >= self.list.len() as isize {
            return false;
        }
        self.leave();
        self.on = to as usize;
        self.view = View::default();
        self.start();
        true
    }
    fn failed(&mut self, kind: Kind) {
        self.oops = Some(match kind {
            Kind::Picture => tr("Windows cannot open this picture").into(),
            Kind::Video => tr("Windows cannot play this video. For some formats, such as HEVC, it needs an extension from the Microsoft Store").into(),
            Kind::Sound => tr("Windows cannot play this file").into(),
        });
        if let Some(p) = &self.player {
            p.unload();
        }
        self.dirty = (true, true);
    }
    /// What the keyboard and the notch need is made with the first file that plays.
    fn play_film(&mut self, f: Film) -> Result<()> {
        if self.player.is_none() {
            let (tx, h) = (self.tx.clone(), util::id(self.h));
            let say: Post<Said> = {
                let tx = std::sync::Mutex::new(tx);
                Arc::new(move |s| {
                    if let Ok(tx) = tx.lock() {
                        let _ = tx.send(News::Said(s));
                    }
                    wake(h);
                })
            };
            let p = Player::new(say, !testing())?;
            let b = self.gfx.compositor.CreateSurfaceBrushWithSurface(&p.surface(&self.gfx.compositor)?)?;
            b.SetStretch(CompositionStretch::Fill)?;
            self.stage.SetBrush(&b)?;
            self.player = Some(p);
            unsafe { SetPropW(self.h, PLAYS, Some(HANDLE(1 as _)))? };
        }
        let p = self.player.as_ref().unwrap();
        p.loud(self.prefs.volume, self.prefs.muted || testing());
        p.load(&f, self.turn)?;
        (self.title, self.artist) = (f.title, f.artist);
        self.picture = f.cover.map(|c| Bitmap::new(c.w, c.h, c.bgra));
        Ok(())
    }
    /// Deal with what threads have to say. True if the window can be shown now.
    fn hear(&mut self) -> bool {
        let mut ready = false;
        while let Ok(n) = self.rx.try_recv() {
            match n {
                News::Folder(all) => {
                    let here = self.path().to_string();
                    if let Some(i) = all.iter().position(|p| p.eq_ignore_ascii_case(&here)) {
                        (self.list, self.on) = (all, i);
                    }
                }
                News::Picture(t, r) if t == self.turn => {
                    ready = true;
                    match r {
                        Ok(all) => {
                            let mut all = all.into_iter().map(|p| Bitmap::new(p.w, p.h, p.bgra));
                            self.picture = all.next();
                            self.less = all.collect();
                        }
                        Err(_) => self.failed(Kind::Picture),
                    }
                }
                News::Film(t, r) if t == self.turn => {
                    if r.and_then(|f| self.play_film(f)).is_err() {
                        ready = true;
                        self.failed(self.kind);
                    }
                }
                News::Said(Said::Opened(t, size)) if t == self.turn => {
                    ready = true;
                    self.film = size;
                    if self.kind == Kind::Video && size.is_none() {
                        self.failed(Kind::Video);
                        continue;
                    }
                    let from = if self.kind == Kind::Video { self.prefs.place(self.path()) } else { 0.0 };
                    if let Some(p) = &self.player {
                        if from > 0.0 {
                            p.seek(from);
                        }
                        p.speed(self.speed);
                        p.play(true);
                    }
                    self.touch();
                }
                News::Said(Said::Failed(t)) if t == self.turn => {
                    ready = true;
                    self.failed(self.kind);
                }
                News::Said(Said::Ended(t)) if t == self.turn && !self.step(1) => self.touch(),
                News::Said(Said::Next) => _ = self.step(1),
                News::Said(Said::Previous) => self.back(),
                _ => {}
            }
        }
        self.dirty = (true, true);
        ready
    }
    /// To the beginning first, and from there to the one before.
    fn back(&mut self) {
        match &self.player {
            Some(p) if self.kind != Kind::Picture && (p.time().0 > 4.0 || self.on == 0) => p.seek(0.0),
            _ => _ = self.step(-1),
        }
    }
    fn seek(&self, by: f64) {
        if let Some(p) = &self.player {
            p.seek(p.time().0 + by);
        }
    }
    fn loud(&mut self, volume: f32, muted: bool) {
        (self.prefs.volume, self.prefs.muted) = (volume.clamp(0.0, 1.0), muted);
        if let Some(p) = &self.player {
            p.loud(self.prefs.volume, muted || testing());
        }
        self.dirty.1 = true;
    }
    fn zoom(&mut self, by: f32, at: (f32, f32)) {
        if let (Kind::Picture, Some(n)) = (self.kind, self.natural()) {
            self.view.zoom(by, at, n, self.size);
            self.dirty = (true, true);
        }
    }
    /// A line that is being drawn along, by where the pointer is.
    fn slide(&mut self, d: Do, x: f32) {
        let Some(r) = self.spots.iter().find(|s| s.act == d).map(|s| s.r) else { return };
        let v = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        match (d, &self.player) {
            (Do::Seek, Some(p)) => p.seek(p.time().1 * v as f64),
            (Do::Volume, _) => self.loud(v, false),
            _ => {}
        }
        self.dirty.1 = true;
    }
    fn publish(&self) {
        let k = self.k;
        let px = |r: Rect| r.scale(k);
        let role = |d: Do| match d {
            Do::Mute => Role::Toggle(self.prefs.muted),
            Do::Full => Role::Toggle(self.full.is_some()),
            Do::Small => Role::Toggle(self.small.is_some()),
            _ => Role::Button,
        };
        let things = self.spots.iter().enumerate().map(|(i, s)| Thing { id: uia::number(1, i), name: s.name.clone(), role: role(s.act), r: px(s.r) }).collect();
        let mut o = POINT::default();
        let _ = unsafe { ClientToScreen(self.h, &mut o) };
        let name = if self.artist.is_empty() { self.title.clone() } else { format!("{}, {}", self.title, self.artist) };
        uia::show(util::id(self.h), (o.x, o.y), vec![(1, self.oops.clone().unwrap_or(name), px(rect(0.0, 0.0, self.size.0, self.size.1)), things)], self.ring.map(|i| uia::number(1, i)));
    }
}
fn smaller(p: Pixels) -> Vec<Pixels> {
    let mut all = vec![p];
    while let Some(p) = all.last().filter(|p| p.w.max(p.h) > 2048) {
        all.push(p.shrink(p.w / 2, p.h / 2));
    }
    all
}

fn wake(h: isize) {
    let _ = unsafe { PostMessageW(Some(hwnd(h)), NEWS, WPARAM(0), LPARAM(0)) };
}
/// Everything that is left to do once a message is dealt with.
fn settle(h: HWND) {
    let Some((title, awake, dirty)) = with(|w| {
        let _ = w.reveal(w.wants());
        (w.title.clone(), w.kind == Kind::Video && w.playing(), w.dirty.0 || w.dirty.1)
    }) else {
        return;
    };
    unsafe {
        let mut now = [0u16; 512];
        let n = GetWindowTextW(h, &mut now) as usize;
        if String::from_utf16_lossy(&now[..n]) != title {
            let _ = SetWindowTextW(h, &HSTRING::from(title));
        }
        // The screen stays on while there is something to watch.
        SetThreadExecutionState(if awake { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
        if dirty {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
}

/// The window takes the shape of what it shows, in the middle of the screen it is on.
fn shape(h: HWND) {
    let Some((kind, natural, k)) = with(|w| (w.kind, w.natural(), w.k)) else { return };
    unsafe {
        let (mut m, mut wr, mut cr) = (MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() }, RECT::default(), RECT::default());
        if !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() || GetWindowRect(h, &mut wr).is_err() || GetClientRect(h, &mut cr).is_err() {
            return;
        }
        let r = m.rcWork;
        let (sw, sh) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let (w, hh) = match natural {
            Some((nw, nh)) => {
                let most = (sw * 0.8, sh * 0.8);
                let (w, hh) = play::fit((nw, nh), most);
                let (w, hh) = if w > nw * k { (nw * k, nh * k) } else { (w, hh) };
                (w.max(480.0 * k), hh.max(300.0 * k))
            }
            None if kind == Kind::Sound => (420.0 * k, 520.0 * k),
            None => (640.0 * k, 400.0 * k),
        };
        // The frame that cannot be seen.
        let frame = ((wr.right - wr.left) - cr.right, (wr.bottom - wr.top) - cr.bottom);
        let (w, hh) = (w.round() as i32 + frame.0, hh.round() as i32 + frame.1);
        let (x, y) = (r.left + (sw as i32 - w) / 2, r.top + (sh as i32 - hh) / 2);
        let _ = SetWindowPos(h, None, x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
    }
}
/// Show the window, if it is not there yet.
fn appear(h: HWND) {
    if with(|w| std::mem::replace(&mut w.open, true)) != Some(false) {
        return;
    }
    unsafe {
        let _ = KillTimer(Some(h), SHOW);
        shape(h);
        if !testing() {
            let _ = ShowWindow(h, SW_SHOWNORMAL);
            util::foreground(h);
        }
    }
    with(|w| w.touch());
}
/// Windows turns down the first wish of a program in the background, and says that it went well. So look, and ask again.
fn on_top(h: HWND, yes: bool) {
    let set = |yes: bool| unsafe { SetWindowPos(h, Some(if yes { HWND_TOPMOST } else { HWND_NOTOPMOST }), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    for _ in 0..4 {
        let _ = set(yes);
        if (unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0) == yes {
            return;
        }
        // It believes that it is there already, until it is sent the other way.
        let _ = set(!yes);
    }
}
/// A small window in the corner that stays on top, and back.
fn small(h: HWND) {
    if with(|w| w.full.is_some()) == Some(true) {
        act(h, Do::Full);
    }
    unsafe {
        if let Some(p) = with(|w| w.small.take()).flatten() {
            on_top(h, false);
            let _ = SetWindowPlacement(h, &p);
            return;
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowPlacement(h, &mut p).is_err() || !GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            return;
        }
        let Some((natural, k)) = with(|w| {
            w.small = Some(p);
            (w.natural(), w.k)
        }) else {
            return;
        };
        if IsZoomed(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let (w, hh) = natural.map_or((420.0, 190.0), |n| play::fit(n, (480.0, 360.0)));
        let (w, hh) = ((w.max(SMALLEST.0) * k) as i32, (hh.max(SMALLEST.1) * k) as i32);
        let (r, gap) = (m.rcWork, (16.0 * k) as i32);
        let _ = SetWindowPos(h, None, r.right - w - gap, r.bottom - hh - gap, w, hh, SWP_NOZORDER | SWP_NOACTIVATE);
        on_top(h, true);
    }
}

fn act(h: HWND, d: Do) {
    with(|w| w.touch());
    match d {
        Do::Play => {
            _ = with(|w| {
                let Some(p) = &w.player else { return };
                let on = w.playing();
                let (at, all) = p.time();
                if !on && all > 0.0 && at > all - 0.3 {
                    p.seek(0.0);
                }
                p.play(!on);
            })
        }
        Do::Step(-1) => _ = with(|w| w.back()),
        Do::Step(n) => _ = with(|w| w.step(n)),
        Do::Mute => _ = with(|w| w.loud(w.prefs.volume, !w.prefs.muted)),
        Do::Speed(by) => {
            _ = with(|w| {
                w.speed = play::speed(w.speed, by);
                if let Some(p) = &w.player {
                    p.speed(w.speed);
                }
            })
        }
        Do::Full => {
            let was = with(|w| w.full.take()).flatten();
            // What comes out of the small window is no longer small.
            if was.is_none() && with(|w| w.small.is_some()) == Some(true) {
                small(h);
            }
            fill(h, was, |p| _ = with(|w| w.full = Some(p)));
        }
        Do::Small => small(h),
        Do::Zoom(larger) => _ = with(|w| w.zoom(if larger { 1.25 } else { 0.8 }, (w.size.0 / 2.0, w.size.1 / 2.0))),
        Do::Whole => {
            _ = with(|w| {
                let Some(n) = w.natural() else { return };
                let middle = (w.size.0 / 2.0, w.size.1 / 2.0);
                match w.view.scale {
                    None => w.zoom(1.0 / w.view.scale(n, w.size), middle),
                    Some(_) => w.view = View::default(),
                }
            })
        }
        Do::Elsewhere => {
            if let Some(path) = with(|w| w.path().to_string()) {
                util::thread("open", move || _ = util::run(&path, "", false));
            }
        }
        Do::Minimize => _ = unsafe { ShowWindow(h, SW_MINIMIZE) },
        Do::Close => _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) },
        // By keyboard these are done with the arrows.
        Do::Seek | Do::Volume => {}
    }
    with(|w| w.dirty = (true, true));
    settle(h);
}
fn key(h: HWND, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
    let Some((kind, ring, full, small)) = with(|w| (w.kind, w.ring.and_then(|i| w.spots.get(i)).map(|s| s.act), w.full.is_some(), w.small.is_some())) else { return false };
    let picture = kind == Kind::Picture;
    let back_and_forth = |by: f64| {
        with(|w| {
            w.seek(by);
            w.touch();
            w.dirty.1 = true;
        });
        settle(h);
    };
    let louder = |by: f32| {
        with(|w| {
            w.touch();
            w.loud(w.prefs.volume + by, false);
        });
        settle(h);
    };
    let d = match k {
        VK_TAB => {
            with(|w| {
                w.touch();
                let n = w.spots.len().max(1);
                w.ring = Some(w.ring.map_or(if shift { n - 1 } else { 0 }, |i| if shift { i + n - 1 } else { i + 1 } % n));
                w.dirty = (true, true);
                let _ = w.paint();
                w.publish();
                if let Some(i) = w.ring {
                    uia::moved_to(util::id(h), uia::number(1, i));
                }
            });
            settle(h);
            return true;
        }
        VK_RETURN | VK_SPACE if ring.is_some_and(|d| !matches!(d, Do::Seek | Do::Volume)) => ring.unwrap(),
        VK_ESCAPE if with(|w| w.ring.take().is_some()) == Some(true) => {
            with(|w| w.dirty = (true, true));
            settle(h);
            return true;
        }
        VK_ESCAPE if full => Do::Full,
        VK_ESCAPE if small => Do::Small,
        VK_W if ctrl => Do::Close,
        VK_F | VK_F11 | VK_RETURN => Do::Full,
        VK_SPACE | VK_RIGHT if picture => Do::Step(1),
        VK_LEFT if picture => Do::Step(-1),
        VK_SPACE | VK_K => Do::Play,
        VK_LEFT | VK_RIGHT => {
            back_and_forth(if k == VK_LEFT { -5.0 } else { 5.0 } * if ctrl { 6.0 } else { 1.0 });
            return true;
        }
        VK_UP | VK_DOWN if !picture => {
            louder(if k == VK_UP { 0.05 } else { -0.05 });
            return true;
        }
        VK_M if !picture => Do::Mute,
        VK_T if !picture => Do::Small,
        VK_NEXT | VK_N => Do::Step(1),
        VK_PRIOR | VK_P => Do::Step(-1),
        VK_ADD | VK_OEM_PLUS if picture => Do::Zoom(true),
        VK_SUBTRACT | VK_OEM_MINUS if picture => Do::Zoom(false),
        VK_ADD | VK_OEM_PLUS => Do::Speed(1),
        VK_SUBTRACT | VK_OEM_MINUS => Do::Speed(-1),
        VK_0 | VK_NUMPAD0 if picture => Do::Whole,
        _ => return false,
    };
    act(h, d);
    true
}

/// Everything of the same kind in the folder, in the order of Explorer.
fn neighbours(path: &str) -> Vec<String> {
    let kind = play::kind(path);
    let Some(dir) = std::path::Path::new(path).parent() else { return vec![] };
    let mut all: Vec<String> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path().to_string_lossy().into_owned()).filter(|p| play::kind(p) == kind).collect();
    all.sort_by(|a, b| folder::compare(a, b));
    all
}
/// Play these from now on. One alone has its folder behind it.
fn take(h: HWND, files: Vec<String>) {
    with(|w| {
        w.leave();
        if let [one] = files.as_slice() {
            let (one, tx, h) = (one.clone(), w.tx.clone(), util::id(h));
            util::thread("folder", move || {
                let _ = tx.send(News::Folder(neighbours(&one)));
                wake(h);
            });
        }
        (w.list, w.on, w.view) = (files, 0, View::default());
        w.start();
    });
    settle(h);
}
/// What was given on the command line, or by another copy. Only what can be played or shown, with its whole path.
fn usable(files: impl Iterator<Item = String>) -> Vec<String> {
    files.filter_map(|f| std::path::absolute(f).ok()).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).filter(|p| play::kind(p).is_some()).collect()
}
/// Give them to the window that already plays something.
fn hand_over(files: &[String]) -> bool {
    unsafe {
        let mut h = HWND::default();
        while let Ok(next) = FindWindowExW(None, Some(h), CLASS, None) {
            h = next;
            if GetPropW(h, PLAYS).is_invalid() {
                continue;
            }
            let text: Vec<u16> = files.join("\n").encode_utf16().collect();
            let data = COPYDATASTRUCT { dwData: 1, cbData: (text.len() * 2) as u32, lpData: text.as_ptr() as _ };
            let (mut pid, mut out) = (0, 0usize);
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut out));
            return out == 1;
        }
    }
    false
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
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
                let (width, full) = with(|w| (w.size.0, w.full.is_some())).unwrap_or_default();
                let hit = match () {
                    _ if y >= 6.0 || full || IsZoomed(h).as_bool() => HTCLIENT,
                    _ if x < 12.0 => HTTOPLEFT,
                    _ if x > width - 12.0 => HTTOPRIGHT,
                    _ => HTTOP,
                };
                return LRESULT(hit as isize);
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(h) as f32 / 96.0;
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (SMALLEST.0 * k) as i32, y: (SMALLEST.1 * k) as i32 };
                return LRESULT(0);
            }
            WM_SIZE => {
                if w.0 != SIZE_MINIMIZED as usize {
                    with(|w| w.size = ((raw.0 & 0xffff).max(1) as f32 / k, (raw.1 & 0xffff).max(1) as f32 / k));
                    let _ = InvalidateRect(Some(h), None, false);
                }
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
                        w.dirty = (true, true);
                    }
                    if uia::listening() {
                        w.publish();
                    }
                });
            }
            WM_MOUSEMOVE => {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                let carry = with(|w| {
                    // Windows also sends this when nothing has moved.
                    if std::mem::replace(&mut w.over, (x, y)) == (x, y) {
                        return false;
                    }
                    w.touch();
                    w.dirty.1 = true;
                    match w.press {
                        Press::Spot(d @ (Do::Seek | Do::Volume)) => w.slide(d, x),
                        Press::Ground(from, true) => {
                            if let Some(n) = w.natural() {
                                w.view.pan((x - from.0, y - from.1), n, w.size);
                            }
                            w.press = Press::Ground((x, y), true);
                            w.dirty.0 = true;
                        }
                        Press::Ground(from, false) if (x - from.0).hypot(y - from.1) > 4.0 && w.full.is_none() => {
                            w.press = Press::None;
                            return true;
                        }
                        _ => {}
                    }
                    false
                });
                if carry == Some(true) {
                    // Anywhere on the picture takes the window along, and Windows does the rest.
                    let _ = ReleaseCapture();
                    SendMessageW(h, WM_SYSCOMMAND, Some(WPARAM((SC_MOVE | HTCAPTION) as usize)), None);
                }
                settle(h);
            }
            WM_SETCURSOR if l.0 as u32 & 0xffff == HTCLIENT => {
                let hide = with(|w| !w.shown && w.full.is_some()) == Some(true);
                SetCursor(if hide { None } else { LoadCursorW(None, IDC_ARROW).ok() });
                return LRESULT(1);
            }
            WM_MOUSELEAVE => {
                with(|w| {
                    if w.press == Press::None {
                        w.over = (-1.0, -1.0);
                        w.touched = Instant::now().checked_sub(REST).unwrap_or(w.touched);
                        w.dirty.1 = true;
                    }
                });
                settle(h);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let _ = SetFocus(Some(h));
                let twice = with(|w| {
                    w.over = (x, y);
                    w.touch();
                    w.ring = None;
                    w.dirty.1 = true;
                    let on = w.spots.iter().find(|s| s.r.contains(x, y)).map(|s| s.act);
                    w.press = match on {
                        Some(d) => Press::Spot(d),
                        None => Press::Ground((x, y), w.view.scale.is_some() && w.kind == Kind::Picture),
                    };
                    if let Some(d @ (Do::Seek | Do::Volume)) = on {
                        w.slide(d, x);
                    }
                    on.is_none() && m == WM_LBUTTONDBLCLK
                });
                SetCapture(h);
                if twice == Some(true) {
                    let _ = ReleaseCapture();
                    act(h, Do::Full);
                }
                settle(h);
            }
            WM_LBUTTONUP => {
                let d = with(|w| match std::mem::replace(&mut w.press, Press::None) {
                    Press::Spot(d) => w.spots.iter().find(|s| s.r.contains(x, y) && s.act == d).map(|s| s.act),
                    _ => None,
                });
                let _ = ReleaseCapture();
                match d.flatten() {
                    Some(d) => act(h, d),
                    None => settle(h),
                }
            }
            WM_CAPTURECHANGED => {
                with(|w| w.press = Press::None);
                settle(h);
            }
            // The other way round.
            WM_RBUTTONUP => {
                if with(|w| w.spots.iter().any(|s| s.r.contains(x, y) && s.act == Do::Speed(1))) == Some(true) {
                    act(h, Do::Speed(-1));
                }
            }
            WM_XBUTTONUP => {
                act(h, Do::Step(if w.0 >> 16 & 1 == 1 { -1 } else { 1 }));
                return LRESULT(1);
            }
            WM_MOUSEWHEEL => {
                let by = (w.0 >> 16) as i16 as f32 / 120.0;
                let mut p = POINT { x: raw.0, y: raw.1 };
                let _ = ScreenToClient(h, &mut p);
                with(|w| {
                    w.touch();
                    match w.kind {
                        Kind::Picture => w.zoom(1.2f32.powf(by), (p.x as f32 / k, p.y as f32 / k)),
                        _ => w.loud(w.prefs.volume + by * 0.05, false),
                    }
                });
                settle(h);
            }
            WM_KEYDOWN => {
                if !key(h, VIRTUAL_KEY(w.0 as u16), down(VK_CONTROL), down(VK_SHIFT)) {
                    return DefWindowProcW(h, m, w, l);
                }
            }
            NEWS => {
                if with(|w| w.hear()) == Some(true) {
                    appear(h);
                }
                settle(h);
            }
            WM_TIMER => match w.0 {
                TICK => {
                    let hid = with(|w| {
                        // Only what can be seen has to be right.
                        w.dirty.1 |= w.shown && w.playing();
                        let was = w.shown;
                        let _ = w.reveal(w.wants());
                        was && !w.shown && w.full.is_some()
                    });
                    if hid == Some(true) {
                        // The pointer goes with them, and not only when it moves next.
                        SetCursor(None);
                    }
                    settle(h);
                }
                FADE => {
                    let more = with(|w| [&w.pill.0, &w.head.0].iter().any(|g| matches!(g.tick(Instant::now()), Ok(Some(_)))));
                    if more != Some(true) {
                        let _ = KillTimer(Some(h), FADE);
                    }
                }
                SHOW => appear(h),
                _ => {}
            },
            WM_COPYDATA => {
                let d = &*(l.0 as *const COPYDATASTRUCT);
                if d.dwData != 1 || d.lpData.is_null() || d.cbData > 1 << 20 {
                    return LRESULT(0);
                }
                // Not every sender takes care that it lies evenly.
                let bytes = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
                let text = String::from_utf16_lossy(&bytes.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect::<Vec<_>>());
                let files = usable(text.lines().map(String::from));
                if files.is_empty() {
                    return LRESULT(0);
                }
                take(h, files);
                if !testing() {
                    if IsIconic(h).as_bool() {
                        let _ = ShowWindow(h, SW_RESTORE);
                    }
                    util::foreground(h);
                }
                return LRESULT(1);
            }
            WM_ACTIVATE | WM_SETTINGCHANGE => {
                if m == WM_SETTINGCHANGE || w.0 & 0xffff != 0 {
                    let (_, new) = look();
                    with(|w| {
                        if w.look != new {
                            w.look = new;
                            let _ = w.style();
                        }
                    });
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
                    let crate::win::Ev::Ask(_, id, Ask::Press) = e else { continue };
                    if let Some(d) = with(|w| w.spots.get(uia::number_of(id).1).map(|s| s.act)).flatten() {
                        act(h, d);
                    }
                }
            }
            WM_QUERYENDSESSION => {
                keep();
                return LRESULT(1);
            }
            WM_CLOSE => {
                let _ = ShowWindow(h, SW_HIDE);
                keep();
                PostQuitMessage(0);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    LRESULT(0)
}
/// Remember how loud it is and where the videos were left. A window with pictures has nothing to say about that.
fn keep() {
    let p = with(|w| {
        w.leave();
        w.player.is_some().then(|| w.prefs.clone())
    });
    if let Some(p) = p.flatten() {
        let _ = store::save(&crate::app::file("player.json"), &p);
    }
}

/// Comes back when the window is closed, or at once if another one plays them.
pub fn run(files: &[String]) -> Result<()> {
    let files = usable(files.iter().cloned());
    let Some(first) = files.first() else { return Err(ERROR_FILE_NOT_FOUND.into()) };
    if play::kind(first) != Some(Kind::Picture) && hand_over(&files) {
        return Ok(());
    }
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        let h = open_window(files)?;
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
    uia::forget(util::id(h));
    let _ = unsafe { RemovePropW(h, PLAYS) };
    drop(WIN.take());
    let _ = unsafe { DestroyWindow(h) };
}
fn open_window(files: Vec<String>) -> Result<HWND> {
    let (cfg, l) = look();
    smooth_core::i18n::set_language(smooth_core::i18n::resolve(&cfg.general.language, util::system_look().language));
    let gfx = Gfx::new()?;
    gfx.shared.set_locale(smooth_core::i18n::tag());
    if !cfg.look.font.is_empty() {
        gfx.shared.set_family(&cfg.look.font);
    }
    unsafe {
        let hi = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: hi.into(),
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: LoadIconW(Some(hi.into()), PCWSTR(1 as _)).unwrap_or_default(),
            ..Default::default()
        });
        // On the screen with the pointer.
        let (at, all) = (util::cursor(), util::monitors());
        let screen = all.iter().find(|m| (m.x..m.x + m.w).contains(&at.0) && (m.y..m.y + m.h).contains(&at.1)).or(all.first());
        let (x, y) = screen.map_or((100, 100), |m| (m.x + m.w / 4, m.y + m.h / 4));
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, CLASS, w!("Lasur"), WS_OVERLAPPEDWINDOW, x, y, 640, 400, None, None, Some(hi.into()), None)?;
        for (what, value) in [(DWMWA_USE_HOSTBACKDROPBRUSH, 1u32), (DWMWA_USE_IMMERSIVE_DARK_MODE, l.1 as u32), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32)] {
            let _ = DwmSetWindowAttribute(h, what, &value as *const _ as _, 4);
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
        let piece = || -> Result<(Glass, Layer)> {
            let (g, ink) = (Glass::new(&gfx, size)?, gfx.layer()?);
            // It lies on the video, which the live backdrop of Windows does not see.
            g.over()?;
            g.content.Children()?.InsertAtTop(&ink.visual)?;
            Ok((g, ink))
        };
        let (glass, black, stage, still) = (Glass::new(&gfx, size)?, gfx.compositor.CreateSpriteVisual()?, gfx.compositor.CreateSpriteVisual()?, gfx.layer()?);
        black.SetBrush(&gfx.compositor.CreateColorBrushWithColor(windows::UI::Color { A: 255, ..Default::default() })?)?;
        let (pill, head) = (piece()?, piece()?);
        let kids = root.Children()?;
        kids.InsertAtTop(&glass.root)?;
        for v in [&black, &stage, &still.visual] {
            kids.InsertAtTop(v)?;
        }
        kids.InsertAtTop(&pill.0.root)?;
        kids.InsertAtTop(&head.0.root)?;
        let (tx, rx) = channel();
        let mut w = Win {
            h,
            gfx,
            _target: target,
            glass,
            black,
            stage,
            still,
            pill,
            head,
            tx,
            rx,
            player: None,
            kind: files.first().and_then(|f| play::kind(f)).unwrap_or(Kind::Video),
            list: vec![],
            on: 0,
            turn: 0,
            title: String::new(),
            artist: String::new(),
            film: None,
            picture: None,
            less: vec![],
            view: View::default(),
            oops: None,
            speed: 1.0,
            prefs: store::load(&crate::app::file("player.json")),
            k,
            size: (size.0 / k, size.1 / k),
            placed: Default::default(),
            pal: colours(&l, WALL),
            look: l,
            spots: vec![],
            dirty: (true, true),
            over: (-1.0, -1.0),
            press: Press::None,
            ring: None,
            touched: Instant::now(),
            shown: false,
            full: None,
            small: None,
            open: false,
        };
        w.style()?;
        w.glass.show()?;
        w.paint()?;
        WIN.set(Some(w));
        SetTimer(Some(h), TICK, 250, None);
        SetTimer(Some(h), SHOW, 1500, None);
        take(h, files);
        Ok(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::StationsAndDesktops::*;

    fn until(what: &str, f: impl Fn() -> bool) {
        let since = Instant::now();
        while !f() {
            assert!(since.elapsed() < Duration::from_secs(12), "waited too long: {what}; {:?}", with(|w| (w.path().to_string(), w.oops.clone(), w.film, w.player.as_ref().map(|p| p.time()))));
            let mut m = MSG::default();
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&m) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn press(h: HWND, k: VIRTUAL_KEY) {
        unsafe { SendMessageW(h, WM_KEYDOWN, Some(WPARAM(k.0 as usize)), None) };
    }
    fn name() -> String {
        with(|w| w.path().rsplit('\\').next().unwrap().to_string()).unwrap()
    }
    fn paint() {
        with(|w| {
            w.dirty = (true, true);
            w.paint().unwrap();
            w.publish();
        });
    }
    fn click(h: HWND, d: Do, far: f32) {
        paint();
        let (r, k) = with(|w| (w.spots.iter().find(|s| s.act == d).unwrap_or_else(|| panic!("no {d:?}")).r, w.k)).unwrap();
        let l = LPARAM((((r.cy() * k) as isize) << 16) | ((r.x + r.w * far) * k) as isize);
        unsafe {
            SendMessageW(h, WM_LBUTTONDOWN, None, Some(l));
            SendMessageW(h, WM_LBUTTONUP, None, Some(l));
        }
    }
    /// On a desktop of its own that nobody sees, and without a sound.
    fn hidden(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(move || unsafe {
            let d = CreateDesktopW(&HSTRING::from(format!("lasur-player-{}", std::process::id())), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            RoInitialize(RO_INIT_SINGLETHREADED).unwrap();
            let _q = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })
                .unwrap();
            f();
        })
        .join()
        .unwrap();
    }

    #[test]
    fn pictures_are_shown_one_after_the_other() {
        hidden(|| {
            let dir = std::env::temp_dir().join(format!("lasur-player-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for (n, w) in [("2.png", 1200), ("10.png", 30), ("1.png", 60)] {
                image::save_png(&dir.join(n), &Pixels { w, h: 40, bgra: vec![255; w as usize * 160] }).unwrap();
            }
            std::fs::write(dir.join("3.jpg"), "not a picture").unwrap();
            std::fs::write(dir.join("4.txt"), "nothing for us").unwrap();
            let h = open_window(usable([dir.join("2.png").to_string_lossy().into_owned()].into_iter())).unwrap();
            until("the folder and the picture", || with(|w| w.list.len() == 4 && w.picture.is_some()).unwrap());
            assert!(name() == "2.png" && with(|w| w.open).unwrap());
            paint();
            // Larger, moved, and as it was.
            click(h, Do::Zoom(true), 0.5);
            assert!(with(|w| w.view.scale.is_some()).unwrap());
            click(h, Do::Whole, 0.5);
            assert!(with(|w| w.view.scale.is_none()).unwrap());
            // What is broken says so, and the next one is there again.
            press(h, VK_RIGHT);
            until("a word about the broken one", || with(|w| w.oops.is_some()).unwrap());
            paint();
            assert!(name() == "3.jpg" && with(|w| w.spots.iter().any(|s| s.act == Do::Elsewhere)).unwrap());
            click(h, Do::Step(1), 0.5);
            until("the last one", || with(|w| w.picture.as_ref().is_some_and(|b| b.w == 30)).unwrap());
            assert!(name() == "10.png" && with(|w| w.oops.is_none()).unwrap());
            press(h, VK_RIGHT);
            assert_eq!(name(), "10.png");
            // The whole screen, and back to where it was.
            let place = || unsafe {
                let mut r = RECT::default();
                GetWindowRect(h, &mut r).unwrap();
                r
            };
            let was = place();
            press(h, VK_F);
            assert!(with(|w| w.full.is_some()).unwrap() && place() != was);
            press(h, VK_ESCAPE);
            assert!(with(|w| w.full.is_none()).unwrap() && place() == was);
            assert!(usable([dir.join("4.txt").to_string_lossy().into_owned(), "gone.png".into()].into_iter()).is_empty());
            close(h);
            let _ = std::fs::remove_dir_all(&dir);
        });
    }

    /// How long a picture of 48 megapixels takes to draw on the whole screen.
    #[test]
    #[ignore]
    fn drawing_is_quick() {
        hidden(|| {
            let gfx = Gfx::new().unwrap();
            let size = (8000.0, 6000.0);
            let begun = Instant::now();
            let all: Vec<_> = smaller(Pixels { w: 8000, h: 6000, bgra: (0..8000 * 6000 * 4u32).map(|i| (i * 7 % 251) as u8).collect() }).into_iter().map(|p| Bitmap::new(p.w, p.h, p.bgra)).collect();
            println!("0: {} sizes in {:?}", all.len(), begun.elapsed());
            for zoom in [1.0, 2.0, 3.0, 8.0] {
                let mut v = View::default();
                v.zoom(zoom, (700.0, 700.0), size, (2560.0, 1440.0));
                let r = v.place(size, (2560.0, 1440.0));
                let b = all.iter().rev().find(|b| b.w as f32 >= r.w).unwrap_or(&all[0]);
                let time = || {
                    let s = Instant::now();
                    gfx.offscreen(2560, 1440, 1.0, |p| p.image_fit(b, r, 1.0)).unwrap();
                    s.elapsed()
                };
                println!("{zoom}: {} wide {:?} {:?} {:?}", b.w, time(), time(), time());
            }
        });
    }

    /// Needs a folder in `MEDIA` with a.mp4 and b.mp4 of at least 30 seconds, c.mp3, extra\bild.jpg and d.mkv that Windows cannot show.
    #[test]
    #[ignore]
    fn videos_play() {
        let dir = std::env::var("MEDIA").unwrap();
        let home = std::env::temp_dir().join(format!("lasur-player-home-{}", std::process::id()));
        std::env::set_var("SMOOTH_HOME", &home);
        hidden(move || {
            let file = |n: &str| usable([format!("{dir}\\{n}")].into_iter());
            let now = || with(|w| w.player.as_ref().map_or(0.0, |p| p.time().0)).unwrap();
            let playing = || with(|w| w.playing()).unwrap();
            let h = open_window(file("a.mp4")).unwrap();
            until("the video", || with(|w| w.film.is_some() && w.open).unwrap() && now() > 0.5);
            assert!(with(|w| w.list.len()).unwrap() == 3, "{:?}", with(|w| w.list.clone()));
            press(h, VK_SPACE);
            until("a pause", || !playing());
            assert!(with(|w| w.wants()).unwrap());
            click(h, Do::Seek, 0.5);
            until("the middle", || (now() - 15.0).abs() < 2.0);
            click(h, Do::Play, 0.5);
            until("it goes on", || playing() && now() > 15.5);
            click(h, Do::Speed(1), 0.5);
            click(h, Do::Volume, 0.25);
            assert!(with(|w| w.speed == 1.25 && (w.prefs.volume - 0.25).abs() < 0.05).unwrap());
            // It takes a moment to get up to speed.
            let s = Instant::now();
            until("a second", || s.elapsed().as_secs_f64() > 1.0);
            let (t, s) = (now(), Instant::now());
            until("two seconds", || s.elapsed().as_secs_f64() > 2.0);
            let fast = (now() - t) / s.elapsed().as_secs_f64();
            assert!((1.1..1.4).contains(&fast), "{fast}");
            // The controls go by themselves once nothing moves.
            until("a free view", || with(|w| !w.shown).unwrap());
            // A small window on top, and back.
            press(h, VK_T);
            assert!(unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0);
            paint();
            press(h, VK_T);
            assert!(unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 == 0);
            // The next one, and back to where this one was left.
            let left = now();
            press(h, VK_N);
            until("the next", || name() == "b.mp4" && with(|w| w.film.is_some()).unwrap() && now() > 0.3);
            press(h, VK_P);
            until("the first again", || name() == "a.mp4" && with(|w| w.film.is_some()).unwrap() && now() > left - 1.0);
            // At the end the next one comes by itself.
            with(|w| w.player.as_ref().unwrap().seek(29.0));
            until("the next by itself", || name() == "b.mp4" && with(|w| w.film.is_some()).unwrap() && now() > 0.3);
            // Another copy hands over a song, and then a video nobody can show.
            assert!(hand_over(&file("c.mp3")));
            until("the song", || name() == "c.mp3" && playing() && now() > 0.3);
            paint();
            assert!(with(|w| w.title == "A title" && w.artist == "Somebody" && w.picture.is_some()).unwrap(), "{:?}", with(|w| (w.title.clone(), w.artist.clone(), w.picture.is_some())));
            // A picture after a song ends the song.
            let both = [file("c.mp3"), file("extra\\bild.jpg")].concat();
            take(h, both);
            until("the song again", || playing() && now() > 0.3);
            press(h, VK_N);
            until("the picture", || with(|w| w.kind == Kind::Picture && w.picture.is_some()).unwrap() && !playing());
            paint();
            take(h, file("d.mkv"));
            until("a word about it", || with(|w| w.oops.is_some()).unwrap());
            paint();
            keep();
            close(h);
            let _ = std::fs::remove_dir_all(&home);
        });
    }
}
