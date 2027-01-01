//! Our own window for files, in place of the one of Explorer. Every window is a process of its own: it knows nothing of the bar,
//! and nothing that a program adds to the menus of files can take the bar down with it.
//!
//! `pane` is what it knows, `paint` what it looks like, and here is what Windows wants from a window. Menus, dragging and
//! questions run a loop of their own, so nothing is held on to while they do: see `with`.
pub mod paint;
pub mod pane;

use crate::ui::Role;
use crate::uia::{self, Ask, Thing};
use pane::*;
use smooth_compose::{Backdrop, Gfx, Glass, GlassStyle, Layer, Shape};
use smooth_core::color::{Color, Palette};
use smooth_core::config::{Config, Glass as Kind, Theme};
use smooth_core::files::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, store, Rect};
use smooth_platform::fileops::{self, Job};
use smooth_platform::folder::{self, Entry, Id, Watch};
use smooth_platform::util::{self, hwnd, SystemLook};
use smooth_platform::{clipboard, desk, drag, rename};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::AddClipboardFormatListener;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::*;
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::UI::Composition::ContainerVisual;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows_numerics::{Vector2, Vector3};

const NEWS: u32 = WM_APP + 1;
const CHANGED: u32 = WM_APP + 2;
const TYPED: u32 = WM_APP + 3;
/// Timers: look for what was typed, read the folder again, go on with a frame that is drawn, and is everything done?
const SEARCH: usize = 1;
const AGAIN: usize = 2;
const FRAME: usize = 3;
const LEAVE: usize = 4;
const SMALLEST: (f32, f32) = (460.0, 320.0);
const CLASS: PCWSTR = w!("LeisteFiles");

/// There is something to hear.
pub fn wake(window: isize) {
    if window != 0 {
        let _ = unsafe { PostMessageW(Some(hwnd(window)), NEWS, WPARAM(0), LPARAM(0)) };
    }
}

/// What a text box is open for.
enum For {
    /// The first one is where the name stands; the others get the same one with a number.
    Name(Vec<Entry>),
    Address,
    Search,
}
enum Press {
    None,
    /// `alone`: it was chosen together with others, and will be alone if this was only a click.
    File(usize, (f32, f32), bool),
    Band((f32, f32), HashSet<Id>),
    /// How far below the upper end of the thumb.
    Thumb(f32),
    /// The same for the one below the columns.
    Side(f32),
    /// The edge of a column: where it was taken, and how wide the column was.
    Edge(usize, f32, f32),
    Head(usize, (f32, f32)),
    Spot(Do),
}
/// What came of a message and has to wait until nothing is held any more.
enum Then {
    Do(Do),
    Open,
    Drag,
}
pub type Look = (smooth_core::config::Look, bool, bool, bool);

struct Win {
    pane: Pane,
    gfx: Rc<Gfx>,
    _target: DesktopWindowTarget,
    glass: Glass,
    chrome: Layer,
    list: Layer,
    pop: Layer,
    /// What has to be painted: everything around the files, and the files.
    dirty: (bool, bool),
    size: (f32, f32, f32),
    look: Look,
    wall: Color,
    press: Press,
    /// Which place and which file the pointer is on.
    hot: (Option<usize>, Option<usize>),
    watch: Option<(Id, Watch)>,
    typing: Option<(isize, For)>,
    find: (String, Instant),
    /// What was there before "New" was chosen in the menu of Windows.
    before: Option<(HashSet<Id>, Instant)>,
    title: String,
    full: Option<WINDOWPLACEMENT>,
    focus: Option<usize>,
}
thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
}
/// Nothing in here may wait for a message, open a menu or move the window.
fn with<T>(f: impl FnOnce(&mut Win) -> T) -> Option<T> {
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

pub fn look() -> (Config, Look) {
    let (cfg, sys): (_, SystemLook) = (Config::load(&crate::app::file("config.toml")), util::system_look());
    let dark = match cfg.look.theme {
        Theme::Dark => true,
        Theme::Light => false,
        Theme::Auto => sys.dark,
    };
    folder::PLAYS.store(cfg.general.player, SeqCst);
    let solid = !sys.transparency || cfg.look.glass == Kind::Solid;
    let look = (cfg.look.clone(), dark, solid, cfg.bar.black);
    (cfg, look)
}
/// More of the colour than the bar has, as there is much more to read.
pub fn colours(l: &Look, wall: Color) -> Palette {
    let accent = match l.0.accent.as_str() {
        "windows" => util::system_look().accent.map(|c| smooth_core::color::readable(smooth_core::color::rgb(c))),
        c => Color::parse(c),
    };
    let mut p = crate::state::colours(l.3, l.1, accent.unwrap_or(wall), &l.0);
    for t in [&mut p.tint.0, &mut p.tint.1] {
        t.a = t.a.max(0.72);
    }
    p
}

impl Win {
    fn style(&mut self) -> Result<()> {
        self.wall = self.pane.wall;
        self.pane.pal = colours(&self.look, self.wall);
        let backdrop = if self.look.2 || self.look.3 { Backdrop::Solid } else { Backdrop::Live };
        self.glass.style(&GlassStyle::new(&self.gfx, backdrop, self.pane.k, 0.0, 0.0)?, &self.pane.pal)?;
        self.dirty = (true, true);
        Ok(())
    }
    fn paint(&mut self) -> Result<bool> {
        let k = self.pane.k;
        let (w, h) = self.pane.size;
        if self.size != (w, h, k) {
            self.size = (w, h, k);
            self.dirty = (true, true);
            self.pane.limit();
            self.glass.resize_overlay(w * k, h * k)?;
            self.glass.move_to(Shape { rect: rect(0.0, 0.0, w * k, h * k), radius: if self.pane.maximized { 0.0 } else { 8.0 * k } }, None)?;
        }
        if self.wall != self.pane.wall {
            self.style()?;
        }
        let moving = self.pane.glide();
        let (chrome, list) = std::mem::take(&mut self.dirty);
        let pane = &mut self.pane;
        if chrome {
            self.chrome.paint(w, h, k, |p| pane.chrome(p))?;
            self.pop.visual.SetIsVisible(pane.pop.is_some())?;
            if let Some((_, r)) = pane.pop {
                self.pop.paint(r.w, r.h, k, |p| pane.menu(p))?;
                self.pop.visual.SetOffset(Vector3 { X: (r.x * k).round(), Y: (r.y * k).round(), Z: 0.0 })?;
            }
        }
        if list || moving {
            let a = pane.areas().list;
            self.list.paint(a.w.max(1.0), a.h.max(1.0), k, |p| pane.list(p))?;
            self.list.visual.SetOffset(Vector3 { X: (a.x * k).round(), Y: (a.y * k).round(), Z: 0.0 })?;
        }
        Ok(moving)
    }

    fn pressed(&mut self, x: f32, y: f32, double: bool, ctrl: bool, shift: bool) -> Option<Then> {
        self.dirty = (true, true);
        let p = &mut self.pane;
        p.ring = None;
        if let Some((i, edge)) = p.head_at(x, y) {
            if edge && double {
                return Some(Then::Do(Do::Fit(Some(i))));
            }
            self.press = if edge { Press::Edge(i, x, p.columns()[i].w) } else { Press::Head(i, (x, y)) };
            return None;
        }
        if let Some(s) = p.spot_at(x, y) {
            self.press = Press::Spot(s.act);
            return None;
        }
        if p.pop.take().is_some() {
            return None;
        }
        let a = p.areas();
        let (hit, at) = p.at(x, y);
        let height = p.places().height + 12.0;
        if a.list.contains(x, y) && x > a.list.right() - 12.0 && height > a.list.h {
            let (top, h) = p.thumb();
            let y = y - a.list.y;
            self.press = Press::Thumb(if (top..top + h).contains(&y) { y - top } else { h / 2.0 });
            return self.moved(x, y + a.list.y);
        }
        if let (true, Some((left, w))) = (a.list.contains(x, y) && y > a.list.bottom() - 10.0, p.side_thumb()) {
            let x = x - a.list.x;
            self.press = Press::Side(if (left..left + w).contains(&x) { x - left } else { w / 2.0 });
            return self.moved(x + a.list.x, y);
        }
        if !a.sheet.contains(x, y) {
            return None;
        }
        let chosen = |p: &Pane, i: usize| p.tab().shown(i).is_some_and(|e| p.tab().chosen.contains(&e.id));
        // Beside the name of one that is not chosen a frame can begin: in the details there is no other place for it.
        let beside = hit.is_some_and(|i| !chosen(p, i) && p.beside(i, at.0));
        if let Some(i) = hit {
            if double {
                self.press = Press::None;
                p.choose(i, false, false);
                return Some(Then::Open);
            }
            let alone = chosen(p, i) && !ctrl && !shift;
            if !alone {
                p.choose(i, ctrl, shift);
            }
            if !beside {
                self.press = Press::File(i, (x, y), alone);
                return None;
            }
        } else if !ctrl && !shift {
            p.tab_mut().chosen.clear();
        }
        let had = if ctrl || shift { p.tab().chosen.clone() } else { Default::default() };
        self.press = Press::Band(at, had);
        None
    }
    fn moved(&mut self, x: f32, y: f32) -> Option<Then> {
        let p = &mut self.pane;
        p.over = (x, y);
        let a = p.areas().list;
        match &self.press {
            Press::File(_, from, _) if (x - from.0).hypot(y - from.1) > 5.0 => {
                self.press = Press::None;
                return Some(Then::Drag);
            }
            Press::Band(from, had) => {
                // Beyond the edge the list goes on.
                let by = (y - a.bottom()).max(0.0) + (y - a.y).min(0.0);
                if by != 0.0 {
                    p.scroll(by * 0.5);
                }
                let to = (x - a.x, y - a.y + p.tab().scroll);
                let b = rect(from.0.min(to.0), from.1.min(to.1), (from.0 - to.0).abs(), (from.1 - to.1).abs());
                if b.w.max(b.h) > 4.0 || p.band.is_some() {
                    p.band = Some(b);
                    p.framed(b, had.clone());
                    self.dirty = (true, true);
                }
            }
            Press::Thumb(grip) => {
                let grip = *grip;
                let (_, h) = p.thumb();
                let end = (p.places().height + 12.0 - a.h).max(0.0);
                let to = (y - a.y - grip) / (a.h - h).max(1.0) * end;
                let t = p.tab_mut();
                (t.to, t.scroll) = (to, to);
                p.limit();
                self.dirty.1 = true;
            }
            Press::Side(grip) => {
                let row = a.w - 8.0;
                let all = p.columns().iter().map(|c| c.w).sum::<f32>();
                let w = p.side_thumb().map_or(0.0, |t| t.1);
                p.tab_mut().side = (x - a.x - grip) / (row - w).max(1.0) * (all - row);
                p.limit();
                self.dirty = (true, true);
            }
            Press::Edge(i, from, w) => {
                let (i, w) = (*i, (w + x - from).clamp(Column::WIDTHS.0, Column::WIDTHS.1));
                p.set_columns(|c| c[i].w = w);
                self.dirty = (true, true);
            }
            Press::Head(i, from) => {
                if p.lifted.is_some() || (x - from.0).abs() > 5.0 {
                    p.lifted = Some((*i, x));
                    self.dirty.0 = true;
                }
            }
            _ => {
                let spot = p.spots.iter().rposition(|s| s.r.contains(x, y));
                let file = if p.pop.is_none() { p.at(x, y).0 } else { None };
                self.dirty.0 |= spot != self.hot.0;
                self.dirty.1 |= file != self.hot.1;
                self.hot = (spot, file);
            }
        }
        None
    }
    fn released(&mut self, x: f32, y: f32) -> Option<Then> {
        self.dirty = (true, true);
        let p = &mut self.pane;
        p.band = None;
        let lifted = p.lifted.take();
        match std::mem::replace(&mut self.press, Press::None) {
            Press::Head(i, _) => match (lifted, p.heads_area()) {
                (Some((i, x)), Some(a)) => {
                    let to = slot(&p.columns(), x - a.x + p.tab().side);
                    p.set_columns(|c| put(c, i, to));
                }
                _ => return p.head_at(x, y).filter(|h| h.0 == i).and_then(|_| p.columns().get(i).map(|c| Then::Do(Do::Sort(c.what)))),
            },
            Press::File(i, _, true) => p.choose(i, false, false),
            Press::Spot(d) => return p.spot_at(x, y).filter(|s| s.act == d).map(|s| Then::Do(s.act)),
            Press::Band(..) => p.tell(),
            _ => {}
        }
        None
    }

    /// For screen readers: what stands around the files, and those files that can be seen.
    fn publish(&mut self, h: HWND) {
        let k = self.pane.k;
        let px = |r: Rect| rect(r.x * k, r.y * k, r.w * k, r.h * k);
        let p = &self.pane;
        let all = rect(0.0, 0.0, p.size.0, p.size.1);
        let around = p.spots.iter().enumerate().map(|(i, s)| Thing {
            id: uia::number(1, i),
            name: s.name.clone(),
            role: s.on.map_or(Role::Button, |on| if matches!(s.act, Do::Group | Do::Down | Do::Column(_) | Do::Hidden | Do::Endings) { Role::Toggle(on) } else { Role::Radio(on) }),
            r: px(s.r),
        });
        let (a, t) = (p.areas().list, p.tab());
        let places = p.places().files.into_iter().enumerate().map(|(i, r)| (i, r.offset(a.x, a.y - t.scroll)));
        let files = places.filter(|(_, r)| r.bottom() > a.y && r.y < a.bottom()).filter_map(|(i, r)| {
            let e = t.shown(i)?;
            Some(Thing { id: uia::number(2, i), name: format!("{}, {}", e.name, e.kind), role: Role::Row(t.chosen.contains(&e.id)), r: px(r) })
        });
        let focus = match p.ring {
            Some(i) => Some(uia::number(1, i)),
            None => t.focus.as_ref().and_then(|f| t.place(f)).map(|i| uia::number(2, i)),
        };
        // What lies on top comes first.
        let groups = vec![(2, t.name.clone(), px(a), files.collect()), (1, tr("Files").to_string(), px(all), around.collect())];
        let mut o = POINT::default();
        let _ = unsafe { ClientToScreen(h, &mut o) };
        uia::show(util::id(h), (o.x, o.y), groups, focus);
        if focus != self.focus {
            self.focus = focus;
            if let Some(f) = focus {
                uia::moved_to(util::id(h), f);
            }
        }
    }
}

/// Open another window like this, and nothing more.
fn another(h: HWND, at: Option<&Id>) {
    if !folder::window(&at.map(|i| i.key()).unwrap_or_default(), false) {
        oops(h, tr("That did not work").into());
    }
}
fn oops(h: HWND, text: String) {
    with(|w| {
        w.pane.oops = Some((text, Instant::now()));
        w.dirty.0 = true;
    });
    settle(h);
}

/// Everything that is left to do once a message is dealt with.
fn settle(h: HWND) {
    // Another folder is on screen now.
    let next = with(|w| Some(w.pane.tab().at.clone()).filter(|at| w.watch.as_ref().is_none_or(|x| x.0 != *at))).flatten();
    if let Some(at) = next {
        let new = Watch::new(&at, h, CHANGED);
        let old = with(|w| w.watch.replace((at, new)));
        drop(old);
    }
    let title = with(|w| Some(w.pane.tab().name.clone()).filter(|n| *n != w.title).inspect(|n| w.title = n.clone())).flatten();
    if let Some(t) = title {
        let _ = unsafe { SetWindowTextW(h, &HSTRING::from(t)) };
    }
    let name = with(|w| {
        let made = w.before.take_if(|b| b.1.elapsed() > Duration::from_secs(4) || !w.pane.tab().loading);
        let new = match made {
            Some((b, since)) => {
                let found = w.pane.expect(&b);
                if !found && since.elapsed() < Duration::from_secs(4) {
                    w.before = Some((b, since));
                }
                found
            }
            None => false,
        };
        new || w.pane.wants_name()
    });
    if name == Some(true) {
        act(h, Do::Rename);
    }
    if with(|w| w.dirty.0 || w.dirty.1 || w.wall != w.pane.wall).unwrap_or(true) {
        let _ = unsafe { InvalidateRect(Some(h), None, false) };
    }
}

fn go(h: HWND, to: Id) {
    with(|w| {
        w.pane.go(to);
        w.dirty = (true, true);
    });
    settle(h);
}
/// Everything that is chosen: folders here, files with whatever they belong to.
fn open(h: HWND) {
    let Some((chosen, bin)) = with(|w| (w.pane.tab().chosen(), w.pane.in_bin())) else { return };
    if bin {
        return act(h, Do::Properties);
    }
    let mut here = true;
    // Several songs or pictures go into one window.
    let (media, chosen): (Vec<_>, Vec<_>) = chosen.into_iter().partition(|e| !e.folder && e.path.as_deref().is_some_and(|p| smooth_core::play::kind(p).is_some()));
    let paths: Vec<String> = media.iter().filter_map(|e| e.path.clone()).collect();
    let rest = if folder::play(&paths) { vec![] } else { media };
    for e in chosen.into_iter().chain(rest) {
        let to = if e.folder {
            Some(e.id.clone())
        } else if e.link {
            e.id.target()
        } else {
            None
        };
        match to {
            Some(to) if std::mem::take(&mut here) => go(h, to),
            Some(to) => _ = with(|w| w.pane.add_tab(to)),
            None => folder::open(&e.id),
        }
    }
    settle(h);
}
fn place_of(h: HWND, r: Rect) -> RECT {
    let k = with(|w| w.pane.k).unwrap_or(1.0);
    let mut p = POINT { x: (r.x * k).round() as i32, y: (r.y * k).round() as i32 };
    let _ = unsafe { ClientToScreen(h, &mut p) };
    RECT { left: p.x, top: p.y, right: p.x + (r.w * k) as i32, bottom: p.y + (r.h * k) as i32 }
}
fn ask(h: HWND, what: For) {
    let found = with(|w| {
        if w.typing.is_some() {
            return None;
        }
        let p = &w.pane;
        let spot = |d: Do| p.spots.iter().find(|s| s.act == d).map(|s| s.r.inset(8.0, 3.0));
        Some(match &what {
            For::Name(all) => {
                let e = all.first()?;
                (folder::editable(e), if e.folder { None } else { rename::stem(&folder::editable(e)) }, p.name_place(&e.id)?)
            }
            For::Address => (p.tab().at.address(), None, spot(Do::Address)?),
            For::Search => (p.tab().words.clone(), None, spot(Do::Search)?),
        })
    });
    let Some((text, select, r)) = found.flatten() else { return };
    let (k, middle) = with(|w| (w.pane.k, w.pane.tab().view.mode.is_grid())).unwrap_or((1.0, false));
    let middle = middle && matches!(what, For::Name(_));
    if let Ok(e) = rename::field(&text, select, place_of(h, r), k, middle, h, TYPED) {
        if matches!(what, For::Address) {
            rename::complete(e);
        }
        with(|w| w.typing = Some((util::id(e), what)));
    }
}
/// `how`: 0 is Escape, 1 is Enter, 2 another letter, and 3 that somebody clicked elsewhere.
fn typed(h: HWND, how: usize) {
    if how > 3 {
        return;
    }
    if how == 2 {
        if with(|w| matches!(w.typing, Some((_, For::Search)))) == Some(true) {
            unsafe { SetTimer(Some(h), SEARCH, 300, None) };
        }
        return;
    }
    let text = rename::answer().map(|a| a.1);
    let Some(what) = with(|w| w.typing.take()).flatten() else { return };
    let _ = unsafe { KillTimer(Some(h), SEARCH) };
    with(|w| {
        match (what.1, text) {
            (For::Name(files), Some(t)) => w.pane.rename(util::id(h), files, &t),
            (For::Address, Some(t)) if how == 1 => w.pane.visit(t),
            (For::Search, t) => w.pane.search(t.unwrap_or_default().trim()),
            _ => {}
        }
        w.dirty = (true, true);
    });
    settle(h);
}

fn paste(h: HWND) {
    let Some(at) = with(|w| w.pane.tab().at.clone()) else { return };
    match fileops::on_clipboard().filter(|_| folder::is_dir(&at)) {
        Some((files, moved)) => {
            with(|w| w.pane.work(util::id(h), if moved { Job::Move(files, at) } else { Job::Copy(files, at) }));
            // They are no longer where they were cut.
            if moved {
                let _ = unsafe { OleSetClipboard(None) };
            }
        }
        None => told(h, folder::command(h, &at, &[], s!("paste"), false)),
    }
}
/// Windows says itself what went wrong, except when it does not know how to do it at all.
fn told(h: HWND, r: Result<()>) {
    if let Err(e) = r.filter_cancel() {
        oops(h, e.message());
    }
}
trait Cancel {
    fn filter_cancel(self) -> Result<()>;
}
impl Cancel for Result<()> {
    fn filter_cancel(self) -> Result<()> {
        self.or_else(|e| if e.code() == ERROR_CANCELLED.to_hresult() || e.code() == E_ABORT { Ok(()) } else { Err(e) })
    }
}
fn delete(h: HWND, for_good: bool) {
    let Some((at, files, bin)) = with(|w| (w.pane.tab().at.clone(), w.pane.tab().chosen(), w.pane.in_bin())) else { return };
    let ids: Vec<Id> = files.iter().map(|e| e.id.clone()).collect();
    if ids.is_empty() {
        return;
    }
    // What is in the bin already, on a phone or in an archive only its own folder knows how to delete.
    if bin || files.iter().any(|e| e.path.is_none()) {
        told(h, folder::command(h, &at, &ids, s!("delete"), for_good));
        with(|w| w.pane.load(w.pane.on, true));
    } else {
        with(|w| w.pane.work(util::id(h), Job::Delete(ids, for_good)));
    }
}
fn verb(h: HWND, v: PCSTR) {
    if let Some((at, ids)) = with(|w| (w.pane.tab().at.clone(), w.pane.tab().chosen().into_iter().map(|e| e.id).collect::<Vec<_>>())) {
        told(h, folder::command(h, &at, &ids, v, false));
    }
}

fn act(h: HWND, d: Do) {
    let me = util::id(h);
    if with(|w| {
        w.dirty = (true, true);
        let from = w.pane.spots.iter().find(|s| s.act == d).map(|s| s.r).unwrap_or_default();
        let open = w.pane.pop.take();
        w.pane.ring = None;
        if let Do::Pop(p) = d {
            if open.is_none_or(|o| o.0 != p) {
                w.pane.pop = Some((p, w.pane.pop_place(p, from)));
            }
        }
        w.pane.can(d)
    }) != Some(true)
    {
        return settle(h);
    }
    let pane = |f: &mut dyn FnMut(&mut Pane)| _ = with(|w| f(&mut w.pane));
    match d {
        Do::Pop(_) => {}
        Do::Tab(n) => pane(&mut |p| {
            p.on = n.min(p.tabs.len() - 1);
            p.load(p.on, true);
        }),
        Do::CloseTab(n) => {
            if with(|w| w.pane.close_tab(n)) == Some(false) {
                act(h, Do::Close);
            }
        }
        Do::NewTab => pane(&mut |p| {
            if let Ok(i) = Id::parse(folder::HOME) {
                p.add_tab(i);
            }
        }),
        Do::Minimize => _ = unsafe { ShowWindow(h, SW_MINIMIZE) },
        Do::Maximize => _ = unsafe { ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }) },
        Do::Close => _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) },
        Do::Back => pane(&mut |p| p.back()),
        Do::Forward => pane(&mut |p| p.forward()),
        Do::Up => pane(&mut |p| p.up()),
        Do::Reload => pane(&mut |p| {
            p.forget();
            p.load(p.on, true);
        }),
        Do::Crumb(n) => {
            if let Some(to) = with(|w| w.pane.tab().crumbs.get(n).map(|c| c.0.clone())).flatten() {
                go(h, to);
            }
        }
        Do::Address => ask(h, For::Address),
        Do::Search => ask(h, For::Search),
        Do::EndSearch => pane(&mut |p| p.search("")),
        Do::NewFolder => {
            if with(|w| folder::is_dir(&w.pane.tab().at)) == Some(true) {
                pane(&mut |p| p.work(me, Job::NewFolder(p.tab().at.clone(), tr("New folder").into())));
            } else {
                verb(h, s!("NewFolder"));
            }
        }
        Do::Cut => {
            verb(h, s!("cut"));
            pane(&mut |p| p.cut = p.tab().chosen.clone());
        }
        Do::Copy => verb(h, s!("copy")),
        Do::Paste => paste(h),
        Do::Rename => {
            let files = with(|w| {
                let t = w.pane.tab();
                let mut v: Vec<Entry> = t.chosen().into_iter().filter(|e| e.can_rename).collect();
                // The one that has the keyboard goes first.
                if let Some(i) = v.iter().position(|e| t.focus.as_ref() == Some(&e.id)) {
                    v[..=i].rotate_right(1);
                }
                v
            });
            if let Some((e, files)) = files.and_then(|v| Some((v.first()?.clone(), v))) {
                pane(&mut |p| {
                    p.tab_mut().focus = Some(e.id.clone());
                    p.reveal();
                    let t = p.tab_mut();
                    t.scroll = t.to;
                });
                ask(h, For::Name(files));
            }
        }
        Do::Delete => delete(h, false),
        Do::Restore => {
            verb(h, s!("undelete"));
            pane(&mut |p| p.load(p.on, true));
        }
        Do::Empty => {
            let _ = unsafe { SHEmptyRecycleBinW(Some(h), None, 0) };
            pane(&mut |p| p.load(p.on, true));
        }
        Do::Sort(s) => pane(&mut |p| {
            p.set_view(|v| {
                // The newest and the largest are what somebody looks for.
                v.down = if v.sort == s { !v.down } else { matches!(s, Sort::Date | Sort::Created | Sort::Size) };
                v.sort = s;
            })
        }),
        Do::Down => pane(&mut |p| p.set_view(|v| v.down ^= true)),
        Do::Group => pane(&mut |p| p.set_view(|v| v.group ^= true)),
        Do::Column(s) => pane(&mut |p| {
            p.set_columns(|c| match c.iter().position(|c| c.what == s) {
                Some(i) => _ = c.remove(i),
                None => c.push(Column::new(s)),
            })
        }),
        Do::Fit(one) => pane(&mut |p| p.fit(one)),
        Do::Standard => pane(&mut |p| p.set_view(|v| v.columns.clear())),
        Do::Everywhere => pane(&mut |p| p.everywhere()),
        Do::Mode(m) => pane(&mut |p| p.set_view(|v| v.mode = m)),
        Do::Hidden | Do::Endings => {
            let Some((mut hidden, mut endings)) = with(|w| w.pane.shows) else { return };
            *(if d == Do::Hidden { &mut hidden } else { &mut endings }) ^= true;
            folder::set_shows(hidden, endings);
            pane(&mut |p| {
                p.shows = (hidden, endings);
                p.load(p.on, true);
            });
        }
        Do::Info => pane(&mut |p| {
            p.prefs.info ^= true;
            p.limit();
            p.tell();
        }),
        Do::All => pane(&mut |p| p.all(false)),
        Do::Invert => pane(&mut |p| p.all(true)),
        Do::Undo => pane(&mut |p| p.take_back(me)),
        Do::Redo => pane(&mut |p| p.once_more(me)),
        Do::Properties => verb(h, s!("properties")),
        Do::CopyPath => {
            let paths = with(|w| w.pane.tab().chosen().iter().map(|e| format!("\"{}\"", e.path.clone().unwrap_or_else(|| e.id.key()))).collect::<Vec<_>>().join("\r\n"));
            clipboard::write(me, &clipboard::Clip::Text(paths.unwrap_or_default()));
        }
        Do::Terminal => {
            if let Some(dir) = with(|w| w.pane.tab().at.path()).flatten() {
                // With a dot, or the backslash after a drive would belong to the quotation mark.
                if !util::run("wt.exe", &format!("-d \"{dir}\\.\""), false) {
                    folder::start("powershell.exe", &dir);
                }
            }
        }
        Do::NewWindow => another(h, with(|w| w.pane.tab().at.clone()).as_ref()),
        Do::Node(n) => {
            if let Some(to) = with(|w| w.pane.tree.get(n).map(|n| n.e.id.clone())).flatten() {
                go(h, to);
            }
        }
        Do::Fold(n) => pane(&mut |p| p.fold(n)),
    }
    settle(h);
}

/// The menu of Windows for what is under the pointer. What concerns this window we do ourselves.
fn context(h: HWND, at: Option<(f32, f32)>, more: bool) {
    let got = with(|w| {
        w.dirty = (true, true);
        w.press = Press::None;
        let p = &mut w.pane;
        if p.pop.take().is_some() {
            return None;
        }
        let Some((x, y)) = at else {
            // From the keyboard: at the file it is on.
            let t = p.tab();
            let r = t.focus.as_ref().and_then(|f| p.name_place(f)).unwrap_or(p.areas().list);
            return Some((t.at.clone(), t.chosen(), false, (r.x, r.y + r.h.min(24.0))));
        };
        if p.heads_area().is_some_and(|a| a.contains(x, y)) {
            p.pop = Some((Pop::Columns, p.pop_place(Pop::Columns, rect(x, y, 0.0, 0.0))));
            return None;
        }
        if let Some(n) = p.node_at(x, y) {
            let e = p.tree[n].e.clone();
            return Some((e.id.parent()?, vec![e], true, (x, y)));
        }
        if !p.areas().sheet.contains(x, y) {
            return None;
        }
        match p.at(x, y).0 {
            Some(i) => {
                if !p.tab().shown(i).is_some_and(|e| p.tab().chosen.contains(&e.id)) {
                    p.choose(i, false, false);
                }
            }
            None => p.tab_mut().chosen.clear(),
        }
        Some((p.tab().at.clone(), p.tab().chosen(), false, (x, y)))
    });
    settle(h);
    let Some((of, files, node, (x, y))) = got.flatten() else { return };
    let place = place_of(h, rect(x, y, 0.0, 0.0));
    let ids: Vec<Id> = files.iter().map(|e| e.id.clone()).collect();
    let single = files.first().filter(|e| files.len() == 1 && e.folder).map(|e| e.id.clone());
    let mut then: Option<Box<dyn FnOnce()>> = None;
    let mut new = false;
    let r = folder::menu(h, &of, &ids, (place.left, place.top), more, &mut |verb| {
        let verb = verb.to_lowercase();
        let mut mine = |f: Box<dyn FnOnce()>| {
            then = Some(f);
            true
        };
        match (verb.as_str(), single.clone()) {
            ("open" | "explore", Some(to)) => mine(Box::new(move || go(h, to))),
            ("opennewwindow", Some(to)) => mine(Box::new(move || another(h, Some(&to)))),
            ("opennewtab", Some(to)) => mine(Box::new(move || new_tab(h, to))),
            _ if node => false,
            ("rename", _) => mine(Box::new(move || act(h, Do::Rename))),
            ("delete", _) => mine(Box::new(move || delete(h, more))),
            ("copyaspath", _) => mine(Box::new(move || act(h, Do::CopyPath))),
            ("paste", _) if ids.is_empty() => mine(Box::new(move || act(h, Do::Paste))),
            ("newfolder", _) if ids.is_empty() => mine(Box::new(move || act(h, Do::NewFolder))),
            (v, _) => {
                new = ids.is_empty() && (v.starts_with('.') || v == "newlink");
                false
            }
        }
    });
    if new {
        with(|w| w.before = Some((w.pane.tab().all.iter().map(|e| e.id.clone()).collect(), Instant::now())));
    }
    told(h, r);
    if let Some(f) = then {
        f();
    }
    // Not every folder says when something in it has changed.
    unsafe { SetTimer(Some(h), AGAIN, 300, None) };
}
fn new_tab(h: HWND, to: Id) {
    with(|w| {
        w.pane.add_tab(to);
        w.dirty = (true, true);
    });
    settle(h);
}
fn middle(h: HWND, x: f32, y: f32) {
    let got = with(|w| {
        let p = &w.pane;
        match p.spot_at(x, y).map(|s| s.act) {
            Some(Do::Tab(n) | Do::CloseTab(n)) => Some(Err(n)),
            Some(Do::Node(n) | Do::Fold(n)) => Some(Ok(p.tree[n].e.id.clone())),
            Some(Do::Crumb(n)) => Some(Ok(p.tab().crumbs[n].0.clone())),
            _ => p.at(x, y).0.and_then(|i| p.tab().shown(i)).filter(|e| e.folder).map(|e| Ok(e.id.clone())),
        }
    });
    match got.flatten() {
        Some(Ok(to)) => new_tab(h, to),
        Some(Err(n)) => act(h, Do::CloseTab(n)),
        None => {}
    }
}

fn key(h: HWND, k: VIRTUAL_KEY, ctrl: bool, shift: bool, alt: bool) -> bool {
    let way = match k {
        VK_LEFT => Some(Way::Left),
        VK_RIGHT => Some(Way::Right),
        VK_UP => Some(Way::Up),
        VK_DOWN => Some(Way::Down),
        VK_PRIOR => Some(Way::PageUp),
        VK_NEXT => Some(Way::PageDown),
        VK_HOME => Some(Way::Home),
        VK_END => Some(Way::End),
        _ => None,
    };
    // Tab goes through everything around the files, the arrows through an open menu.
    let ring = with(|w| (w.pane.ring, w.pane.pop.is_some())).unwrap_or_default();
    let by = match k {
        VK_TAB if !ctrl && !alt => Some(if shift { -1 } else { 1 }),
        VK_UP if ring.1 => Some(-1),
        VK_DOWN if ring.1 => Some(1),
        _ => None,
    };
    if let Some(by) = by {
        with(|w| {
            w.pane.go_around(by);
            w.dirty = (true, true);
        });
        settle(h);
        return true;
    }
    if let (Some(i), VK_RETURN | VK_SPACE, false) = (ring.0, k, alt) {
        if let Some(d) = with(|w| w.pane.spots.get(i).map(|s| s.act)).flatten() {
            act(h, d);
            return true;
        }
    }
    let (on, tabs) = with(|w| (w.pane.on, w.pane.tabs.len())).unwrap_or((0, 1));
    let d = match (k, ctrl, shift, alt) {
        (VK_LEFT, false, _, true) | (VK_BACK, false, ..) => Do::Back,
        (VK_RIGHT, false, _, true) => Do::Forward,
        (VK_UP, false, _, true) => Do::Up,
        (VK_RETURN, _, _, true) => Do::Properties,
        (VK_D, false, _, true) | (VK_L, true, ..) | (VK_F4, false, _, false) => Do::Address,
        (_, _, _, true) => return false,
        (VK_F, true, ..) | (VK_E, true, ..) | (VK_F3, ..) => Do::Search,
        (VK_F2, ..) => Do::Rename,
        (VK_F5, ..) | (VK_R, true, ..) => Do::Reload,
        (VK_F11, ..) => {
            full(h);
            return true;
        }
        (VK_DELETE, false, ..) | (VK_D, true, ..) => {
            delete(h, shift);
            settle(h);
            return true;
        }
        (VK_RETURN, ..) => {
            open(h);
            return true;
        }
        (VK_ESCAPE, ..) => {
            with(|w| {
                w.dirty = (true, true);
                let p = &mut w.pane;
                if p.pop.take().is_none() && p.ring.take().is_none() {
                    p.cut.clear();
                    p.tab_mut().chosen.clear();
                }
                p.ring = None;
            });
            settle(h);
            return true;
        }
        (VK_N, true, true, _) => Do::NewFolder,
        (VK_N, true, ..) => Do::NewWindow,
        (VK_T, true, ..) => Do::NewTab,
        (VK_W, true, true, _) => Do::Close,
        (VK_W, true, ..) => Do::CloseTab(on),
        (VK_TAB, true, ..) => Do::Tab(if shift { on + tabs - 1 } else { on + 1 } % tabs),
        (VK_C, true, true, _) => Do::CopyPath,
        (VK_C | VK_INSERT, true, ..) => Do::Copy,
        (VK_X, true, ..) => Do::Cut,
        (VK_V, true, ..) | (VK_INSERT, false, true, _) => Do::Paste,
        (VK_Z, true, ..) => Do::Undo,
        (VK_Y, true, ..) => Do::Redo,
        (VK_A, true, ..) => Do::All,
        (VK_1 | VK_2 | VK_3 | VK_4 | VK_5 | VK_6, true, true, _) => Do::Mode(Mode::ALL[(k.0 - VK_1.0) as usize]),
        (VK_1 | VK_2 | VK_3 | VK_4 | VK_5 | VK_6 | VK_7 | VK_8, true, ..) if ((k.0 - VK_1.0) as usize) < tabs => Do::Tab((k.0 - VK_1.0) as usize),
        (VK_9, true, ..) => Do::Tab(tabs - 1),
        (VK_SPACE, ..) if ctrl || with(|w| w.find.0.is_empty() || w.find.1.elapsed() > Duration::from_secs(1)) == Some(true) => {
            with(|w| {
                let t = w.pane.tab();
                if let Some(i) = t.focus.as_ref().and_then(|f| t.place(f)) {
                    w.pane.choose(i, ctrl, false);
                }
                w.dirty = (true, true);
            });
            settle(h);
            return true;
        }
        _ => {
            let Some(way) = way else { return false };
            with(|w| {
                w.pane.step(way, ctrl, shift);
                w.dirty = (true, true);
            });
            settle(h);
            return true;
        }
    };
    act(h, d);
    true
}
/// The whole screen, and back.
fn full(h: HWND) {
    fill(h, with(|w| w.full.take()).flatten(), |p| _ = with(|w| w.full = Some(p)));
}
/// Back to where it `was`, or over the whole screen. Then `keep` gets where it is now, before anything moves.
pub fn fill(h: HWND, was: Option<WINDOWPLACEMENT>, keep: impl FnOnce(WINDOWPLACEMENT)) {
    unsafe {
        let style = GetWindowLongW(h, GWL_STYLE);
        let frame = WS_OVERLAPPEDWINDOW.0 as i32;
        if let Some(p) = was {
            SetWindowLongW(h, GWL_STYLE, style | frame);
            let _ = SetWindowPlacement(h, &p);
            let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
            return;
        }
        let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetWindowPlacement(h, &mut p).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
            keep(p);
            SetWindowLongW(h, GWL_STYLE, style & !frame);
            let r = m.rcMonitor;
            let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_FRAMECHANGED);
        }
    }
}

/// Files that are dragged over the window.
struct Floor;
impl drag::Ground for Floor {
    fn under(&self, at: (i32, i32)) -> Option<Id> {
        let to = with(|w| {
            let p = &mut w.pane;
            let (x, y) = (at.0 as f32 / p.k, at.1 as f32 / p.k);
            let a = p.areas().list;
            // Near its edges the list goes on.
            if a.contains(x, y) && (y < a.y + 24.0 || y > a.bottom() - 24.0) {
                p.scroll(if y < a.cy() { -14.0 } else { 14.0 });
                w.dirty.1 = true;
            }
            match p.spot_at(x, y).map(|s| s.act) {
                Some(Do::Tab(n)) => {
                    if n != p.on {
                        p.on = n;
                        p.load(n, true);
                        w.dirty = (true, true);
                    }
                    return Some(p.tab().at.clone());
                }
                Some(Do::Node(n) | Do::Fold(n)) => return Some(p.tree[n].e.id.clone()),
                Some(Do::Crumb(n)) => return Some(p.tab().crumbs[n].0.clone()),
                _ => {}
            }
            if !p.areas().sheet.contains(x, y) {
                return None;
            }
            let on = p.at(x, y).0.and_then(|i| p.tab().shown(i));
            match on.filter(|e| e.folder || e.link || e.path.as_ref().is_some_and(|p| p.to_lowercase().ends_with(".exe"))) {
                // Not on itself.
                Some(e) if p.dragged.contains(&e.id) => None,
                Some(e) => Some(e.id.clone()),
                None => Some(p.tab().at.clone()),
            }
        });
        to.flatten()
    }
    fn mark(&self, on: Option<Id>) {
        with(|w| {
            // That it lands in this very folder needs no saying.
            let on = on.filter(|i| *i != w.pane.tab().at);
            if w.pane.target != on {
                w.pane.target = on;
                w.dirty = (true, true);
            }
        });
        if let Some(h) = HERE.get() {
            settle(hwnd(h));
        }
    }
    fn take(&self, what: Vec<Id>, to: Id, moved: bool) {
        let h = HERE.get().unwrap_or_default();
        with(|w| w.pane.work(h, if moved { Job::Move(what, to) } else { Job::Copy(what, to) }));
    }
}
thread_local! {
    static HERE: std::cell::Cell<Option<isize>> = const { std::cell::Cell::new(None) };
}

fn then(h: HWND, t: Option<Then>) {
    match t {
        Some(Then::Do(d)) => return act(h, d),
        Some(Then::Open) => return open(h),
        Some(Then::Drag) => {
            let ids = with(|w| {
                w.pane.dragged = w.pane.tab().chosen.clone();
                w.pane.tab().chosen().into_iter().map(|e| e.id).collect::<Vec<_>>()
            });
            let _ = unsafe { ReleaseCapture() };
            let r = folder::drag(h, &ids.unwrap_or_default());
            with(|w| {
                w.pane.dragged.clear();
                w.pane.target = None;
                w.pane.load(w.pane.on, true);
                w.dirty = (true, true);
            });
            told(h, r);
        }
        None => {}
    }
    settle(h);
}

/// How many threads of the shell still work for this one, such as those that show properties.
static HELPERS: AtomicI32 = AtomicI32::new(0);

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if let Some(r) = desk::menu_message(m, w, l) {
        return r;
    }
    let raw = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
    let k = with(|w| w.pane.k).unwrap_or(1.0);
    let (x, y) = (raw.0 as f32 / k, raw.1 as f32 / k);
    unsafe {
        let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
        let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
        match m {
            // The frame stays where it cannot be seen, so that Windows does the sizing. Only the title goes.
            WM_NCCALCSIZE if w.0 != 0 => {
                let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = DefWindowProcW(h, m, w, l);
                p.rgrc[0].top = top;
                if IsZoomed(h).as_bool() {
                    let dpi = GetDpiForWindow(h);
                    p.rgrc[0].top += windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi);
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
                let on = with(|w| (w.pane.spot_at(x, y).is_some(), w.pane.size.0, w.full.is_some(), w.pane.pop.is_some()));
                let (spot, width, full, pop) = on.unwrap_or_default();
                let hit = match () {
                    _ if y < 6.0 && !full && !IsZoomed(h).as_bool() => match x {
                        x if x < 12.0 => HTTOPLEFT,
                        x if x > width - 12.0 => HTTOPRIGHT,
                        _ => HTTOP,
                    },
                    _ if y < TABS && !spot && !pop && !full => HTCAPTION,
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
                if w.0 != SIZE_MINIMIZED as usize {
                    with(|w| {
                        w.pane.size = ((raw.0 & 0xffff).max(1) as f32 / k, (raw.1 & 0xffff).max(1) as f32 / k);
                        w.pane.maximized = IsZoomed(h).as_bool();
                        w.pane.pop = None;
                    });
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_DPICHANGED => {
                with(|p| p.pane.k = (w.0 & 0xffff) as f32 / 96.0);
                with(|w| _ = w.style());
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                let moving = with(|w| {
                    let r = w.paint();
                    if r.is_err() {
                        // The graphics card may have been reset meanwhile. Everything once more, then.
                        w.gfx.recover();
                        w.dirty = (true, true);
                    }
                    if uia::listening() {
                        w.publish(h);
                    }
                    r.unwrap_or(false)
                });
                if moving == Some(true) {
                    let _ = DwmFlush();
                    let _ = InvalidateRect(Some(h), None, false);
                }
            }
            WM_MOUSEMOVE => {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                let _ = TrackMouseEvent(&mut t);
                let next = with(|w| w.moved(x, y)).flatten();
                then(h, next);
            }
            WM_SETCURSOR if l.0 as u32 & 0xffff == HTCLIENT => {
                let mut p = POINT::default();
                let _ = GetCursorPos(&mut p);
                let _ = ScreenToClient(h, &mut p);
                if with(|w| w.pane.head_at(p.x as f32 / k, p.y as f32 / k)).flatten().is_some_and(|h| h.1) {
                    SetCursor(LoadCursorW(None, IDC_SIZEWE).ok());
                    return LRESULT(1);
                }
                return DefWindowProcW(h, m, w, l);
            }
            WM_MOUSELEAVE => {
                with(|w| {
                    // While something is held the pointer still belongs to this window.
                    if matches!(w.press, Press::None) {
                        w.moved(-1.0, -1.0);
                    }
                });
                settle(h);
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                SetFocus(Some(h)).ok();
                let next = with(|p| p.pressed(x, y, m == WM_LBUTTONDBLCLK, ctrl, shift)).flatten();
                if with(|w| !matches!(w.press, Press::None)) == Some(true) {
                    SetCapture(h);
                    if with(|w| matches!(w.press, Press::Band(..))) == Some(true) {
                        SetTimer(Some(h), FRAME, 30, None);
                    }
                }
                then(h, next);
            }
            WM_LBUTTONUP => {
                let _ = KillTimer(Some(h), FRAME);
                let next = with(|w| w.released(x, y)).flatten();
                let _ = ReleaseCapture();
                then(h, next);
            }
            WM_CAPTURECHANGED => {
                let _ = KillTimer(Some(h), FRAME);
                with(|w| {
                    if !matches!(w.press, Press::None) {
                        w.press = Press::None;
                        w.pane.band = None;
                        w.pane.lifted = None;
                        w.dirty = (true, true);
                    }
                });
                settle(h);
            }
            WM_RBUTTONUP => context(h, Some((x, y)), shift),
            WM_MBUTTONUP => middle(h, x, y),
            WM_XBUTTONUP => {
                act(h, if w.0 >> 16 & 1 == 1 { Do::Back } else { Do::Forward });
                return LRESULT(1);
            }
            WM_CONTEXTMENU if l.0 == -1 => context(h, None, shift),
            WM_MOUSEHWHEEL => {
                let by = (w.0 >> 16) as i16 as f32 / 120.0;
                with(|w| {
                    w.pane.slide(by * 108.0);
                    w.dirty = (true, true);
                });
                settle(h);
            }
            WM_MOUSEWHEEL => {
                let by = (w.0 >> 16) as i16 as f32 / 120.0;
                let mut p = POINT { x: raw.0, y: raw.1 };
                let _ = ScreenToClient(h, &mut p);
                if ctrl {
                    if let Some(m) = with(|w| w.pane.tab().view.mode.next(if by > 0.0 { -1 } else { 1 })) {
                        act(h, Do::Mode(m));
                    }
                    return LRESULT(0);
                }
                with(|w| {
                    let side = w.pane.areas().side.contains(p.x as f32 / k, p.y as f32 / k);
                    if side {
                        w.pane.tree_scroll -= by * NODE * 3.0;
                        w.pane.limit();
                        w.dirty.0 = true;
                    } else if shift {
                        w.pane.slide(-by * 108.0);
                        w.dirty = (true, true);
                    } else {
                        w.pane.scroll(-by * 108.0);
                        w.dirty.1 = true;
                    }
                });
                settle(h);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                if !key(h, VIRTUAL_KEY(w.0 as u16), ctrl, shift, m == WM_SYSKEYDOWN && down(VK_MENU)) {
                    return DefWindowProcW(h, m, w, l);
                }
            }
            // Or it would beep.
            WM_SYSCHAR if !matches!(w.0, 32) => {}
            WM_CHAR => {
                let c = char::from_u32(w.0 as u32).filter(|c| !c.is_control());
                if let Some(c) = c.filter(|c| !(*c == ' ' && with(|w| w.find.0.is_empty()) == Some(true))) {
                    with(|w| {
                        if w.find.1.elapsed() > Duration::from_secs(1) {
                            w.find.0.clear();
                        }
                        w.find.0.push(c);
                        w.find.1 = Instant::now();
                        let typed = w.find.0.clone();
                        w.pane.find(&typed);
                        w.dirty = (true, true);
                    });
                    settle(h);
                }
            }
            WM_CTLCOLOREDIT => return rename::colours(w, with(|w| w.pane.pal.dark).unwrap_or(true)),
            NEWS => {
                with(|w| {
                    w.pane.hear();
                    w.dirty = (true, true);
                });
                settle(h);
            }
            CHANGED => _ = SetTimer(Some(h), AGAIN, 200, None),
            TYPED => typed(h, w.0),
            WM_TIMER => match w.0 {
                SEARCH => {
                    let _ = KillTimer(Some(h), SEARCH);
                    with(|w| {
                        if let Some((e, For::Search)) = &w.typing {
                            let words = rename::typed(hwnd(*e));
                            w.pane.search(words.trim());
                            w.dirty = (true, true);
                        }
                    });
                    settle(h);
                }
                AGAIN => {
                    with(|w| {
                        // Not over and over while it is still being read.
                        if !w.pane.tab().loading {
                            let _ = KillTimer(Some(h), AGAIN);
                            w.pane.load(w.pane.on, true);
                        }
                    });
                }
                FRAME => {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let _ = ScreenToClient(h, &mut p);
                    let next = with(|w| w.moved(p.x as f32 / k, p.y as f32 / k)).flatten();
                    then(h, next);
                }
                // Files are still on their way, or something of the shell is still open.
                LEAVE if !fileops::busy() && HELPERS.load(SeqCst) <= 1 => PostQuitMessage(0),
                _ => {}
            },
            WM_CLIPBOARDUPDATE => {
                if with(|w| !w.pane.cut.is_empty()) == Some(true) && !fileops::on_clipboard().is_some_and(|c| c.1) {
                    with(|w| {
                        w.pane.cut.clear();
                        w.dirty.1 = true;
                    });
                    settle(h);
                }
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
                with(|w| w.publish(h));
                return uia::answer(h, w, l).unwrap_or_else(|| DefWindowProcW(h, m, w, l));
            }
            // Somebody asked through the accessibility of Windows.
            WM_NULL => {
                while let Some(e) = crate::win::next() {
                    let crate::win::Ev::Ask(_, id, what) = e else { continue };
                    match uia::number_of(id) {
                        (1, i) if what == Ask::Press => {
                            if let Some(d) = with(|w| w.pane.spots.get(i).map(|s| s.act)).flatten() {
                                act(h, d);
                            }
                        }
                        (2, i) => {
                            with(|w| {
                                w.pane.choose(i, false, false);
                                w.pane.reveal();
                                w.dirty = (true, true);
                            });
                            settle(h);
                        }
                        _ => {}
                    }
                }
            }
            WM_CLOSE => {
                keep(h);
                let _ = RevokeDragDrop(h);
                let _ = ShowWindow(h, SW_HIDE);
                SetTimer(Some(h), LEAVE, 60, None);
            }
            WM_QUERYENDSESSION => {
                keep(h);
                return LRESULT(!fileops::busy() as isize);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    LRESULT(0)
}
/// Remember the window and how folders are shown.
// shortcut: the window that is closed last wins, put the views of all of them together if somebody misses one.
fn keep(h: HWND) {
    let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let _ = unsafe { GetWindowPlacement(h, &mut p) };
    let prefs = with(|w| {
        let r = w.full.unwrap_or(p).rcNormalPosition;
        w.pane.prefs.window = Some((r.left, r.top, r.right - r.left, r.bottom - r.top, w.pane.maximized));
        w.pane.prefs.clone()
    });
    if let Some(p) = prefs {
        let _ = store::save(&crate::app::file("files.json"), &p);
    }
}

/// `path` can be a folder, or `/select,` and a file. Comes back when the window is closed.
pub fn run(path: &str) -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
        let _queue = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })?;
        OleInitialize(None)?;
        let mut r = None;
        if SHCreateThreadRef(HELPERS.as_ptr(), &mut r).is_ok() {
            let _ = SHSetThreadRef(r.as_ref());
            // It is there until the end.
            std::mem::forget(r);
        }
        let h = open_window(path)?;
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        uia::forget(util::id(h));
        drop(WIN.take());
        let _ = DestroyWindow(h);
        // What was copied here can still be pasted elsewhere.
        let _ = OleFlushClipboard();
        Ok(())
    }
}
unsafe fn open_window(path: &str) -> Result<HWND> {
    let (cfg, l) = look();
    smooth_core::i18n::set_language(smooth_core::i18n::resolve(&cfg.general.language, util::system_look().language));
    let gfx = Gfx::new()?;
    gfx.shared.set_locale(smooth_core::i18n::tag());
    if !cfg.look.font.is_empty() {
        gfx.shared.set_family(&cfg.look.font);
    }
    let prefs: Prefs = store::load(&crate::app::file("files.json"));
    unsafe {
        let hi = GetModuleHandleW(None)?;
        RegisterClassW(&WNDCLASSW { style: CS_DBLCLKS, lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: CLASS, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        // Beside one that is there already.
        let other = FindWindowW(CLASS, None).is_ok_and(|w| IsWindowVisible(w).as_bool());
        let place = placed(prefs.window, other);
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, CLASS, w!("Lasur"), WS_OVERLAPPEDWINDOW, place.0, place.1, place.2, place.3, None, None, Some(hi.into()), None)?;
        HERE.set(Some(util::id(h)));
        // The bar takes it for a window of Explorer, with its name, its icon and its pin.
        if let Ok(s) = PropertiesSystem::SHGetPropertyStoreForWindow::<PropertiesSystem::IPropertyStore>(h) {
            let _ = s.SetValue(&windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID, &smooth_core::tasks::EXPLORER.into());
        }
        let mut icon = SHSTOCKICONINFO { cbSize: size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        if SHGetStockIconInfo(SIID_FOLDER, SHGSI_ICON, &mut icon).is_ok() {
            for size in [ICON_BIG, ICON_SMALL] {
                SendMessageW(h, WM_SETICON, Some(WPARAM(size as usize)), Some(LPARAM(icon.hIcon.0 as isize)));
            }
        }
        for (what, value) in [(DWMWA_USE_HOSTBACKDROPBRUSH, 1u32), (DWMWA_USE_IMMERSIVE_DARK_MODE, l.1 as u32), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0 as u32)] {
            let _ = DwmSetWindowAttribute(h, what, &value as *const _ as _, 4);
        }

        let (at, chosen) = match path.strip_prefix("/select,") {
            Some(p) => {
                let id = Id::parse(p.trim_matches('"'));
                (id.as_ref().ok().and_then(|i| i.parent()).map_or(id.clone(), Ok), id.ok())
            }
            None => (Id::parse(if path.is_empty() { folder::HOME } else { path }), None),
        };
        let missing = at.as_ref().err().map(|e| format!("{path}: {}", e.message()));
        let at = at.or_else(|_| Id::parse(folder::HOME))?;
        let wall = smooth_core::color::rgb(0x7aa2f7);
        let pal = colours(&l, wall);
        let mut pane = Pane::new(gfx.clone(), pal, prefs, util::id(h), vec![at]);
        pane.k = GetDpiForWindow(h) as f32 / 96.0;
        pane.oops = missing.map(|m| (m, Instant::now()));
        pane.expects(chosen);
        let mut c = RECT::default();
        GetClientRect(h, &mut c)?;
        pane.size = (c.right.max(1) as f32 / pane.k, c.bottom.max(1) as f32 / pane.k);

        let target = gfx.compositor.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, false)?;
        let root: ContainerVisual = gfx.compositor.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;
        let glass = Glass::new(&gfx, (c.right as f32, c.bottom as f32))?;
        let (chrome, list, pop) = (gfx.layer()?, gfx.layer()?, gfx.layer()?);
        let kids = root.Children()?;
        kids.InsertAtTop(&glass.root)?;
        for l in [&chrome, &list, &pop] {
            kids.InsertAtTop(&l.visual)?;
        }
        let mut w = Win {
            pane,
            gfx,
            _target: target,
            glass,
            chrome,
            list,
            pop,
            dirty: (true, true),
            size: (0.0, 0.0, 0.0),
            look: l,
            wall,
            press: Press::None,
            hot: (None, None),
            watch: None,
            typing: None,
            find: (String::new(), Instant::now()),
            before: None,
            title: String::new(),
            full: None,
            focus: None,
        };
        w.style()?;
        w.glass.show()?;
        w.paint()?;
        let zoomed = w.pane.prefs.window.is_some_and(|p| p.4);
        WIN.set(Some(w));
        let _ = drag::accept_files(h, Box::new(Floor));
        let _ = AddClipboardFormatListener(h);
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        if std::env::var_os("SMOOTH_TEST").is_none() {
            let _ = ShowWindow(h, if zoomed { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
            util::foreground(h);
        }
        settle(h);
        Ok(h)
    }
}
/// The way it looks, without a window: `at=folder`, `mode=tiles`, `pop=view`, `find=words`, `chosen=2`, `columns=created,length`, `side=100`, `info`, `group`, `light`, `black`.
pub fn sample(gfx: &Rc<Gfx>, args: &[String], scale: f32) -> Result<smooth_platform::image::Pixels> {
    let has = |f: &str| args.iter().any(|a| a == f);
    let val = |f: &str| args.iter().find_map(|a| a.strip_prefix(f)?.strip_prefix('='));
    unsafe { OleInitialize(None)? };
    let l: Look = (Default::default(), !has("light"), false, has("black"));
    let pal = colours(&l, smooth_core::color::rgb(0x7aa2f7));
    let mode = val("mode").and_then(|m| Mode::ALL.into_iter().find(|x| format!("{x:?}").to_lowercase() == m)).unwrap_or_default();
    let named = |n: &str| Sort::ALL.into_iter().find(|s| format!("{s:?}").to_lowercase() == n).map(Column::new);
    let columns = val("columns").map(|c| std::iter::once("name").chain(c.split(',')).filter_map(named).collect()).unwrap_or_default();
    let view = View { mode, group: has("group"), columns, ..Default::default() };
    let at = Id::parse(val("at").unwrap_or(folder::HOME))?;
    let views = [(at.key(), view.clone())].into_iter().collect();
    let mut p = Pane::new(gfx.clone(), pal, Prefs { view, views, info: has("info"), window: None }, 0, vec![at.clone()]);
    p.k = scale;
    p.size = (val("w").and_then(|w| w.parse().ok()).unwrap_or(1180.0), 740.0);
    if has("tabs") {
        p.add_tab(at);
        p.on = 0;
    }
    if let Some(words) = val("find") {
        p.search(words);
    }
    p.hear_all(Duration::from_millis(1500));
    p.slide(val("side").and_then(|n| n.parse().ok()).unwrap_or(0.0));
    for i in 0..val("chosen").and_then(|n| n.parse().ok()).unwrap_or(0) {
        p.choose(i, i > 0, false);
    }
    let size = (p.size.0 + 40.0, p.size.1 + 40.0);
    let (w, h) = ((size.0 * scale) as u32, (size.1 * scale) as u32);
    let mut bgra = vec![];
    // The first time finds out which pictures are needed.
    for _ in 0..2 {
        bgra = gfx.offscreen(w, h, scale, |d| {
            d.fill_gradient(d.area(), 0.0, &[(0.0, smooth_core::color::rgb(0x3a4a7a)), (1.0, smooth_core::color::rgb(0xb0688c))], true);
            let all = rect(20.0, 20.0, p.size.0, p.size.1);
            d.fill_gradient(all, 8.0, &[(0.0, p.pal.tint.0), (1.0, p.pal.tint.1)], false);
            d.stroke(all, 8.0, 1.0, p.pal.rim);
            d.inner(all, |d| p.chrome(d));
            let l = p.areas().list.offset(20.0, 20.0);
            d.clip(l);
            d.inner(l, |d| p.list(d));
            d.unclip();
            if let Some(x) = val("pop") {
                let pop = if x == "sort" {
                    Pop::Sort
                } else if x == "view" {
                    Pop::View
                } else if x == "columns" {
                    Pop::Columns
                } else {
                    Pop::More
                };
                let from = p.spots.iter().find(|s| s.act == Do::Pop(pop)).map(|s| s.r).unwrap_or_default();
                let r = p.pop_place(pop, from);
                p.pop = Some((pop, r));
                d.inner(r.offset(20.0, 20.0), |d| p.menu(d));
                p.pop = None;
            }
        })?;
        p.hear_all(Duration::from_millis(1200));
    }
    Ok(smooth_platform::image::Pixels { w, h, bgra })
}
/// Where it was last time, if there is still a screen.
pub fn placed(was: Option<(i32, i32, i32, i32, bool)>, other: bool) -> (i32, i32, i32, i32) {
    let (all, at) = (util::monitors(), util::cursor());
    let by = if other { 32 } else { 0 };
    if let Some((x, y, w, h, _)) = was.filter(|(x, y, w, ..)| all.iter().any(|m| (m.x - w + 100..m.x + m.w - 100).contains(x) && (m.y - 8..m.y + m.h - 60).contains(y))) {
        return (x + by, y + by, w.max(200), h.max(200));
    }
    let Some(m) = all.iter().find(|m| (m.x..m.x + m.w).contains(&at.0) && (m.y..m.y + m.h).contains(&at.1)).or(all.first()) else { return (100, 100, 1100, 700) };
    let (w, h) = (((1180.0 * m.scale) as i32).min(m.w * 9 / 10), ((740.0 * m.scale) as i32).min(m.h * 8 / 10));
    (m.x + (m.w - w) / 2 + by, m.y + (m.h - h) / 2 + by, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::StationsAndDesktops::*;

    /// Deal with messages until this is so.
    fn until(what: &str, f: impl Fn() -> bool) {
        let since = Instant::now();
        while !f() {
            if since.elapsed() > Duration::from_secs(12) {
                panic!("waited too long: {what}; {:?}, chosen {:?}, {:?}", names(), chosen(), with(|w| (w.pane.oops.clone(), w.pane.tab().loading, w.pane.tab().words.clone())));
            }
            let mut m = MSG::default();
            while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&m) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn press(h: HWND, k: VIRTUAL_KEY, with: &[VIRTUAL_KEY]) {
        let mut state = [0u8; 256];
        with.iter().for_each(|k| state[k.0 as usize] = 0x80);
        unsafe {
            SetKeyboardState(&state).unwrap();
            SendMessageW(h, WM_KEYDOWN, Some(WPARAM(k.0 as usize)), None);
            SetKeyboardState(&[0; 256]).unwrap();
        }
    }
    fn names() -> Vec<String> {
        with(|w| (0..w.pane.tab().order.len()).map(|i| w.pane.tab().shown(i).unwrap().name.clone()).collect()).unwrap()
    }
    fn chosen() -> Vec<String> {
        with(|w| w.pane.tab().chosen().into_iter().map(|e| e.name).collect()).unwrap()
    }
    fn answer(h: HWND, text: &str) {
        until("a box to type in", || with(|w| w.typing.is_some()).unwrap());
        let e = hwnd(with(|w| w.typing.as_ref().unwrap().0).unwrap());
        unsafe {
            SetWindowTextW(e, &HSTRING::from(text)).unwrap();
            SendMessageW(e, WM_KEYDOWN, Some(WPARAM(VK_RETURN.0 as usize)), None);
        }
        until("the answer", || with(|w| w.typing.is_none()).unwrap());
        let _ = h;
    }

    /// The whole window, on a desktop of its own that nobody sees.
    #[test]
    fn a_window_does_what_explorer_does() {
        let dir = std::env::temp_dir().join(format!("lasur-files-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        ["one", "two", "three"].iter().for_each(|f| std::fs::write(dir.join(f), f).unwrap());
        std::fs::write(dir.join("Sub").join("inner"), "x").unwrap();
        let at = dir.clone();
        let r = std::thread::spawn(move || unsafe {
            let d = CreateDesktopW(w!("LeisteFiles"), None, None, Default::default(), GENERIC_ALL.0, None).unwrap();
            SetThreadDesktop(d).unwrap();
            RoInitialize(RO_INIT_SINGLETHREADED).unwrap();
            let _q = CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })
                .unwrap();
            OleInitialize(None).unwrap();
            let h = open_window(&at.to_string_lossy()).unwrap();
            // Folders first, and then by name.
            until("the files", || with(|w| !w.pane.tab().loading).unwrap());
            assert_eq!(names(), ["Sub", "one", "three", "two"]);
            // Painting works, and says where everything is.
            with(|w| {
                w.dirty = (true, true);
                w.paint().unwrap();
                assert!([Do::Close, Do::NewFolder, Do::Address, Do::Search, Do::Info].iter().all(|d| w.pane.spots.iter().any(|s| s.act == *d)));
                w.publish(h);
            });
            // A click on the second, and Shift and the arrow for one more.
            let (x, y) = with(|w| (w.pane.areas().list.x + 40.0, w.pane.areas().list.y + 48.0, w.pane.k)).map(|(x, y, k)| ((x * k) as isize, (y * k) as isize)).unwrap();
            let l = LPARAM(y << 16 | x);
            SendMessageW(h, WM_LBUTTONDOWN, None, Some(l));
            SendMessageW(h, WM_LBUTTONUP, None, Some(l));
            assert_eq!(chosen(), ["one"]);
            press(h, VK_DOWN, &[VK_SHIFT]);
            assert_eq!(chosen(), ["one", "three"]);
            press(h, VK_A, &[VK_CONTROL]);
            assert_eq!(chosen().len(), 4);
            // Letters lead to a file, F2 gives it another name, and Ctrl+Z the old one.
            "tw".encode_utf16().for_each(|c| _ = SendMessageW(h, WM_CHAR, Some(WPARAM(c as usize)), None));
            assert_eq!(chosen(), ["two"]);
            press(h, VK_F2, &[]);
            answer(h, "four");
            until("the new name", || at.join("four").exists() && names().contains(&"four".into()));
            assert_eq!(std::fs::read_to_string(at.join("four")).unwrap(), "two");
            let ready = |d: Do| until("something to take back", || with(|w| w.pane.can(d)).unwrap());
            ready(Do::Undo);
            press(h, VK_Z, &[VK_CONTROL]);
            until("the old name", || at.join("two").exists() && names().contains(&"two".into()) && chosen() == ["two"]);
            ready(Do::Redo);
            press(h, VK_Y, &[VK_CONTROL]);
            until("the new name again", || at.join("four").exists() && names().contains(&"four".into()));
            // Several at once get the same name and a number, and one Ctrl+Z takes back all of them.
            press(h, VK_A, &[VK_CONTROL]);
            press(h, VK_F2, &[]);
            answer(h, "Trip");
            until("the same name for all", || ["Trip (1)", "Trip (2)", "Trip (3)", "Trip (4)"].iter().all(|n| at.join(n).exists() && names().iter().any(|x| x == n)));
            ready(Do::Undo);
            press(h, VK_Z, &[VK_CONTROL]);
            until("their own names", || ["Sub", "one", "three", "four"].iter().all(|n| at.join(n).exists() && names().iter().any(|x| x == n)));
            assert_eq!(std::fs::read_to_string(at.join("three")).unwrap(), "three");

            // Columns: wider by their edge, elsewhere by their name, gone and back by the menu.
            let paint = || with(|w| w.paint().map(|_| ()).unwrap()).unwrap();
            let columns = || with(|w| w.pane.columns()).unwrap();
            let drag = |from: f32, by: f32| {
                let at = |x: f32| with(|w| (w.pane.heads_area().unwrap(), w.pane.k)).map(|(a, k)| LPARAM((((a.y + 10.0) * k) as isize) << 16 | ((a.x + x) * k) as isize)).unwrap();
                SendMessageW(h, WM_LBUTTONDOWN, None, Some(at(from)));
                SendMessageW(h, WM_MOUSEMOVE, None, Some(at(from + by / 2.0)));
                SendMessageW(h, WM_MOUSEMOVE, None, Some(at(from + by)));
                paint();
                SendMessageW(h, WM_LBUTTONUP, None, Some(at(from + by)));
            };
            let was = columns();
            drag(was[0].w, -60.0);
            let now = columns();
            assert!((was[0].w - now[0].w - 60.0).abs() < 2.0 && now[1] == was[1], "{was:?} {now:?}");
            drag(20.0, now[0].w + now[1].w - 30.0);
            assert_eq!(columns().iter().map(|c| c.what).collect::<Vec<_>>(), [Sort::Date, Sort::Name, Sort::Kind, Sort::Size]);
            assert_eq!(with(|w| w.pane.tab().view.sort), Some(Sort::Name));
            // Only a click sorts.
            drag(20.0, 0.0);
            assert_eq!(with(|w| w.pane.tab().view.sort), Some(Sort::Date));
            act(h, Do::Sort(Sort::Name));
            [Sort::Created, Sort::Dimensions, Sort::Title, Sort::Length, Sort::Ending].iter().for_each(|s| act(h, Do::Column(*s)));
            act(h, Do::Column(Sort::Kind));
            act(h, Do::Column(Sort::Name));
            assert_eq!(columns().len(), 8);
            // They no longer fit, so they can be moved to the side, and the name with them.
            let name = with(|w| w.pane.name_cell().0).unwrap();
            SendMessageW(h, WM_MOUSEHWHEEL, Some(WPARAM(120 << 16)), None);
            assert!(with(|w| w.pane.side_thumb().is_some() && w.pane.name_cell().0 < name).unwrap());
            paint();
            act(h, Do::Fit(None));
            assert!(columns().iter().all(|c| c.w > 40.0 && c.w < 400.0));
            act(h, Do::Pop(Pop::Columns));
            paint();
            act(h, Do::Pop(Pop::Columns));
            act(h, Do::Standard);
            paint();
            assert_eq!(columns(), was);
            // A new folder asks for its name.
            press(h, VK_N, &[VK_CONTROL, VK_SHIFT]);
            answer(h, "Neu");
            until("the new folder", || at.join("Neu").is_dir() && names().contains(&"Neu".into()));
            // What another program does is seen as well.
            std::fs::write(at.join("five"), "").unwrap();
            until("a file from elsewhere", || names().contains(&"five".into()));
            // Into a folder and back, where it is still chosen.
            with(|w| w.find.0.clear());
            "su".encode_utf16().for_each(|c| _ = SendMessageW(h, WM_CHAR, Some(WPARAM(c as usize)), None));
            assert_eq!(chosen(), ["Sub"]);
            press(h, VK_RETURN, &[]);
            until("the folder in it", || names() == ["inner"]);
            press(h, VK_BACK, &[]);
            until("the way back", || names().len() == 6 && chosen() == ["Sub"]);
            // Tabs.
            press(h, VK_T, &[VK_CONTROL]);
            assert_eq!(with(|w| (w.pane.tabs.len(), w.pane.on)), Some((2, 1)));
            press(h, VK_W, &[VK_CONTROL]);
            assert_eq!(with(|w| (w.pane.tabs.len(), w.pane.on)), Some((1, 0)));
            // An address, and words to look for.
            press(h, VK_L, &[VK_CONTROL]);
            answer(h, &at.join("Sub").to_string_lossy());
            until("the address", || names() == ["inner"]);
            act(h, Do::Up);
            until("one up", || names().len() == 6);
            press(h, VK_F, &[VK_CONTROL]);
            answer(h, "inne");
            until("what was looked for", || names() == ["inner"]);
            act(h, Do::EndSearch);
            until("everything again", || names().len() == 6);
            // Every way to show them can be painted.
            for m in Mode::ALL {
                act(h, Do::Mode(m));
                act(h, Do::Group);
                act(h, Do::Pop(Pop::View));
                with(|w| w.paint().unwrap());
            }
            act(h, Do::Pop(Pop::View));
            // Files that lie on another folder go there, and come back.
            let ids: Vec<Id> = with(|w| w.pane.tab().all.iter().filter(|e| e.name == "one").map(|e| e.id.clone()).collect()).unwrap();
            drag::Ground::take(&Floor, ids, Id::parse(&at.join("Neu").to_string_lossy()).unwrap(), true);
            until("the file moves", || at.join("Neu").join("one").exists() && !names().contains(&"one".into()));
            // The last thing is the file and not the folder made before.
            until("the note about it", || with(|w| !w.pane.tab().loading).unwrap() && !fileops::busy());
            act(h, Do::Undo);
            until("the file comes back", || at.join("one").exists() && names().contains(&"one".into()));
            until("nothing is left to do", || !fileops::busy());
            uia::forget(util::id(h));
            let _ = RevokeDragDrop(h);
            drop(WIN.take());
            let _ = DestroyWindow(h);
        })
        .join();
        std::fs::remove_dir_all(&dir).unwrap();
        r.unwrap();
    }
    #[test]
    #[ignore = "measures this computer"]
    fn how_long_painting_takes() {
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED).unwrap() };
        let _q =
            unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA }) }
                .unwrap();
        let gfx = Gfx::new().unwrap();
        let pal = crate::state::palette(true, smooth_core::color::rgb(0x7aa2f7), &Default::default());
        for (w, h) in [(1180.0, 740.0), (2560.0, 1400.0)] {
            let mut p = Pane::new(gfx.clone(), pal, Prefs::default(), 0, vec![Id::parse(r"C:\Windows\System32").unwrap()]);
            p.size = (w, h);
            p.hear_all(Duration::from_millis(1500));
            let (chrome, list) = (gfx.layer().unwrap(), gfx.layer().unwrap());
            let a = p.areas().list;
            for round in 0..3 {
                let t = Instant::now();
                chrome.paint(w, h, 1.0, |d| p.chrome(d)).unwrap();
                let c = t.elapsed();
                p.scroll(320.0);
                p.tab_mut().scroll += 320.0;
                let t = Instant::now();
                list.paint(a.w, a.h, 1.0, |d| p.list(d)).unwrap();
                println!("{w}x{h} round {round}: around {c:?}, {} files {:?}", p.tab().order.len(), t.elapsed());
                p.hear_all(Duration::from_millis(300));
            }
        }
    }
}
