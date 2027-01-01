//! What is running and what it takes, and a way to end it.
use super::bar::*;
use super::widgets::share;
use crate::search::may_end;
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::{rect, Rect};
use smooth_platform::stats::Process;
use smooth_platform::util::file_stem;

const PAD: f32 = 18.0;
const ROW: f32 = 40.0;
/// How wide a column of numbers is.
const COLUMN: f32 = 96.0;

pub fn size(ctx: Ctx) -> (f32, f32) {
    (640.0f32.min(ctx.w - 24.0), 660.0f32.min(ctx.h - 24.0))
}

/// Those the search leaves over, in the order they were measured in.
fn list(st: &State) -> Vec<&Process> {
    let q = st.draft(Field::Tasks).trim().to_lowercase();
    st.top.iter().filter(|p| q.is_empty() || st.app_name(&p.exe).to_lowercase().contains(&q) || file_stem(&p.exe).to_lowercase().contains(&q)).collect()
}

pub fn draw(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area().inset(PAD, PAD);
    let s = &st.stats;
    let memory = if s.mem_total > 0 { s.mem_used as f32 / s.mem_total as f32 } else { 0.0 };
    let disk = s.disks.iter().map(|d| d.busy).fold(0.0, f32::max);
    let peak = st.traffic.iter().map(|t| t.0 + t.1).fold(64.0 * 1024.0, f32::max);
    let tiles = [
        (tr("Processor"), percent(s.cpu), s.cpu, st.cpu.iter().copied().collect::<Vec<_>>()),
        (tr("Memory"), percent(memory), memory, vec![]),
        (tr("Disk"), percent(disk), disk, vec![]),
        (tr("Network"), speed(s.down + s.up), 0.0, st.traffic.iter().map(|t| (t.0 + t.1) / peak).collect()),
    ];
    for (r, (name, value, load, mut past)) in a.cut_top(84.0).columns(4, 10.0).into_iter().zip(tiles) {
        ui.card(r);
        let q = r.inset(12.0, 9.0);
        ui.text(name, rect(q.x, q.y, q.w, 16.0), 11.5, 400, c.dim);
        ui.text(&value, rect(q.x, q.y + 17.0, q.w, 24.0), 17.0, 600, c.text);
        if let Some(t) = s.heat.filter(|_| name == tr("Processor")) {
            ui.right(&degrees(st, t), rect(q.x, q.y + 17.0, q.w, 24.0), 14.0, 400, c.dim);
        }
        let low = rect(q.x, q.bottom() - 20.0, q.w, 20.0);
        if past.is_empty() {
            let b = rect(low.x, low.bottom() - 7.0, low.w, 6.0);
            ui.p.fill(b, 3.0, c.track);
            ui.p.fill(rect(b.x, b.y, (b.w * load).max(6.0), b.h), 3.0, load_color(&c, load));
        } else {
            while past.len() < 60 {
                past.insert(0, 0.0);
            }
            ui.p.chart(low, &past, 1.5, if load > 0.0 { load_color(&c, load) } else { c.accent }, true);
        }
    }
    a.cut_top(12.0);
    let mut top = a.cut_top(40.0);
    let sorts = [(tr("Processor"), false), (tr("Memory"), true)].map(|(l, m)| (l.to_string(), st.by_memory == m, Act::TaskSort(m)));
    let w = sorts.iter().map(|s| ui.p.measure(&s.0, 12.5, 600) + 26.0).fold(0.0, f32::max) * 2.0;
    ui.segments(top.cut_right(w.min(top.w * 0.55)), &sorts);
    top.cut_right(10.0);
    ui.field(top, Field::Tasks, tr("Search programs"), Some(g::SEARCH), 14.0);
    a.cut_top(10.0);

    let mut foot = a.cut_bottom(36.0);
    a.cut_bottom(10.0);
    let label = tr("Windows Task Manager");
    let w = ui.p.measure(label, 13.0, 600) + 28.0;
    ui.button(foot.cut_left(w.min(foot.w * 0.45)), None, label, Kind::Quiet, Act::Url("taskmgr.exe".into()));
    foot.cut_left(10.0);
    match st.task.as_ref().filter(|exe| st.top.iter().any(|p| p.exe == **exe)) {
        Some(exe) if may_end(st, exe) => {
            let label = tr("End {}").replace("{}", &st.app_name(exe));
            let w = ui.p.measure(&label, 13.0, 600) + 32.0;
            ui.button(foot.cut_right(w.min(foot.w)), None, &label, Kind::Primary, Act::EndProgram(exe.clone())).tip = Some(tr("At once; what is not saved is lost").into());
        }
        Some(_) => ui.right(tr("Belongs to Windows or Lasur"), foot, 12.5, 400, c.dim),
        None => ui.right(tr("Choose a program to end it"), foot, 12.5, 400, c.faint),
    }

    let n = list(st).len();
    if n == 0 && !st.top.is_empty() {
        return ui.empty(a, g::SEARCH, tr("Nothing found"), st.draft(Field::Tasks));
    }
    ui.out.body = Some((a, n as f32 * ROW));
}

pub fn body(ui: &mut Ui) {
    let (st, c) = (ui.st, ui.c);
    let mut a = ui.p.area();
    for p in list(st) {
        let q = a.cut_top(ROW).inset(2.0, 1.0);
        let on = st.task.as_ref() == Some(&p.exe);
        let name = st.app_name(&p.exe);
        if on {
            ui.out.ring = Some((q, 12.0));
        }
        let (cpu, memory) = (share(p.cpu), bytes(p.memory));
        let s = ui.spot(q, &format!("{name}, {cpu}, {memory}"), 12.0, Act::Task(p.exe.clone()));
        s.role = Role::Radio(on);
        s.alt = Act::Reveal(p.exe.clone());
        if !ui.p.sees(q) {
            continue;
        }
        let mut r: Rect = q.inset(8.0, 0.0);
        ui.picture(&IconRef::App(p.exe.clone()), r.cut_left(26.0).center(24.0, 24.0));
        r.cut_left(10.0);
        for (value, sorted) in [(&memory, st.by_memory), (&cpu, !st.by_memory)] {
            ui.right(value, r.cut_right(COLUMN), 12.5, if sorted { 600 } else { 400 }, if sorted { c.text } else { c.dim });
        }
        ui.text(&name, r, 13.0, 400, c.text);
    }
}
