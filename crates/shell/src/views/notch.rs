//! The notch: the pill as a black piece of the upper edge of the screen. Pointed at, it opens into
//! a wide panel with everything behind a row of icons.
use super::bar::{music_color, volume_glyph};
use super::{folder, home, quick, start};
use crate::call::{Cmd, Voice};
use crate::overlay::grows_from;
use crate::state::*;
use crate::ui::*;
use smooth_compose::Bitmap;
use smooth_core::color::{rgb, Color};
use smooth_core::config::Island;
use smooth_core::date::{countdown, minutes};
use smooth_core::discord::{Person, Room};
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};

/// Its height at rest, and the size of a notification.
pub const REST: f32 = 36.0;
pub const TOAST: (f32, f32) = (440.0, 78.0);
/// The height of a question.
pub const ASK: f32 = 54.0;
const W: f32 = 640.0;
const PAD: f32 = 18.0;
const HEAD: f32 = 36.0;
const LIST: f32 = 200.0;

fn tabs(st: &State) -> Vec<(Tab, char, &'static str)> {
    let h = &st.cfg.home;
    let all = [
        (st.call.is_some(), (Tab::Call, g::PHONE, "Discord call")),
        (h.media, (Tab::Media, g::MUSIC, "Music")),
        (true, (Tab::Sound, g::VOLUME[3], "Sound")),
        (h.timer, (Tab::Timer, g::TIMER, "Timer")),
        (h.todo, (Tab::Todo, g::TODO, "To do")),
        (h.stash, (Tab::Stash, g::PASTE, "Stash")),
        (h.notifications, (Tab::Notes, g::BELL, "Notifications")),
        (h.calendar, (Tab::Day, g::CALENDAR, "Calendar")),
        (st.cfg.bar.folder, (Tab::Folder, g::FOLDER, "Folder")),
        (true, (Tab::Apps, g::GRID, "Apps")),
        (st.loads().next().is_some(), (Tab::Loads, g::DOWNLOAD, "Downloads")),
    ];
    all.into_iter().filter(|t| t.0).map(|t| t.1).collect()
}
/// The tab on show; the chosen one may have been switched off.
fn tab(st: &State) -> Tab {
    let t = tabs(st);
    t.iter().find(|x| x.0 == st.tab).unwrap_or(&t[0]).0
}

/// Another tab or another song is another page: its colour fades into the new one.
pub fn key(st: &State) -> String {
    let t = tab(st);
    format!("notch{t:?}{}", st.track.as_ref().filter(|_| t == Tab::Media).map_or("", |t| t.title.as_str()))
}

/// How many rows of tiles show at once; the rest scrolls.
fn tiles(n: usize) -> f32 {
    n.div_ceil(start::COLS).clamp(1, 3) as f32 * start::TILE
}

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let h = match tab(st) {
        Tab::Media => 104.0,
        Tab::Sound => 38.0 + 10.0 + quick::session_height(st).min(3.0 * 56.0),
        Tab::Timer => 52.0,
        Tab::Call => match st.voice {
            Voice::In { .. } => 96.0 + 18.0 + 48.0,
            // With a way to the names.
            _ => 52.0 + 12.0 + 36.0,
        },
        Tab::Todo | Tab::Stash | Tab::Notes | Tab::Loads => LIST,
        Tab::Day => home::calendar_height(st),
        Tab::Folder => tiles(st.cfg.bar.folder_items.len()),
        Tab::Apps => tiles(start::pinned(st).len()),
    };
    (W.min(ctx.w - 24.0), (10.0 + HEAD + 12.0 + h + PAD).min(ctx.h - 24.0))
}

/// The colour of what is shown rises from below into the black.
pub fn wash(ui: &Ui, w: &What) {
    let (st, a) = (ui.st, ui.p.area());
    if st.cfg.bar.notch_glass {
        return;
    }
    // Its own upper corners lie above the screen.
    let whole = rect(a.x, a.y - 40.0, a.w, a.h + 40.0);
    let q = super::radius(w, a.h);
    let up = |col: Color, dark: f32| ui.p.wash(whole, q, &[(0.0, col.mix(Color::BLACK, dark)), (1.0, Color::BLACK)], (0.0, a.h), (a.w * 0.04, 0.0));
    match w {
        What::Island(Island::Pill) if st.pill() == Pill::Toast => {
            let col = toast_color(ui).mix(Color::BLACK, 0.45);
            ui.p.wash(whole, q, &[(0.0, col), (1.0, Color::BLACK)], (0.0, a.h), (a.w * 0.8, 0.0));
            // Black where it meets the corners at the edge of the screen.
            ui.p.wash(whole, q, &[(0.0, Color::BLACK), (1.0, Color::BLACK.alpha(0.0))], (0.0, 0.0), (0.0, a.h * 0.7));
        }
        What::Home if tab(st) == Tab::Media && st.track.is_some() => up(music_color(st), 0.4),
        // Discord's blue into the green of a call, out of the black above.
        What::Home if tab(st) == Tab::Call => {
            let side = [(0.0, BLURPLE), (1.0, GREEN)].map(|(x, c)| (x, c.mix(Color::BLACK, 0.3)));
            ui.p.wash(whole, q, &side, (a.w * 0.15, a.h), (a.w * 0.85, a.h * 0.8));
            ui.p.wash(whole, q, &[(0.0, Color::BLACK), (0.25, Color::BLACK.alpha(0.85)), (1.0, Color::BLACK.alpha(0.0))], (0.0, 0.0), (0.0, a.h));
        }
        w if grows_from(st, w).is_some() => up(st.pal.accent, 0.8),
        _ => {}
    }
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let on = tab(st);
    let mut a = ui.p.area().inset(PAD, 0.0);
    a.cut_top(10.0);
    let mut head = a.cut_top(HEAD);
    a.cut_top(12.0);
    a.cut_bottom(PAD);
    home::corner(ui, &mut head);
    let time = st.clock(minutes(st.now));
    ui.right(&time, head.cut_right(ui.p.measure(&time, 14.0, 600) + 8.0), 14.0, 600, c.text);
    if st.in_use.talk.is_some() {
        ui.microphone(head.cut_right(40.0).center(30.0, 30.0));
    }
    for (t, glyph, name) in tabs(st) {
        let r = head.cut_left(42.0).center(34.0, 34.0);
        if t == on {
            ui.p.fill(r, 17.0, c.track);
        }
        ui.p.icon(glyph, r, 15.0, if t == on { c.text } else { c.dim });
        if t == Tab::Notes && st.unread() > 0 {
            ui.p.circle(r.right() - 8.0, r.y + 8.0, 3.0, c.accent);
        }
        let s = ui.spot(r, tr(name), 17.0, Act::Tab(t));
        s.role = Role::Radio(t == on);
        s.tip = Some(tr(name).into());
    }
    match on {
        Tab::Media => media(ui, a),
        Tab::Sound => {
            let v = if st.sound.muted { 0.0 } else { st.sound.volume };
            ui.slider(a.cut_top(38.0), v, Some(volume_glyph(st)), tr("Volume"), Slide::Volume);
            a.cut_top(10.0);
            ui.out.body = Some((a, quick::session_height(st)));
        }
        Tab::Timer => home::timer(ui, a.cut_top(52.0)),
        Tab::Todo | Tab::Stash | Tab::Notes | Tab::Loads => home::list(ui, on, a),
        Tab::Day => home::calendar(ui, a),
        Tab::Call => match st.voice.room() {
            Some(r) => room(ui, a, r),
            None => call(ui, a),
        },
        Tab::Folder if st.cfg.bar.folder_items.is_empty() => ui.empty(a, g::FOLDER, tr("Drag files here"), tr("Or right-click an app to put it here")),
        Tab::Folder => ui.out.body = Some((a, st.cfg.bar.folder_items.len().div_ceil(start::COLS) as f32 * start::TILE)),
        Tab::Apps => ui.out.body = Some((a, start::pinned(st).len().div_ceil(start::COLS).max(1) as f32 * start::TILE)),
    }
}

pub fn body(ui: &mut Ui) {
    match tab(ui.st) {
        Tab::Sound => quick::sessions(ui, ui.p.area()),
        Tab::Folder => folder::body(ui),
        Tab::Apps => {
            let mut a = ui.p.area();
            for row in start::pinned(ui.st).chunks(start::COLS) {
                for (id, r) in row.iter().zip(a.cut_top(start::TILE).columns(start::COLS, 0.0)) {
                    start::tile(ui, r, id);
                }
            }
        }
        t => home::list_body(ui, t),
    }
}

const BLURPLE: Color = rgb(0x5865f2);
const GREEN: Color = rgb(0x2fb374);
const SPEAKS: Color = rgb(0x3bd68c);

/// Who is in the call, how long it goes, and the three buttons.
fn room(ui: &mut Ui, mut a: Rect, room: &Room) {
    let (st, c) = (ui.st, ui.c);
    let (Some((_, since)), Voice::In { muted, deaf, me, .. }) = (&st.call, &st.voice) else { return };
    let mut top = a.cut_top(96.0);
    let side = top.cut_right(150.0);
    clock(ui, rect(side.x, side.y + 18.0, side.w, 30.0), &countdown(since.elapsed().as_secs() as i64));
    ui.right(&room.name, rect(side.x, side.y + 62.0, side.w, 20.0), 13.0, 400, c.dim);
    const EACH: f32 = 86.0;
    let fit = (top.w / EACH) as usize;
    // The last place leads to the others.
    let all = room.people.len();
    let first = if st.faces < all { st.faces } else { 0 };
    let shown = if all > fit { (fit - 1).min(all - first) } else { all };
    for p in &room.people[first..first + shown] {
        let r = top.cut_left(EACH);
        let face = rect(r.cx() - 28.0, r.y + 6.0, 56.0, 56.0);
        if p.talking {
            ui.p.circle(face.cx(), face.cy(), 36.0, SPEAKS.alpha(0.35));
            ui.p.circle(face.cx(), face.cy(), 32.0, SPEAKS);
            ui.p.circle(face.cx(), face.cy(), 29.5, Color::BLACK);
        }
        let chosen = st.person.as_ref() == Some(&p.id);
        if chosen && !p.talking {
            ui.p.circle(face.cx(), face.cy(), 32.0, c.text.alpha(0.8));
            ui.p.circle(face.cx(), face.cy(), 30.0, Color::BLACK);
        }
        let dim = if p.muted || p.hushed { 0.45 } else { 1.0 };
        match st.icon(&format!("{}{}", crate::icons::WHO, p.picture())) {
            Some(b) => ui.p.image(&b, face, 28.0, dim),
            None => {
                ui.p.circle(face.cx(), face.cy(), 28.0, BLURPLE.alpha(dim));
                let first = p.name.chars().next().unwrap_or('?').to_uppercase().to_string();
                ui.center(&first, face, 22.0, 600, Color::WHITE.alpha(dim));
            }
        }
        if p.muted {
            let (x, y) = (face.right() - 7.0, face.bottom() - 7.0);
            ui.p.circle(x, y, 11.0, Color::BLACK);
            ui.p.icon(if p.deaf { g::MUTE } else { g::MIC_OFF }, rect(x - 11.0, y - 11.0, 22.0, 22.0), 11.0, c.bad);
        }
        let loud = if p.hushed { tr("Muted").to_string() } else { smooth_core::i18n::percent(p.volume) };
        if p.hushed || p.volume != 100 {
            let w = ui.p.measure(&loud, 10.5, 600) + 12.0;
            let tag = rect(face.right() + 6.0 - w, face.y - 4.0, w, 18.0);
            ui.p.fill(tag, 9.0, if p.hushed { c.bad } else { c.text });
            ui.center(&loud, tag, 10.5, 600, Color::BLACK);
        }
        if p.id != *me {
            let s = ui.spot(rect(r.x + 3.0, r.y, r.w - 6.0, 96.0), &format!("{} {}", tr("Volume"), p.name), 16.0, Act::Person((!chosen).then(|| p.id.clone())));
            // The wheel looks here for who it is.
            (s.alt, s.detail, s.role) = (Act::Person(Some(p.id.clone())), loud, Role::Toggle(chosen));
        }
        ui.center(&p.name, rect(r.x + 3.0, r.y + 72.0, r.w - 6.0, 20.0), 14.0, if p.talking { 600 } else { 400 }, if p.talking { c.text } else { c.dim });
    }
    if shown < all {
        let r = top.cut_left(EACH);
        let face = rect(r.cx() - 28.0, r.y + 6.0, 56.0, 56.0);
        let (next, more) = (first + shown, all - first - shown);
        ui.p.fill(face, 28.0, c.track);
        if more > 0 {
            ui.center(&format!("+{more}"), face, 16.0, 600, c.text);
            ui.spot(face, tr("More"), 28.0, Act::Faces(next));
        } else {
            ui.icon_button(face, g::BACK, tr("Back"), Act::Faces(0));
        }
    }
    a.cut_top(18.0);
    if let Some(p) = room.people.iter().find(|p| st.person.as_ref() == Some(&p.id) && p.id != *me) {
        let mut a = a.cut_top(48.0);
        ui.icon_button(a.cut_right(48.0), g::CLOSE, tr("Back"), Act::Person(None));
        ui.right(&if p.hushed { tr("Muted").to_string() } else { smooth_core::i18n::percent(p.volume) }, a.cut_right(64.0), 15.0, 600, c.text);
        let r = a.cut_left(48.0);
        let label = if p.hushed { tr("Unmute") } else { tr("Mute") };
        ui.p.fill(r, 24.0, if p.hushed { c.bad } else { c.text.alpha(0.13) });
        ui.p.icon(if p.hushed { g::MUTE } else { g::VOLUME[3] }, r, 17.0, Color::WHITE);
        ui.spot(r, &format!("{label} {}", p.name), 24.0, Act::Call(Cmd::Person(p.id.clone(), p.volume, !p.hushed))).role = Role::Toggle(p.hushed);
        a.cut_left(12.0);
        let r = a.center(a.w, 38.0);
        let v = if p.hushed { 0.0 } else { p.volume as f32 / Person::LOUDEST as f32 };
        ui.slider(r, v, None, &format!("{} {}", tr("Volume"), p.name), Slide::Person(p.id.clone()));
        // Where everybody is as loud as they are.
        ui.p.fill(rect(r.cx() - 1.0, r.bottom() + 1.0, 2.0, 4.0), 1.0, c.dim);
        return;
    }
    let mute = if *muted { (g::MIC_OFF, tr("Unmute")) } else { (g::MIC, tr("Mute")) };
    let hear = if *deaf { (g::MUTE, tr("Undeafen")) } else { (g::HEADPHONES, tr("Deafen")) };
    let all = [(mute, *muted, Cmd::Mute(!*muted)), (hear, *deaf, Cmd::Deafen(!*deaf)), ((g::HANG_UP, tr("Leave")), true, Cmd::Leave)];
    for (((glyph, label), strong, cmd), r) in all.into_iter().zip(a.cut_top(48.0).columns(3, 12.0)) {
        ui.p.fill(
            r,
            24.0,
            if cmd == Cmd::Leave {
                c.bad.mix(Color::BLACK, 0.12)
            } else if strong {
                c.text.alpha(0.3)
            } else {
                c.text.alpha(0.13)
            },
        );
        let w = ui.p.measure(label, 15.0, 600).min(r.w - 48.0) + 28.0;
        let mut q = r.center(w, r.h);
        ui.p.icon(glyph, q.cut_left(18.0), 16.0, Color::WHITE);
        q.cut_left(10.0);
        ui.text(label, q, 15.0, 600, Color::WHITE);
        ui.spot(r, label, 24.0, Act::Call(cmd));
    }
}

/// The time in small dots.
fn clock(ui: &Ui, r: Rect, time: &str) {
    // Seven rows each, the leftmost dot is the highest bit of five.
    const DIGITS: [[u8; 7]; 10] = [
        [14, 17, 17, 17, 17, 17, 14],
        [4, 12, 4, 4, 4, 4, 14],
        [14, 17, 1, 6, 8, 16, 31],
        [30, 1, 1, 14, 1, 1, 30],
        [17, 17, 17, 31, 1, 1, 1],
        [31, 16, 16, 30, 1, 1, 30],
        [14, 16, 16, 30, 17, 17, 14],
        [31, 1, 2, 4, 4, 4, 4],
        [14, 17, 17, 14, 17, 17, 14],
        [14, 17, 17, 15, 1, 1, 14],
    ];
    let time = if time.len() == 4 { format!("0{time}") } else { time.to_string() };
    let wide = |ch: char| if ch == ':' { 1 } else { 5 };
    let dots: usize = time.chars().map(|ch| wide(ch) + 1).sum::<usize>() - 1;
    let step = (r.h / 7.0).min(r.w / dots as f32);
    let mut x = r.right() - dots as f32 * step;
    for ch in time.chars() {
        for (row, col) in (0..7).flat_map(|row| (0..wide(ch)).map(move |col| (row, col))) {
            let on = match ch.to_digit(10) {
                Some(d) => DIGITS[d as usize][row] >> (4 - col) & 1 == 1,
                None => row == 2 || row == 4,
            };
            if on || ch != ':' {
                ui.p.circle(x + (col as f32 + 0.5) * step, r.y + (row as f32 + 0.5) * step, step * 0.38, Color::WHITE.alpha(if on { 1.0 } else { 0.12 }));
            }
        }
        x += (wide(ch) + 1) as f32 * step;
    }
}

/// What is known without asking Discord.
fn call(ui: &mut Ui, mut all: Rect) {
    let (st, c) = (ui.st, ui.c);
    let mut a = all.cut_top(52.0);
    all.cut_top(12.0);
    let label = tr("Show who is in the call");
    let w = ui.p.measure(label, 13.0, 600) + 32.0;
    ui.button(rect(all.x, all.y, w, 36.0), None, label, Kind::Normal, Act::Open(What::Settings(Page::Discord)));
    let Some((exe, since)) = &st.call else { return };
    ui.picture(&IconRef::App(exe.clone()), a.cut_left(44.0).center(44.0, 44.0));
    a.cut_left(14.0);
    let mut button = |ui: &mut Ui, glyph, label: &str, act| {
        let w = ui.p.measure(label, 13.0, 600) + 46.0;
        ui.button(a.cut_right(w).center_y(36.0), Some(glyph), label, Kind::Normal, act);
        a.cut_right(8.0);
    };
    if let Some(open) = home::player_target(st, exe) {
        button(ui, g::WINDOW, tr("Open"), open);
    }
    if let Some((_, muted)) = &st.in_use.talk {
        let (glyph, label) = if *muted { (g::MIC_OFF, tr("Unmute microphone")) } else { (g::MIC, tr("Mute microphone")) };
        button(ui, glyph, label, Act::Microphone);
    }
    ui.text(tr("Discord call"), rect(a.x, a.cy() - 22.0, a.w, 24.0), 17.0, 600, c.text);
    ui.text(&countdown(since.elapsed().as_secs() as i64), rect(a.x, a.cy() + 3.0, a.w, 20.0), 13.5, 400, c.dim);
}

fn media(ui: &mut Ui, mut a: Rect) {
    use smooth_platform::media::Cmd;
    let (st, c) = (ui.st, ui.c);
    let Some(t) = &st.track else { return ui.empty(a, g::MUSIC, tr("Nothing is playing"), "") };
    let mut line = a.cut_bottom(18.0);
    a.cut_bottom(14.0);
    let cover = a.cut_left(72.0);
    match &st.cover {
        Some(k) => ui.p.image(&k.1, cover, 13.0, 1.0),
        None => {
            ui.p.fill(cover, 13.0, c.track);
            ui.picture(&IconRef::App(t.app.clone()), cover.center(38.0, 38.0));
        }
    }
    if let Some(act) = home::player_target(st, &t.app) {
        ui.spot(cover, tr("Open"), 13.0, act).detail = t.title.clone();
    }
    a.cut_left(16.0);
    home::transport_keys(ui, a.cut_right(136.0), t.playing, t.can_prev.then_some(Cmd::Prev), Some(Cmd::Toggle), t.can_next.then_some(Cmd::Next));
    if t.sources > 1 {
        ui.icon_button(a.cut_right(36.0).center(28.0, 28.0), g::CAST, tr("Another player"), Act::Media(Cmd::Other));
    }
    a.cut_right(8.0);
    let artist = if t.artist.is_empty() { tr("Unknown artist") } else { &t.artist };
    ui.text(&t.title, rect(a.x, a.cy() - 22.0, a.w, 24.0), 17.0, 600, c.text);
    ui.text(artist, rect(a.x, a.cy() + 3.0, a.w, 20.0), 13.5, 400, c.dim);
    if t.duration > 0.0 {
        ui.text(&countdown(t.now() as i64), line.cut_left(48.0), 12.0, 400, c.dim);
        ui.right(&countdown(t.duration as i64), line.cut_right(48.0), 12.0, 400, c.dim);
        home::position(ui, line, t, c.text);
    }
}

/// The colour of a picture; it is small, and painted once for each notification.
fn color_of(b: &Bitmap) -> Option<Color> {
    let rgba: Vec<u8> = b.bgra.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    smooth_core::color::accent(&rgba)
}
/// Whoever wrote gives the colour, or else the app.
fn toast_color(ui: &Ui) -> Color {
    let st = ui.st;
    let Some(Toast { note: n, .. }) = &st.toast else { return st.pal.accent };
    let face = n.face.as_ref().and_then(|f| st.icon(&format!("{}{}", crate::icons::FACE, f.path)));
    let app = || (!n.aumid.is_empty()).then(|| st.sender(n)).and_then(|k| st.icon(&k));
    face.and_then(|b| color_of(&b)).or_else(|| color_of(&*app()?)).unwrap_or(st.pal.accent)
}

pub fn toast(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let Some(Toast { note: n, .. }) = &st.toast else { return };
    let mut a = ui.p.area().inset(20.0, 0.0);
    let pic = a.cut_left(44.0).center(44.0, 44.0);
    match Color::parse(&n.body) {
        _ if !n.aumid.is_empty() || n.face.is_some() => {
            let round = n.face.as_ref().is_some_and(|f| f.round);
            let r = if round { pic } else { pic.center(38.0, 38.0) };
            if round {
                let (ring, col) = (pic.center(50.0, 50.0), toast_color(ui));
                ui.p.stroke(ring, 25.0, 2.0, col);
                ui.out.pulse = Some((ring, col));
            }
            ui.sender(n, r);
        }
        Some(picked) => ui.p.fill(pic.center(34.0, 34.0), 10.0, picked),
        None if n.app == smooth_core::APP => super::welcome::mark(ui, pic.center(32.0, 32.0)),
        None => ui.p.icon(g::BELL, pic, 24.0, c.dim),
    }
    a.cut_left(18.0);
    ui.icon_button(a.cut_right(28.0).center(28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(n.id));
    a.cut_right(8.0);
    let (title, body) = (if n.title.is_empty() { &n.app } else { &n.title }, n.body.replace('\n', " · "));
    let mut top = rect(a.x, a.cy() - 22.0, a.w, 22.0);
    if !n.title.is_empty() && !body.is_empty() {
        let w = ui.p.measure(&n.app, 12.0, 400).min(110.0) + 2.0;
        ui.right(&n.app, top.cut_right(w), 12.0, 400, c.dim);
        top.cut_right(10.0);
    }
    ui.text(title, top, 15.0, 600, c.text);
    ui.text(if body.is_empty() { &n.app } else { &body }, rect(a.x, a.cy() + 1.0, a.w, 20.0), 13.5, 400, c.text);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_opens_with_what_it_shows() {
        let look = smooth_platform::util::SystemLook { dark: false, transparency: true, animations: true, h24: true, language: "en", accent: None };
        let mut st = State::new(Default::default(), look);
        st.tab = Tab::Apps;
        assert_eq!(st.notch_tab(), Tab::Apps);
        let now = std::time::Instant::now();
        st.timer = Some(Timer { total: 60, ends: now + std::time::Duration::from_secs(60), paused: None, focus: false });
        assert_eq!(st.notch_tab(), Tab::Timer);
        // A tab that is switched off gives way to one that is there.
        st.tab = Tab::Folder;
        assert!(!st.cfg.bar.folder);
        assert_eq!(tab(&st), Tab::Media);
        // Black under the light theme too.
        assert_eq!(st.notch_pal().solid, Color::BLACK);
        assert!(st.notch_pal().dark);
        // Each can be what the other is.
        (st.cfg.bar.black, st.cfg.bar.notch_glass) = (true, true);
        st.recolour(false, st.accent);
        assert_eq!((st.pal.solid, st.pal.dark), (Color::BLACK, true));
        assert!(st.notch_pal().tint.0.a < 1.0 && !st.notch_pal().dark);
    }
}
