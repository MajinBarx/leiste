//! How the files of a folder are arranged. Knows nothing of files themselves, only of their number and their groups.
use serde::{Deserialize, Serialize};
use smooth_shapes::{rect, Rect};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Huge,
    Large,
    Medium,
    Small,
    #[default]
    Details,
    Tiles,
}
impl Mode {
    /// From large to small, as the wheel goes through them.
    pub const ALL: [Mode; 6] = [Mode::Huge, Mode::Large, Mode::Medium, Mode::Small, Mode::Details, Mode::Tiles];
    pub fn next(self, by: isize) -> Mode {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0) as isize;
        Self::ALL[(i + by).clamp(0, Self::ALL.len() as isize - 1) as usize]
    }
    /// The picture of a file.
    pub fn icon(self) -> f32 {
        match self {
            Mode::Huge => 220.0,
            Mode::Large => 96.0,
            Mode::Medium => 52.0,
            Mode::Small | Mode::Details => 20.0,
            Mode::Tiles => 44.0,
        }
    }
    /// Pictures with the name below them.
    pub fn is_grid(self) -> bool {
        matches!(self, Mode::Huge | Mode::Large | Mode::Medium)
    }
    fn cell(self) -> (f32, f32) {
        match self {
            Mode::Huge => (244.0, 276.0),
            Mode::Large => (124.0, 148.0),
            Mode::Medium => (100.0, 104.0),
            Mode::Small => (240.0, 30.0),
            Mode::Details => (f32::MAX, 32.0),
            Mode::Tiles => (270.0, 64.0),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sort {
    #[default]
    Name,
    Date,
    Kind,
    Size,
    /// Where it was, or where it was found.
    From,
    Created,
    Ending,
    Dimensions,
    Length,
    Title,
    Artists,
}
impl Sort {
    pub const ALL: [Sort; 11] = [Sort::Name, Sort::From, Sort::Date, Sort::Created, Sort::Kind, Sort::Ending, Sort::Size, Sort::Dimensions, Sort::Length, Sort::Title, Sort::Artists];
    /// Which of the things that are only found inside a file.
    pub fn inside(self) -> Option<usize> {
        [Sort::Dimensions, Sort::Length, Sort::Title, Sort::Artists].iter().position(|s| *s == self)
    }
}
/// A column of the details.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub what: Sort,
    pub w: f32,
}
impl Column {
    pub const WIDTHS: (f32, f32) = (40.0, 1200.0);
    pub fn new(what: Sort) -> Column {
        let w = match what {
            Sort::Name => 320.0,
            Sort::From | Sort::Title => 220.0,
            Sort::Date | Sort::Created | Sort::Artists => 150.0,
            Sort::Kind => 170.0,
            Sort::Size | Sort::Ending | Sort::Length => 90.0,
            Sort::Dimensions => 120.0,
        };
        Column { what, w }
    }
}
/// The columns of a folder nobody has changed them for: as many as fit.
pub fn standard(width: f32, from: bool) -> Vec<Column> {
    let mut v: Vec<Column> = [Sort::From, Sort::Date, Sort::Kind, Sort::Size].into_iter().filter(|s| from || *s != Sort::From).map(Column::new).collect();
    // The name needs room before anything else does.
    while v.iter().map(|c| c.w).sum::<f32>() > (width - 200.0).max(0.0) {
        v.pop();
    }
    let w = width - v.iter().map(|c| c.w).sum::<f32>();
    v.insert(0, Column { what: Sort::Name, w });
    v
}
/// Between which columns something lies that is let go here.
pub fn slot(columns: &[Column], x: f32) -> usize {
    let mut from = 0.0;
    columns.iter().take_while(|c| (x > from + c.w / 2.0, from += c.w).0).count()
}
pub fn put(columns: &mut Vec<Column>, from: usize, slot: usize) {
    if from < columns.len() {
        let c = columns.remove(from);
        columns.insert(slot - (slot > from) as usize, c);
    }
}

/// Names for several files, numbered as Explorer does. The first one was typed in whole, the others keep their endings.
/// `files` are their names now, and whether they are folders; `taken` is everything beside them, in small letters.
// shortcut: a number that one of them has already is not given to another, go by way of other names if somebody wants to renumber.
pub fn numbered(typed: &str, files: &[(String, bool)], taken: &HashSet<String>) -> Vec<String> {
    let split = |name: &str, folder: bool| {
        let p = Path::new(name);
        match (p.file_stem(), p.extension()) {
            (Some(s), Some(e)) if !folder => (s.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
            _ => (name.to_string(), String::new()),
        }
    };
    let (stem, first) = split(typed, files.first().is_some_and(|f| f.1));
    let mut used = HashSet::new();
    let mut name = |(i, (now, folder)): (usize, &(String, bool))| {
        let ending = if i == 0 { first.clone() } else { split(now, *folder).1 };
        let (now, mut n) = (now.to_lowercase(), 1);
        loop {
            let name = format!("{stem} ({n}){ending}");
            let low = name.to_lowercase();
            if !used.contains(&n) && (low == now || !taken.contains(&low)) {
                used.insert(n);
                return name;
            }
            n += 1;
        }
    };
    files.iter().enumerate().map(&mut name).collect()
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub mode: Mode,
    pub sort: Sort,
    /// The other way round.
    pub down: bool,
    pub group: bool,
    /// None: the standard ones.
    pub columns: Vec<Column>,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// For folders without one of their own.
    pub view: View,
    pub views: BTreeMap<String, View>,
    /// The details beside the files.
    pub info: bool,
    /// Left, top, width and height, and whether it filled the screen.
    pub window: Option<(i32, i32, i32, i32, bool)>,
}

pub const HEAD: f32 = 34.0;
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub files: Vec<Rect>,
    /// The line above each group.
    pub heads: Vec<Rect>,
    pub height: f32,
}
/// Files in groups of these sizes, on an area this wide. With a single group there is no line above it.
pub fn places(mode: Mode, groups: &[usize], width: f32) -> Places {
    let (w, h) = mode.cell();
    let cols = ((width / w).floor() as usize).max(1);
    let w = width / cols as f32;
    let mut out = Places::default();
    for n in groups {
        if groups.len() > 1 {
            out.heads.push(rect(0.0, out.height, width, HEAD));
            out.height += HEAD;
        }
        out.files.extend((0..*n).map(|i| rect((i % cols) as f32 * w, out.height + (i / cols) as f32 * h, w, h)));
        out.height += n.div_ceil(cols) as f32 * h;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
    PageUp,
    PageDown,
    Home,
    End,
}
/// Where a key leads. `page` is how much of the list can be seen.
pub fn step(files: &[Rect], from: Option<usize>, way: Way, page: f32) -> Option<usize> {
    let last = files.len().checked_sub(1)?;
    let Some(i) = from.filter(|i| *i <= last) else { return Some(if way == Way::End { last } else { 0 }) };
    let me = files[i];
    // The closest one in the row that is this far away, or in the last row before the end.
    let row = |dy: f32| {
        let want = me.y + dy;
        let y = files.iter().map(|f| f.y).filter(|y| if dy > 0.0 { *y > me.y } else { *y < me.y }).min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs()));
        let Some(y) = y else { return i };
        (0..=last).filter(|n| files[*n].y == y).min_by(|a, b| (files[*a].x - me.x).abs().total_cmp(&(files[*b].x - me.x).abs())).unwrap_or(i)
    };
    Some(match way {
        Way::Left => i.saturating_sub(1),
        Way::Right => (i + 1).min(last),
        Way::Up => row(-me.h),
        Way::Down => row(me.h),
        Way::PageUp => row(-page),
        Way::PageDown => row(page),
        Way::Home => 0,
        Way::End => last,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_fill_the_width() {
        let p = places(Mode::Large, &[5], 400.0);
        assert_eq!((p.files.len(), p.heads.len(), p.height), (5, 0, 296.0));
        assert_eq!((p.files[2].right().round(), p.files[3].x, p.files[3].y), (400.0, 0.0, 148.0));
        // Too narrow for even one.
        assert_eq!(places(Mode::Huge, &[2], 90.0).files[1], rect(0.0, 276.0, 90.0, 276.0));
        let p = places(Mode::Details, &[2, 1], 500.0);
        assert_eq!((p.heads[1].y, p.files[2].y, p.height), (HEAD + 64.0, 2.0 * HEAD + 64.0, 2.0 * HEAD + 96.0));
        assert_eq!(places(Mode::Tiles, &[], 500.0), Places::default());
    }
    #[test]
    fn columns_fit_and_move() {
        let what = |v: &[Column]| v.iter().map(|c| c.what).collect::<Vec<_>>();
        let mut v = standard(900.0, false);
        assert_eq!((what(&v), v[0].w), (vec![Sort::Name, Sort::Date, Sort::Kind, Sort::Size], 490.0));
        assert_eq!(what(&standard(300.0, true)), [Sort::Name]);
        assert_eq!([slot(&v, -5.0), slot(&v, 244.0), slot(&v, 246.0), slot(&v, 9999.0)], [0, 0, 1, 4]);
        put(&mut v, 0, 2);
        assert_eq!(what(&v), [Sort::Date, Sort::Name, Sort::Kind, Sort::Size]);
        put(&mut v, 3, 0);
        put(&mut v, 1, 1);
        put(&mut v, 1, 2);
        assert_eq!(what(&v), [Sort::Size, Sort::Date, Sort::Name, Sort::Kind]);
        assert!(Sort::ALL.iter().all(|s| (Column::WIDTHS.0..Column::WIDTHS.1).contains(&Column::new(*s).w)));
    }
    #[test]
    fn several_files_get_one_name() {
        let go = |typed: &str, files: &[&str], taken: &[&str]| {
            let files: Vec<_> = files.iter().map(|f| (f.trim_end_matches('/').to_string(), f.ends_with('/'))).collect();
            numbered(typed, &files, &files.iter().map(|f| f.0.to_lowercase()).chain(taken.iter().map(|t| t.to_string())).collect())
        };
        assert_eq!(go("Trip.jpg", &["a.jpg", "b.PNG", "v1.2/", "none", ".git"], &[]), ["Trip (1).jpg", "Trip (2).PNG", "Trip (3)", "Trip (4)", "Trip (5)"]);
        // Somebody else has that name already, in other letters too.
        assert_eq!(go("Trip.jpg", &["a.jpg", "b.jpg"], &["trip (1).jpg", "trip (3).jpg"]), ["Trip (2).jpg", "Trip (4).jpg"]);
        // Once more: everybody keeps theirs, and none is overwritten on the way.
        assert_eq!(go("Trip.jpg", &["Trip (2).jpg", "Trip (1).jpg", "c.jpg"], &[]), ["Trip (2).jpg", "Trip (1).jpg", "Trip (3).jpg"]);
        assert_eq!(go("v2.0", &["v1.0/", "x/"], &[]), ["v2.0 (1)", "v2.0 (2)"]);
    }
    #[test]
    fn keys_lead_to_the_closest() {
        // Two groups: three and one, and two; three in a row.
        let p = places(Mode::Large, &[4, 2], 400.0).files;
        let go = |i, w| step(&p, Some(i), w, 200.0).unwrap();
        assert_eq!([go(1, Way::Down), go(3, Way::Down), go(4, Way::Up), go(5, Way::Up)], [3, 4, 3, 3]);
        assert_eq!([go(0, Way::Up), go(0, Way::Left), go(5, Way::Right), go(5, Way::Down)], [0, 0, 5, 5]);
        assert_eq!([go(0, Way::End), go(5, Way::Home), step(&p, None, Way::Down, 9.0).unwrap()], [5, 0, 0]);
        assert_eq!(step(&[], None, Way::Down, 9.0), None);
        let p = places(Mode::Details, &[100], 400.0).files;
        assert_eq!((step(&p, Some(0), Way::PageDown, 320.0), step(&p, Some(98), Way::PageDown, 320.0)), (Some(10), Some(99)));
    }
}
