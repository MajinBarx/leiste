//! The folder on the bar: apps and files the user keeps at hand. It only remembers where they are.
use super::start::{named, COLS, PAD, TILE};
use crate::state::*;
use crate::ui::*;
use smooth_core::i18n::tr;
use smooth_core::rect;

const HEAD: f32 = 36.0;

pub fn size(st: &State, ctx: Ctx) -> (f32, f32) {
    let rows = st.cfg.bar.folder_items.len().div_ceil(COLS).clamp(1, 4) as f32;
    (640.0, (PAD + HEAD + 8.0 + rows * TILE + PAD).min(ctx.h - 24.0))
}

pub fn draw(ui: &mut Ui) {
    let c = ui.c;
    let mut a = ui.p.area().inset(PAD, PAD);
    let mut top = a.cut_top(HEAD);
    ui.icon_button(top.cut_right(36.0), g::ADD, tr("Add a file"), Act::ChooseForFolder).tip = Some(tr("Add a file").into());
    ui.text(tr("Folder"), rect(top.x + 6.0, top.y, top.w - 6.0, top.h), 16.0, 600, c.text);
    a.cut_top(8.0);
    let n = ui.st.cfg.bar.folder_items.len();
    if n == 0 {
        return ui.empty(a, g::FOLDER, tr("Drag files here"), tr("Or right-click an app to put it here"));
    }
    ui.out.body = Some((a, n.div_ceil(COLS) as f32 * TILE));
}

pub fn body(ui: &mut Ui) {
    let st = ui.st;
    let mut a = ui.p.area();
    for row in st.cfg.bar.folder_items.chunks(COLS) {
        for (id, r) in row.iter().zip(a.cut_top(TILE).columns(COLS, 0.0)) {
            if st.app(id).is_none() && is_path(id) {
                named(ui, r, id, &file_name(id), Act::Url(id.clone()), Menu::File(id.clone()));
            } else {
                named(ui, r, id, &st.app_name(id), Act::Launch(id.clone()), Menu::StartApp(id.clone()));
            }
        }
    }
}

fn is_path(id: &str) -> bool {
    id.contains(":\\") || id.starts_with("\\\\")
}
/// Programs and shortcuts go without their ending, as in Explorer.
fn file_name(path: &str) -> String {
    let p = std::path::Path::new(path);
    let short = p.extension().is_some_and(|e| ["lnk", "url", "exe"].iter().any(|x| e.eq_ignore_ascii_case(x)));
    // A drive has no name.
    let name = if short { p.file_stem() } else { p.file_name() };
    name.map_or(path.to_string(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn files_and_apps_are_told_apart_and_named() {
        assert!(is_path(r"C:\a.txt") && is_path(r"\\nas\film") && !is_path("steam:400") && !is_path(r"{6D809377}\x.exe"));
        let names = [r"C:\Brave.lnk", r"C:\Plan.pdf", r"C:\smooth-1.4.5", r"D:\"].map(file_name);
        assert_eq!(names, ["Brave", "Plan.pdf", "smooth-1.4.5", r"D:\"]);
    }
}
