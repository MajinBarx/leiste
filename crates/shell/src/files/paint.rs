//! How the window with files looks. Three layers: what stands around the files, the files, and an open menu.
use super::pane::*;
use crate::ui::g;
use smooth_compose::{Align, Painter, TextStyle};
use smooth_core::color::Color;
use smooth_core::files::*;
use smooth_core::i18n::{plural, tr};
use smooth_core::{rect, Rect};
use smooth_platform::folder::{size_text, Entry};

mod s {
    pub const BACK: char = '\u{E72B}';
    pub const FORWARD: char = '\u{E72A}';
    pub const UP: char = '\u{E74A}';
    pub const RELOAD: char = '\u{E72C}';
    pub const FOLDER: char = '\u{E8F4}';
    pub const CUT: char = '\u{E8C6}';
    pub const COPY: char = '\u{E8C8}';
    pub const PASTE: char = '\u{E77F}';
    pub const RENAME: char = '\u{E8AC}';
    pub const DELETE: char = '\u{E74D}';
    pub const SORT: char = '\u{E8CB}';
    pub const VIEW: char = '\u{ECA5}';
    pub const MORE: char = '\u{E712}';
    pub const CHECK: char = '\u{E73E}';
    pub const NEXT: char = '\u{E76C}';
    pub const DOWN: char = '\u{E70D}';
    pub const ADD: char = '\u{E710}';
    pub const MAX: char = '\u{E922}';
    pub const RESTORE: char = '\u{E923}';
}
fn style(size: f32, weight: u16, color: Color) -> TextStyle {
    TextStyle { size, weight, align: Align::Left, color, wrap: false }
}
fn right(t: TextStyle) -> TextStyle {
    TextStyle { align: Align::Right, ..t }
}
fn middle(t: TextStyle) -> TextStyle {
    TextStyle { align: Align::Center, ..t }
}

pub fn sort_name(s: Sort) -> &'static str {
    match s {
        Sort::Name => tr("Name"),
        Sort::Date => tr("Date"),
        Sort::Kind => tr("Type"),
        Sort::Size => tr("Size"),
        Sort::From => tr("Location"),
        Sort::Created => tr("Created"),
        Sort::Ending => tr("Ending"),
        Sort::Dimensions => tr("Dimensions"),
        Sort::Length => tr("Length"),
        Sort::Title => tr("Title"),
        Sort::Artists => tr("Artists"),
    }
}
fn mode_name(m: Mode) -> &'static str {
    match m {
        Mode::Huge => tr("Very large pictures"),
        Mode::Large => tr("Large pictures"),
        Mode::Medium => tr("Medium pictures"),
        Mode::Small => tr("List"),
        Mode::Details => tr("Details"),
        Mode::Tiles => tr("Tiles"),
    }
}
impl Pane {
    /// A place that can be clicked. Says whether the pointer is on it.
    fn spot(&mut self, r: Rect, act: Do, name: &str, on: Option<bool>) -> bool {
        self.spots.push(Spot { r, act, name: name.into(), on });
        r.contains(self.over.0, self.over.1) && self.pop.is_none()
    }
    fn button(&mut self, p: &Painter, r: Rect, glyph: char, act: Do, name: &str) {
        let c = self.pal;
        let can = self.can(act);
        if can && self.spot(r, act, name, None) {
            p.fill(r, 9.0, c.track);
        }
        p.icon(glyph, r, 14.0, if can { c.text } else { c.faint.alpha(c.faint.a * 0.6) });
    }
    /// With a word beside the sign.
    fn named(&mut self, p: &Painter, a: &mut Rect, glyph: char, act: Do, name: &str) {
        let c = self.pal;
        let w = p.measure(name, 12.5, 500) + 52.0;
        let r = a.cut_left(w).center(w - 4.0, 32.0);
        if self.spot(r, act, name, None) {
            p.fill(r, 9.0, c.track);
        }
        let mut q = r.inset(10.0, 0.0);
        p.icon(glyph, q.cut_left(16.0), 14.0, c.text);
        q.cut_left(8.0);
        p.text(name, q, style(12.5, 500, c.text));
    }

    pub fn chrome(&mut self, p: &mut Painter) {
        let c = self.pal;
        let a = self.areas();
        self.spots.clear();
        // Tabs, and the three signs of every window.
        let mut t = a.tabs;
        for (glyph, act, name) in [(g::CLOSE, Do::Close, tr("Close")), (if self.maximized { s::RESTORE } else { s::MAX }, Do::Maximize, tr("Maximize")), (g::MINIMIZE, Do::Minimize, tr("Minimize"))] {
            let r = t.cut_right(44.0).center(38.0, 30.0);
            if self.spot(r, act, name, None) {
                p.fill(r, 9.0, if act == Do::Close { c.bad.alpha(0.8) } else { c.track });
            }
            p.icon(glyph, r, 11.0, c.text);
        }
        t.cut_left(10.0);
        let w = ((t.w - 90.0) / self.tabs.len() as f32).clamp(60.0, 210.0);
        for i in 0..self.tabs.len() {
            let r = t.cut_left(w).center(w - 4.0, 32.0);
            let (on, name) = (i == self.on, self.tabs[i].name.clone());
            let over = self.spot(r, Do::Tab(i), &name, Some(on));
            if on || over {
                p.fill(r, 10.0, if on { c.raised } else { c.glow });
            }
            let mut q = r.inset(12.0, 0.0);
            if on || over || w > 110.0 {
                let x = q.cut_right(20.0).offset(6.0, 0.0).center(22.0, 22.0);
                if self.spot(x, Do::CloseTab(i), tr("Close tab"), None) {
                    p.fill(x, 7.0, c.track);
                }
                p.icon(g::CLOSE, x, 8.5, c.dim);
            }
            p.text(&name, q, style(12.5, if on { 600 } else { 400 }, if on { c.text } else { c.dim }));
        }
        self.button(p, t.cut_left(38.0).center(30.0, 30.0), s::ADD, Do::NewTab, tr("New tab"));

        // The way here, and looking for something.
        let mut n = a.nav.inset(8.0, 0.0);
        for (glyph, act, name) in [(s::BACK, Do::Back, tr("Back")), (s::FORWARD, Do::Forward, tr("Forward")), (s::UP, Do::Up, tr("Up")), (s::RELOAD, Do::Reload, tr("Refresh"))] {
            self.button(p, n.cut_left(38.0).center(34.0, 34.0), glyph, act, name);
        }
        n.cut_left(6.0);
        let q = n.cut_right((n.w * 0.32).clamp(90.0, 260.0)).center_y(34.0);
        n.cut_right(8.0);
        let words = self.tab().words.clone();
        p.fill(q, 17.0, c.well);
        self.spot(q, Do::Search, tr("Search"), None);
        let mut r = q.inset(12.0, 0.0);
        p.icon(g::SEARCH, r.cut_left(16.0), 13.0, c.dim);
        r.cut_left(8.0);
        if words.is_empty() {
            p.text(tr("Search"), r, style(12.5, 400, c.faint));
        } else {
            let x = r.cut_right(18.0).center(22.0, 22.0);
            p.icon(g::CLOSE, x, 9.0, c.dim);
            self.spot(x, Do::EndSearch, tr("Close"), None);
            p.text(&words, r, style(12.5, 500, c.text));
        }
        self.address(p, n.center_y(34.0));

        // What can be done.
        let mut b = a.tools.inset(8.0, 0.0);
        if self.in_bin() {
            self.named(p, &mut b, s::DELETE, Do::Empty, tr("Empty"));
            self.named(p, &mut b, '\u{E845}', Do::Restore, tr("Restore"));
        } else {
            self.named(p, &mut b, s::FOLDER, Do::NewFolder, tr("New folder"));
        }
        for (glyph, act, name) in
            [(s::CUT, Do::Cut, tr("Cut")), (s::COPY, Do::Copy, tr("Copy")), (s::PASTE, Do::Paste, tr("Paste")), (s::RENAME, Do::Rename, tr("Rename")), (s::DELETE, Do::Delete, tr("Delete"))]
        {
            self.button(p, b.cut_left(38.0).center(34.0, 32.0), glyph, act, name);
        }
        b.cut_left(6.0);
        p.fill(rect(b.x, b.cy() - 9.0, 1.0, 18.0), 0.0, c.line);
        b.cut_left(6.0);
        for (glyph, pop, name) in [(s::SORT, Pop::Sort, tr("Sort")), (s::VIEW, Pop::View, tr("View"))] {
            self.named(p, &mut b, glyph, Do::Pop(pop), name);
        }
        let info = b.cut_right(38.0).center(34.0, 32.0);
        self.button(p, b.cut_left(38.0).center(34.0, 32.0), s::MORE, Do::Pop(Pop::More), tr("More"));
        if self.prefs.info {
            p.fill(info, 9.0, c.accent.alpha(0.25));
        }
        self.button(p, info, g::INFO, Do::Info, tr("Details"));

        self.tree(p, a.side);
        p.fill(a.sheet, 14.0, c.card);
        if let Some(r) = self.heads_area() {
            self.heads(p, r);
        }
        if let Some(r) = a.info {
            self.info(p, r);
        }
        self.status(p, a.status.inset(18.0, 0.0));
        if let (Some(s), None) = (self.ring.and_then(|i| self.spots.get(i)), self.pop) {
            p.stroke(s.r, 9.0, 2.0, c.accent);
        }
    }
    fn address(&mut self, p: &mut Painter, a: Rect) {
        let c = self.pal;
        p.fill(a, 17.0, c.well);
        self.spot(a, Do::Address, tr("Address"), None);
        let way: Vec<String> = self.tab().crumbs.iter().map(|w| w.1.clone()).collect();
        let wide: Vec<f32> = way.iter().map(|w| (p.measure(w, 12.5, 500) + 16.0).min(220.0)).collect();
        // The end of the way matters most.
        let mut from = 0;
        while from + 1 < way.len() && wide[from..].iter().sum::<f32>() + (way.len() - from) as f32 * 14.0 > a.w - 40.0 {
            from += 1;
        }
        let mut q = a.inset(10.0, 0.0);
        for i in from..way.len() {
            if i > 0 {
                p.icon(s::NEXT, q.cut_left(14.0), 8.0, c.faint);
            }
            let r = q.cut_left(wide[i].min(q.w)).center_y(26.0);
            let last = i + 1 == way.len();
            let target = self.target.as_ref().is_some_and(|t| *t == self.tab().crumbs[i].0);
            if self.spot(r, Do::Crumb(i), &way[i], None) || target {
                p.fill(r, 8.0, if target { c.accent.alpha(0.4) } else { c.track });
            }
            p.text(&way[i], r.inset(8.0, 0.0), style(12.5, if last { 600 } else { 400 }, if last { c.text } else { c.dim }));
        }
    }
    fn tree(&mut self, p: &mut Painter, a: Rect) {
        if a.w < 20.0 {
            return;
        }
        let c = self.pal;
        p.clip(a);
        let (here, key) = (self.tab().at.clone(), self.tab().key.clone());
        for i in 0..self.tree.len() {
            let r = rect(a.x + 8.0, a.y + i as f32 * NODE - self.tree_scroll, a.w - 14.0, NODE);
            if !p.sees(r) {
                continue;
            }
            let (e, depth, open) = (self.tree[i].e.clone(), self.tree[i].depth, self.tree[i].open);
            let on = e.id == here || e.path.as_ref() == Some(&key);
            let q = r.inset(0.0, 1.0);
            let seen = rect(q.x, q.y.max(a.y), q.w, q.bottom().min(a.bottom()) - q.y.max(a.y));
            let over = self.spot(seen, Do::Node(i), &e.name, Some(on));
            if self.target.as_ref() == Some(&e.id) {
                p.fill(q, 9.0, c.accent.alpha(0.4));
            } else if on {
                p.fill(q, 9.0, c.raised);
            } else if over {
                p.fill(q, 9.0, c.glow);
            }
            let mut q = q.inset(4.0, 0.0);
            q.cut_left(depth as f32 * 12.0);
            let f = q.cut_left(18.0);
            self.spot(f, Do::Fold(i), &e.name, Some(open));
            p.icon(if open { s::DOWN } else { s::NEXT }, f, 8.0, c.faint);
            self.draw_icon(p, &e, q.cut_left(18.0).center(18.0, 18.0), 1.0);
            q.cut_left(8.0);
            p.text(&e.name, q, style(12.5, if depth == 0 { 600 } else { 400 }, c.text));
        }
        p.unclip();
    }
    fn draw_icon(&mut self, p: &Painter, e: &Entry, r: Rect, opacity: f32) {
        match self.picture(e, r.w) {
            Some(b) => p.image_fit(&b, r, opacity),
            None => p.icon(if e.folder { g::FOLDER } else { '\u{E8A5}' }, r, r.w * 0.7, self.pal.faint),
        }
    }
    fn heads(&mut self, p: &mut Painter, a: Rect) {
        let c = self.pal;
        let (v, side) = (self.tab().view.clone(), self.tab().side);
        let columns = self.columns();
        let over = a.contains(self.over.0, self.over.1);
        p.clip(a);
        let mut x = a.x - side;
        for (i, Column { what: sort, w }) in columns.iter().copied().enumerate() {
            let r = rect(x, a.y, w, a.h);
            x += w;
            let seen = rect(r.x.max(a.x), r.y, r.right().min(a.right()) - r.x.max(a.x), r.h);
            if seen.w <= 0.0 {
                continue;
            }
            let name = sort_name(sort);
            let lifted = self.lifted.is_some_and(|l| l.0 == i);
            if self.spot(seen, Do::Sort(sort), name, Some(v.sort == sort)) || lifted {
                p.fill(r.inset(0.0, 3.0), 7.0, if lifted { c.accent.alpha(0.3) } else { c.glow });
            }
            // Where they can be made wider.
            if over || v.columns.len() > 1 {
                p.fill(rect(r.right() - 1.0, r.cy() - 7.0, 1.0, 14.0), 0.0, c.line);
            }
            let q = r.inset(10.0, 0.0);
            let on = v.sort == sort;
            p.text(name, q, style(12.0, if on { 600 } else { 400 }, if on { c.text } else { c.dim }));
            if on {
                p.icon(if v.down { s::DOWN } else { '\u{E70E}' }, rect((q.x + p.measure(name, 12.0, 600) + 6.0).min(r.right() - 14.0), r.y, 12.0, r.h), 8.0, c.dim);
            }
        }
        if let Some((_, at)) = self.lifted {
            let n = slot(&columns, at - a.x + side);
            let x = a.x - side + columns[..n].iter().map(|c| c.w).sum::<f32>();
            p.fill(rect((x - 1.5).clamp(a.x, a.right() - 3.0), a.y + 2.0, 3.0, a.h - 4.0), 1.5, c.accent);
        }
        p.unclip();
    }
    fn info(&mut self, p: &mut Painter, a: Rect) {
        let c = self.pal;
        let chosen = self.tab().chosen();
        let mut a = a.inset(16.0, 6.0);
        let [e] = chosen.as_slice() else {
            let text = if chosen.is_empty() { tr("Choose a file to see more about it").to_string() } else { tr("Selected: {}").replace("{}", &chosen.len().to_string()) };
            return p.text(&text, a.cut_top(80.0), TextStyle { wrap: true, ..middle(style(12.5, 400, c.dim)) });
        };
        let side = a.w.min(220.0);
        let r = a.cut_top(side + 14.0).center(side, side);
        self.draw_icon(p, e, r, 1.0);
        let h = p.height(&e.name, 14.0, 600, a.w).min(60.0);
        p.text(&e.name, a.cut_top(h), TextStyle { wrap: true, ..middle(style(14.0, 600, c.text)) });
        a.cut_top(12.0);
        let mut lines = vec![(sort_name(Sort::Kind).to_string(), e.kind.clone())];
        if let Some(t) = self.told.as_ref().filter(|t| t.0 == e.id) {
            lines.extend(t.1.iter().cloned());
        }
        for (name, text) in lines {
            if a.h < 40.0 {
                break;
            }
            p.text(&name, a.cut_top(16.0), style(11.0, 400, c.faint));
            let h = p.height(&text, 12.5, 400, a.w).min(50.0);
            p.text(&text, a.cut_top(h), TextStyle { wrap: true, ..style(12.5, 400, c.text) });
            a.cut_top(8.0);
        }
    }
    fn status(&mut self, p: &Painter, mut a: Rect) {
        let c = self.pal;
        if let Some((e, _)) = self.oops.as_ref().filter(|o| o.1.elapsed().as_secs() < 8) {
            return p.text(e, a, style(12.0, 500, c.bad));
        }
        let t = self.tab();
        let mut text = plural(t.all.len() as u64, "item", "items");
        let chosen = t.chosen();
        if !chosen.is_empty() {
            text += &format!("   |   {}", tr("Selected: {}").replace("{}", &chosen.len().to_string()));
            let sum: u64 = chosen.iter().filter_map(|e| e.size).sum();
            if chosen.iter().all(|e| e.size.is_some()) {
                text += &format!("   {}", size_text(sum));
            }
        }
        let busy = t.loading.then(|| if t.words.is_empty() { tr("Loading…") } else { tr("Searching…") });
        if let Some(b) = busy {
            p.text(b, a.cut_right(160.0), right(style(12.0, 400, c.dim)));
        }
        p.text(&text, a, style(12.0, 400, c.dim));
    }

    /// The files, on an area that is only as large as what can be seen of them.
    pub fn list(&mut self, p: &mut Painter) {
        let c = self.pal;
        let places = self.places();
        let (mode, scroll) = (self.tab().view.mode, self.tab().scroll);
        let area = p.area();
        if self.tab().order.is_empty() {
            let t = self.tab();
            let text = match &t.failed {
                Some(e) => e.as_str(),
                None if t.loading => "",
                None if t.words.is_empty() => tr("This folder is empty"),
                None => tr("Nothing found"),
            };
            return p.text(text, area.inset(40.0, 0.0), TextStyle { wrap: true, ..middle(style(13.0, 400, c.dim)) });
        }
        for (i, r) in places.heads.iter().enumerate() {
            let r = r.offset(0.0, -scroll);
            if p.sees(r) {
                let (name, n) = &self.tab().groups[i];
                p.text(&format!("{name}   {n}"), r.inset(8.0, 0.0), style(12.5, 600, c.accent));
            }
        }
        let columns = self.columns();
        let (hot, _) = if self.pop.is_none() && self.band.is_none() { self.at(self.over.0, self.over.1) } else { (None, (0.0, 0.0)) };
        for (i, r) in places.files.iter().enumerate() {
            let r = r.offset(0.0, -scroll);
            if !p.sees(r) {
                continue;
            }
            let Some(e) = self.tab().shown(i).cloned() else { continue };
            let q = if mode == Mode::Details { r.inset(0.0, 1.0) } else { r.inset(3.0, 3.0) };
            let chosen = self.tab().chosen.contains(&e.id);
            if self.target.as_ref() == Some(&e.id) {
                p.fill(q, 9.0, c.accent.alpha(0.45));
            } else if chosen {
                p.fill(q, 9.0, c.accent.alpha(if hot == Some(i) { 0.34 } else { 0.26 }));
            } else if hot == Some(i) {
                p.fill(q, 9.0, c.glow);
            }
            if self.tab().focus.as_ref() == Some(&e.id) {
                p.stroke(q, 9.0, 1.0, c.accent.alpha(0.7));
            }
            let faint = if e.hidden || self.cut.contains(&e.id) { 0.5 } else { 1.0 };
            self.file(p, &e, q, mode, &columns, faint);
        }
        if let Some(b) = self.band {
            let b = b.offset(0.0, -scroll);
            p.fill(b, 4.0, c.accent.alpha(0.18));
            p.stroke(b, 4.0, 1.0, c.accent.alpha(0.8));
        }
        if places.height > area.h {
            let (y, h) = self.thumb();
            p.fill(rect(area.w - 6.0, y, 4.0, h), 2.0, c.faint);
        }
        if let Some((x, w)) = self.side_thumb() {
            p.fill(rect(x, area.h - 6.0, w, 4.0), 2.0, c.faint);
        }
    }
    fn file(&mut self, p: &mut Painter, e: &Entry, r: Rect, mode: Mode, columns: &[Column], faint: f32) {
        let c = self.pal;
        let (text, dim) = (c.text.alpha(c.text.a * faint), c.dim.alpha(c.dim.a * faint));
        let px = mode.icon();
        if mode.is_grid() {
            let mut q = r.inset(4.0, 6.0);
            self.draw_icon(p, e, q.cut_top(px).center(px, px), faint);
            q.cut_top(4.0);
            return p.text(&e.name, q, TextStyle { wrap: true, ..middle(style(12.0, 400, text)) });
        }
        let mut q = r.inset(8.0, 0.0);
        if mode == Mode::Tiles {
            self.draw_icon(p, e, q.cut_left(px).center(px, px), faint);
            q.cut_left(10.0);
            let mut q = q.inset(0.0, 8.0);
            if let Some((free, all)) = e.space {
                p.text(&e.name, q.cut_top(16.0), style(12.5, 500, text));
                let b = q.cut_top(10.0).center_y(5.0);
                p.fill(b, 2.5, c.track);
                let used = if all > 0 { 1.0 - free as f32 / all as f32 } else { 0.0 };
                p.fill(rect(b.x, b.y, b.w * used, b.h), 2.5, if used > 0.9 { c.bad } else { c.accent });
                return p.text(&format!("{} / {}", tr("{} free").replace("{}", &size_text(free)), size_text(all)), q, style(11.0, 400, dim));
            }
            p.text(&e.name, q.cut_top(17.0), style(12.5, 500, text));
            p.text(&e.kind, q.cut_top(15.0), style(11.0, 400, dim));
            return p.text(&self.tab().value(e, Sort::Size), q, style(11.0, 400, dim));
        }
        if mode == Mode::Small {
            self.draw_icon(p, e, q.cut_left(px).center(px, px), faint);
            q.cut_left(8.0);
            return p.text(&e.name, q, style(12.5, 400, text));
        }
        let mut x = r.x - self.tab().side;
        for Column { what: sort, w } in columns.iter().copied() {
            let mut cell = rect(x, r.y, w, r.h).inset(10.0, 0.0);
            x += w;
            if cell.right() < r.x || cell.x > r.right() {
                continue;
            }
            if sort == Sort::Name {
                self.draw_icon(p, e, cell.cut_left(px).center(px, px), faint);
                cell.cut_left(10.0);
            }
            p.text(&self.tab().value(e, sort), cell, if sort == Sort::Name { style(12.5, 400, text) } else { style(12.0, 400, dim) });
        }
    }

    /// The rows of an open menu: a sign if it is chosen, its name and what it does.
    fn rows(&self, pop: Pop) -> Vec<Option<(bool, &'static str, Do)>> {
        let v = &self.tab().view;
        match pop {
            Pop::Sort => {
                let by = |s: Sort| Some((v.sort == s, sort_name(s), Do::Sort(s)));
                let usual = [Sort::Name, Sort::Date, Sort::Kind, Sort::Size];
                let more = self.columns().into_iter().map(|c| c.what).filter(|s| !usual.contains(s));
                let mut r: Vec<_> = usual.into_iter().chain(more).map(by).collect();
                r.extend([None, Some((v.down, tr("Descending"), Do::Down)), Some((v.group, tr("In groups"), Do::Group))]);
                r
            }
            Pop::View => {
                let mut r: Vec<_> = Mode::ALL.iter().map(|m| Some((v.mode == *m, mode_name(*m), Do::Mode(*m)))).collect();
                r.extend([None, Some((self.shows.0, tr("Hidden files"), Do::Hidden)), Some((self.shows.1, tr("Endings of names"), Do::Endings)), None]);
                r.extend([Some((false, tr("Columns…"), Do::Pop(Pop::Columns))), Some((false, tr("Like this in every folder"), Do::Everywhere))]);
                r
            }
            Pop::Columns => {
                let on = self.columns();
                let mut r: Vec<_> = Sort::ALL.iter().map(|s| Some((on.iter().any(|c| c.what == *s), sort_name(*s), Do::Column(*s)))).collect();
                r.extend([
                    None,
                    Some((false, tr("Fit the widths"), Do::Fit(None))),
                    Some((false, tr("Standard columns"), Do::Standard)),
                    Some((false, tr("Like this in every folder"), Do::Everywhere)),
                ]);
                r
            }
            Pop::More => vec![
                Some((false, tr("Undo"), Do::Undo)),
                Some((false, tr("Redo"), Do::Redo)),
                None,
                Some((false, tr("Select all"), Do::All)),
                Some((false, tr("Invert selection"), Do::Invert)),
                Some((false, tr("Copy the path"), Do::CopyPath)),
                None,
                Some((false, tr("Open terminal here"), Do::Terminal)),
                Some((false, tr("New window"), Do::NewWindow)),
                Some((false, tr("Properties"), Do::Properties)),
            ],
        }
    }
    /// How high a row is: less if the window has no room for all of them.
    fn row(&self, rows: usize) -> f32 {
        ((self.size.1 - 50.0) / rows as f32).clamp(18.0, 32.0)
    }
    /// Where a menu opens for the button it belongs to.
    pub fn pop_place(&self, pop: Pop, from: Rect) -> Rect {
        let rows = self.rows(pop);
        let w = rows.iter().flatten().map(|r| self.gfx.shared.measure(r.1, 12.5, 500, None).0).fold(120.0, f32::max) + 60.0;
        let h = rows.iter().map(|r| if r.is_some() { self.row(rows.len()) } else { 9.0 }).sum::<f32>() + 12.0;
        rect(from.x.min(self.size.0 - w - 8.0).max(8.0), (from.bottom() + 4.0).min(self.size.1 - h - 8.0).max(8.0), w, h)
    }
    /// On an area as large as the menu.
    pub fn menu(&mut self, p: &mut Painter) {
        let Some((pop, at)) = self.pop else { return };
        let c = self.pal;
        let a = p.area().inset(1.0, 1.0);
        p.fill(a, 14.0, c.solid.alpha(1.0));
        p.fill(a, 14.0, c.card);
        p.stroke(a, 14.0, 1.0, c.line);
        let mut q = a.inset(5.0, 5.0);
        // Below an open menu nothing else can be clicked.
        self.spots.clear();
        let rows = self.rows(pop);
        let high = self.row(rows.len());
        for row in rows {
            let Some((on, name, act)) = row else {
                let r = q.cut_top(9.0);
                p.fill(rect(r.x + 6.0, r.cy(), r.w - 12.0, 1.0), 0.0, c.line);
                continue;
            };
            let r = q.cut_top(high);
            let can = self.can(act);
            let spot = r.offset(at.x, at.y);
            if can {
                self.spots.push(Spot { r: spot, act, name: name.into(), on: Some(on) });
                if spot.contains(self.over.0, self.over.1) || self.ring == Some(self.spots.len() - 1) {
                    p.fill(r, 9.0, c.track);
                }
            }
            let mut r = r.inset(8.0, 0.0);
            let sign = r.cut_left(20.0);
            if on {
                p.icon(s::CHECK, sign, 12.0, c.accent);
            }
            r.cut_left(6.0);
            p.text(name, r, style(12.5, 500, if can { c.text } else { c.faint }));
        }
    }
}
