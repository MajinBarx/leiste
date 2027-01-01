//! What the player opens, where it goes on, and where a picture lies in its window.
use crate::{rect, Rect};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Sound,
    Picture,
}
/// Judged by the ending. Left out is what usually is something else (`.ts` is a program in TypeScript), and `.gif`, as it would stand still.
pub fn kind(path: &str) -> Option<Kind> {
    let end = path.rsplit(['\\', '/']).next()?.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match end.as_str() {
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "wmv" | "3gp" | "mpg" | "mpeg" | "m2ts" => Kind::Video,
        "mp3" | "m4a" | "aac" | "flac" | "wav" | "wma" | "ogg" | "oga" | "opus" => Kind::Sound,
        "jpg" | "jpeg" | "jfif" | "png" | "bmp" | "webp" | "tif" | "tiff" | "heic" | "heif" | "avif" | "jxl" => Kind::Picture,
        _ => return None,
    })
}

pub const SPEEDS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
/// The next speed in this direction, and round again.
pub fn speed(now: f32, by: isize) -> f32 {
    let i = SPEEDS.iter().position(|s| *s >= now).unwrap_or(2) as isize;
    SPEEDS[(i + by).rem_euclid(SPEEDS.len() as isize) as usize]
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub volume: f32,
    pub muted: bool,
    /// Where videos were left, in seconds. The last one is the newest.
    pub places: Vec<(String, f64)>,
}
impl Default for Prefs {
    fn default() -> Self {
        Self { volume: 1.0, muted: false, places: vec![] }
    }
}
impl Prefs {
    const MOST: usize = 200;
    /// Somebody stopped watching here. The first and the last moments are not worth coming back to.
    pub fn leave(&mut self, path: &str, at: f64, length: f64) {
        self.places.retain(|p| !p.0.eq_ignore_ascii_case(path));
        if at > 10.0 && at < length * 0.95 {
            self.places.push((path.into(), at));
        }
        self.places.drain(..self.places.len().saturating_sub(Self::MOST));
    }
    pub fn place(&self, path: &str) -> f64 {
        self.places.iter().find(|p| p.0.eq_ignore_ascii_case(path)).map_or(0.0, |p| p.1)
    }
}

/// The largest size with this shape that fits.
pub fn fit(size: (f32, f32), into: (f32, f32)) -> (f32, f32) {
    let k = (into.0 / size.0.max(1.0)).min(into.1 / size.1.max(1.0));
    (size.0 * k, size.1 * k)
}

/// How a picture is looked at: how many pixels of the screen one of its own gets, `None` for as large as fits, and how far its middle
/// is from that of the window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View {
    pub scale: Option<f32>,
    pub off: (f32, f32),
}
impl View {
    const MOST: f32 = 16.0;
    /// A small picture is not blown up by itself.
    fn whole(size: (f32, f32), win: (f32, f32)) -> f32 {
        (fit(size, win).0 / size.0.max(1.0)).min(1.0)
    }
    pub fn scale(&self, size: (f32, f32), win: (f32, f32)) -> f32 {
        self.scale.unwrap_or(Self::whole(size, win))
    }
    pub fn place(&self, size: (f32, f32), win: (f32, f32)) -> Rect {
        let k = self.scale(size, win);
        rect(0.0, 0.0, win.0, win.1).center(size.0 * k, size.1 * k).offset(self.off.0, self.off.1)
    }
    /// The picture stays under the pointer. Smaller than the window it is the whole one again.
    pub fn zoom(&mut self, by: f32, at: (f32, f32), size: (f32, f32), win: (f32, f32)) {
        let (old, whole) = (self.scale(size, win), Self::whole(size, win));
        let new = (old * by).clamp(whole, Self::MOST);
        if new <= whole * 1.001 {
            return *self = View::default();
        }
        let hold = |at: f32, win: f32, off: f32| (at - win / 2.0) - (at - win / 2.0 - off) * new / old;
        self.off = (hold(at.0, win.0, self.off.0), hold(at.1, win.1, self.off.1));
        self.scale = Some(new);
        self.limit(size, win);
    }
    pub fn pan(&mut self, by: (f32, f32), size: (f32, f32), win: (f32, f32)) {
        self.off = (self.off.0 + by.0, self.off.1 + by.1);
        self.limit(size, win);
    }
    /// No gap on one side while something is hidden on the other.
    pub fn limit(&mut self, size: (f32, f32), win: (f32, f32)) {
        let k = self.scale(size, win);
        let far = |size: f32, win: f32| ((size * k - win) / 2.0).max(0.0);
        let (x, y) = (far(size.0, win.0), far(size.1, win.1));
        self.off = (self.off.0.clamp(-x, x), self.off.1.clamp(-y, y));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_what_it_can_show() {
        assert_eq!(kind(r"C:\a.b\Film.MP4"), Some(Kind::Video));
        assert_eq!(kind("x.flac"), Some(Kind::Sound));
        assert_eq!(kind("x.y.JPG"), Some(Kind::Picture));
        assert!([r"C:\mp4", r"C:\a.mp4\b", "main.ts", "a.gif", ""].iter().all(|p| kind(p).is_none()));
    }
    #[test]
    fn goes_on_where_it_was_left() {
        let mut p = Prefs::default();
        p.leave("A.mp4", 300.0, 1000.0);
        assert_eq!((p.place("a.MP4"), p.place("b.mp4")), (300.0, 0.0));
        p.leave("a.mp4", 990.0, 1000.0);
        assert_eq!(p.place("a.mp4"), 0.0);
        (0..300).for_each(|i| p.leave(&format!("{i}"), 50.0, 100.0));
        assert_eq!((p.places.len(), p.place("99"), p.place("100")), (200, 0.0, 50.0));
        assert_eq!((speed(1.0, 1), speed(2.0, 1), speed(0.5, -1)), (1.25, 0.5, 2.0));
    }
    #[test]
    fn pictures_stay_under_the_pointer() {
        let (size, win) = ((4000.0, 2000.0), (1000.0, 800.0));
        let mut v = View::default();
        assert_eq!(v.place(size, win), rect(0.0, 150.0, 1000.0, 500.0));
        // Not larger than it is.
        assert_eq!(v.place((100.0, 50.0), win), rect(450.0, 375.0, 100.0, 50.0));
        let at = (700.0, 420.0);
        let point = |v: &View| (at.0 - v.place(size, win).x) / v.scale(size, win);
        let was = point(&v);
        v.zoom(4.0, at, size, win);
        assert!((point(&v) - was).abs() < 0.5 && v.scale(size, win) == 1.0);
        v.pan((1e6, 1e6), size, win);
        assert_eq!((v.place(size, win).x, v.place(size, win).y), (0.0, 0.0));
        v.zoom(0.01, at, size, win);
        assert_eq!(v, View::default());
    }
}
