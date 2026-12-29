//! Drawing on a screenshot: arrows, text, and making things unreadable. A window of its own on a thread of its own. The
//! picture it was given stays as it is; what comes out is a new one.
use crate::snip::{drawing, Area, Drawing};
use smooth_core::color::Color;
use smooth_core::i18n::tr;
use smooth_platform::image::Pixels;
use smooth_platform::util;
use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

type Point = (f32, f32);

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Arrow,
    Text,
    Blocks,
}
const COLOURS: [u32; 6] = [0xff3b30, 0xffcc00, 0x34c759, 0x0a84ff, 0xffffff, 0x111111];

/// Everything in pixels of the picture.
enum Mark {
    Arrow { from: Point, to: Point, colour: u32, width: f32 },
    Text { at: Point, text: Vec<u16>, colour: u32, size: f32 },
    Blocks(Area),
}
#[derive(Clone, Copy, PartialEq)]
enum Do {
    Tool(Tool),
    Colour(u32),
    Undo,
    Copy,
}

struct Editor {
    original: Pixels,
    /// With what was made unreadable.
    base: Pixels,
    marks: Vec<Mark>,
    /// The last mark is a text that is being written.
    typing: bool,
    tool: Tool,
    colour: u32,
    accent: Color,
    from: Option<Point>,
    /// The pointer, in the window.
    at: Point,
    /// The window and its scaling.
    size: (u32, u32),
    k: f32,
    draw: Option<Drawing>,
    spots: Vec<(D2D_RECT_F, Do)>,
    done: Option<Pixels>,
}

/// Average the colours in large squares. They are large enough that nobody can work out the letters from them.
fn pixelate(p: &mut Pixels, a: Area) {
    let (w, h) = a.size();
    let n = (w.min(h) / 6).clamp(16, 64) as usize;
    let line = p.w as usize * 4;
    for y in (a.1 as usize..a.3 as usize).step_by(n) {
        for x in (a.0 as usize..a.2 as usize).step_by(n) {
            let (x1, y1) = ((x + n).min(a.2 as usize), (y + n).min(a.3 as usize));
            let mut sum = [0u32; 4];
            for r in y..y1 {
                p.bgra[r * line + x * 4..r * line + x1 * 4].as_chunks::<4>().0.iter().for_each(|q| (0..4).for_each(|i| sum[i] += q[i] as u32));
            }
            let mean = sum.map(|s| (s / ((x1 - x) * (y1 - y)) as u32) as u8);
            for r in y..y1 {
                p.bgra[r * line + x * 4..r * line + x1 * 4].as_chunks_mut::<4>().0.fill(mean);
            }
        }
    }
}
/// Where the line of an arrow ends, and the corners of its head.
fn head(from: Point, to: Point, width: f32) -> (Point, [Point; 3]) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let long = dx.hypot(dy).max(0.01);
    let (dx, dy) = (dx / long, dy / long);
    // A short arrow has a small head.
    let l = (width * 4.5).min(long);
    let (foot, side) = ((to.0 - dx * l, to.1 - dy * l), l * 0.55);
    (foot, [to, (foot.0 - dy * side, foot.1 + dx * side), (foot.0 + dy * side, foot.1 - dx * side)])
}

fn colour(hex: u32, a: f32) -> D2D1_COLOR_F {
    let c = smooth_core::color::rgb(hex);
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a }
}
fn v(p: Point) -> Vector2 {
    Vector2 { X: p.0, Y: p.1 }
}
fn inside(r: &D2D_RECT_F, p: Point) -> bool {
    p.0 >= r.left && p.0 < r.right && p.1 >= r.top && p.1 < r.bottom
}
unsafe fn arrow(t: &ID2D1RenderTarget, from: Point, to: Point, width: f32, b: &ID2D1SolidColorBrush) -> Result<()> {
    unsafe {
        let (foot, corners) = head(from, to, width);
        t.DrawLine(v(from), v(foot), b, width, None);
        let g = t.GetFactory()?.CreatePathGeometry()?;
        let s = g.Open()?;
        s.BeginFigure(v(corners[0]), D2D1_FIGURE_BEGIN_FILLED);
        s.AddLine(v(corners[1]));
        s.AddLine(v(corners[2]));
        s.EndFigure(D2D1_FIGURE_END_CLOSED);
        s.Close()?;
        t.FillGeometry(&g, b, None);
        Ok(())
    }
}
unsafe fn layout(d: &Drawing, text: &[u16], size: f32) -> Result<IDWriteTextLayout> {
    unsafe {
        let f = d.write.CreateTextFormat(w!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, w!(""))?;
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        d.write.CreateTextLayout(text, &f, 1e5, 1e5)
    }
}

impl Editor {
    fn new(picture: Pixels, accent: Color) -> Editor {
        let mut original = picture;
        // Whatever is transparent lies on white, as it does when it is pasted elsewhere.
        for q in original.bgra.as_chunks_mut::<4>().0 {
            let rest = 255 - q[3];
            *q = [q[0].saturating_add(rest), q[1].saturating_add(rest), q[2].saturating_add(rest), 255];
        }
        let base = original.clone();
        Editor { original, base, marks: vec![], typing: false, tool: Tool::Arrow, colour: COLOURS[0], accent, from: None, at: (0.0, 0.0), size: (1, 1), k: 1.0, draw: None, spots: vec![], done: None }
    }
    /// How large the picture is shown, and where.
    fn view(&self) -> (f32, Point) {
        let m = MARGIN * self.k;
        let (w, h) = (self.size.0 as f32, self.size.1 as f32 - BAR * self.k);
        let (pw, ph) = (self.base.w as f32, self.base.h as f32);
        let z = ((w - 2.0 * m) / pw).min((h - 2.0 * m) / ph).clamp(0.01, 2.0);
        (z, (((w - pw * z) / 2.0).round(), ((h - ph * z) / 2.0).round()))
    }
    fn on_picture(&self, p: Point) -> Point {
        let (z, o) = self.view();
        (((p.0 - o.0) / z).clamp(0.0, self.base.w as f32), ((p.1 - o.1) / z).clamp(0.0, self.base.h as f32))
    }
    /// What dragging would add now.
    fn dragged(&self) -> Option<Mark> {
        let (from, to) = (self.from?, self.on_picture(self.at));
        let z = self.view().0;
        if (from.0 - to.0).hypot(from.1 - to.1) * z < 4.0 {
            return None;
        }
        match self.tool {
            Tool::Arrow => Some(Mark::Arrow { from, to, colour: self.colour, width: 5.0 * self.k / z }),
            Tool::Blocks => {
                let whole = Area(0, 0, self.base.w as i32, self.base.h as i32);
                Area::between((from.0 as i32, from.1 as i32), (to.0 as i32, to.1 as i32)).within(whole).map(Mark::Blocks)
            }
            Tool::Text => None,
        }
    }
    fn cover(&mut self) {
        self.base = self.original.clone();
        for m in &self.marks {
            if let Mark::Blocks(a) = m {
                pixelate(&mut self.base, *a);
            }
        }
        if let Some(d) = &self.draw {
            if unsafe { d.picture.CopyFromMemory(None, self.base.bgra.as_ptr() as _, self.base.w * 4) }.is_err() {
                self.draw = None;
            }
        }
    }
    /// The text is written. An empty one was none.
    fn settle(&mut self) {
        if std::mem::take(&mut self.typing) && matches!(self.marks.last(), Some(Mark::Text { text, .. }) if text.is_empty()) {
            self.marks.pop();
        }
    }
    fn undo(&mut self) {
        self.typing = false;
        if let Some(Mark::Blocks(_)) = self.marks.pop() {
            self.cover();
        }
    }
    fn press(&mut self, p: Point) -> Option<Do> {
        self.at = p;
        if let Some((_, d)) = self.spots.iter().find(|s| inside(&s.0, p)) {
            return Some(*d);
        }
        self.settle();
        let on = self.on_picture(p);
        if self.tool == Tool::Text {
            let size = 24.0 * self.k / self.view().0;
            self.marks.push(Mark::Text { at: (on.0, on.1 - size * 0.65), text: vec![], colour: self.colour, size });
            self.typing = true;
        } else {
            self.from = Some(on);
        }
        None
    }
    fn release(&mut self) {
        let m = self.dragged();
        self.from = None;
        if let Some(m) = m {
            let covers = matches!(m, Mark::Blocks(_));
            self.marks.push(m);
            if covers {
                self.cover();
            }
        }
    }
    fn typed(&mut self, c: u16) {
        let Some(Mark::Text { text, .. }) = self.marks.last_mut().filter(|_| self.typing) else { return };
        match c {
            8 => {
                // Half a character is none.
                if text.pop().is_some_and(|c| (0xdc00..0xe000).contains(&c)) {
                    text.pop();
                }
            }
            0..32 | 127 => {}
            _ => text.push(c),
        }
    }

    /// The picture and everything on it, one unit for each of its pixels.
    unsafe fn scene(&self, d: &Drawing) -> Result<()> {
        unsafe {
            let t = &d.to;
            let all = Area(0, 0, self.base.w as i32, self.base.h as i32).rect();
            t.PushAxisAlignedClip(&all, D2D1_ANTIALIAS_MODE_ALIASED);
            t.DrawBitmap(&d.picture, Some(&all), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            let new = self.dragged();
            for m in self.marks.iter().chain(&new) {
                match m {
                    Mark::Arrow { from, to, colour: c, width } => arrow(t, *from, *to, *width, &t.CreateSolidColorBrush(&colour(*c, 1.0), None)?)?,
                    Mark::Text { at, text, colour: c, size } => {
                        t.DrawTextLayout(v(*at), &layout(d, text, *size)?, &t.CreateSolidColorBrush(&colour(*c, 1.0), None)?, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT)
                    }
                    Mark::Blocks(_) => {}
                }
            }
            if let Some(Mark::Blocks(a)) = &new {
                t.FillRectangle(&a.rect(), &t.CreateSolidColorBrush(&colour(0x808080, 0.45), None)?);
                t.DrawRectangle(&a.rect(), &t.CreateSolidColorBrush(&colour(0xffffff, 0.9), None)?, 1.5 * self.k / self.view().0, None);
            }
            t.PopAxisAlignedClip();
            Ok(())
        }
    }
    fn paint(&mut self) -> Result<()> {
        let Some(d) = &self.draw else { return Ok(()) };
        let (z, o) = self.view();
        let k = self.k;
        let mut spots = vec![];
        unsafe {
            let t = &d.to;
            t.BeginDraw();
            t.Clear(Some(&colour(0x15171f, 1.0)));
            t.SetTransform(&Matrix3x2 { M11: z, M12: 0.0, M21: 0.0, M22: z, M31: o.0, M32: o.1 });
            let drawn = self.scene(d);
            if let Some(Mark::Text { at, text, colour: c, size }) = self.marks.last().filter(|_| self.typing) {
                let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
                layout(d, text, *size)?.HitTestTextPosition(text.len() as u32, false, &mut x, &mut y, &mut m)?;
                let (x, y) = (at.0 + x, at.1 + y);
                t.DrawLine(v((x, y)), v((x, y + size * 1.3)), &t.CreateSolidColorBrush(&colour(*c, 1.0), None)?, 2.0 * k / z, None);
            }
            t.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
            drawn?;

            // The bar. Where there is no room for words, the signs have to do.
            let tools = [(Tool::Arrow, tr("Arrow")), (Tool::Text, tr("Text")), (Tool::Blocks, tr("Pixelate"))];
            let words = |s: &str| -> Result<(IDWriteTextLayout, f32, f32)> {
                let l = layout(d, &s.encode_utf16().collect::<Vec<_>>(), 13.0 * k)?;
                let mut m = DWRITE_TEXT_METRICS::default();
                l.GetMetrics(&mut m)?;
                Ok((l, m.width, m.height))
            };
            let (undo, copy) = (words(&format!("↶  {}", tr("Undo")))?, words(tr("Copy"))?);
            let named = tools.iter().map(|t| words(t.1)).collect::<Result<Vec<_>>>()?;
            let (sign, pad, gap, dot) = (34.0 * k, 14.0 * k, 6.0 * k, 28.0 * k);
            let rest = COLOURS.len() as f32 * dot + undo.1 + copy.1 + 4.0 * pad + 6.0 * gap;
            let full = named.iter().map(|n| sign + n.1 + pad + gap).sum::<f32>() + rest;
            let wide = full + 2.0 * pad < self.size.0 as f32;
            let total = if wide { full } else { 3.0 * (sign + gap) + rest };
            let cy = self.size.1 as f32 - BAR * k / 2.0 - 4.0 * k;
            let mut x = (self.size.0 as f32 - total) / 2.0;
            let pill = |l: f32, r: f32, h: f32, c: D2D1_COLOR_F| -> Result<()> {
                let rect = D2D_RECT_F { left: l, top: cy - h, right: r, bottom: cy + h };
                t.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: h, radiusY: h }, &t.CreateSolidColorBrush(&c, None)?);
                Ok(())
            };
            let mut spot = |l: f32, r: f32, what: Do| {
                let rect = D2D_RECT_F { left: l, top: cy - 17.0 * k, right: r, bottom: cy + 17.0 * k };
                spots.push((rect, what));
                inside(&rect, self.at) && self.from.is_none()
            };
            pill(x - pad, x + total + pad - gap, 24.0 * k, colour(0x232735, 1.0))?;
            let white = t.CreateSolidColorBrush(&colour(0xffffff, 1.0), None)?;
            let accent = D2D1_COLOR_F { r: self.accent.r, g: self.accent.g, b: self.accent.b, a: 1.0 };
            for (i, (tool, _)) in tools.into_iter().enumerate() {
                let w = if wide { sign + named[i].1 + pad } else { sign };
                let over = spot(x, x + w, Do::Tool(tool));
                if self.tool == tool {
                    pill(x, x + w, 17.0 * k, D2D1_COLOR_F { a: 0.45, ..accent })?;
                } else if over {
                    pill(x, x + w, 17.0 * k, colour(0xffffff, 0.1))?;
                }
                let c = x + 18.0 * k;
                match tool {
                    Tool::Arrow => arrow(t, (c - 6.0 * k, cy + 6.0 * k), (c + 6.0 * k, cy - 6.0 * k), 2.0 * k, &white)?,
                    Tool::Text => {
                        let l = words("T")?;
                        t.DrawTextLayout(v((c - l.1 / 2.0, cy - l.2 / 2.0)), &l.0, &white, D2D1_DRAW_TEXT_OPTIONS_NONE);
                    }
                    Tool::Blocks => {
                        for n in [0, 2, 4, 6, 8] {
                            let (l, u) = (c + ((n % 3) as f32 * 4.0 - 6.0) * k, cy + ((n / 3) as f32 * 4.0 - 6.0) * k);
                            t.FillRectangle(&D2D_RECT_F { left: l, top: u, right: l + 4.0 * k, bottom: u + 4.0 * k }, &white);
                        }
                    }
                }
                if wide {
                    t.DrawTextLayout(v((x + sign, cy - named[i].2 / 2.0)), &named[i].0, &white, D2D1_DRAW_TEXT_OPTIONS_NONE);
                }
                x += w + gap;
            }
            x += 2.0 * gap;
            for c in COLOURS {
                let over = spot(x, x + dot, Do::Colour(c));
                let at = |r: f32| D2D1_ELLIPSE { point: v((x + dot / 2.0, cy)), radiusX: r, radiusY: r };
                t.FillEllipse(&at(8.0 * k), &t.CreateSolidColorBrush(&colour(c, 1.0), None)?);
                let ring = if self.colour == c {
                    1.0
                } else if over {
                    0.6
                } else {
                    0.25
                };
                t.DrawEllipse(&at(if self.colour == c { 11.0 * k } else { 8.0 * k }), &t.CreateSolidColorBrush(&colour(0xffffff, ring), None)?, 1.5 * k, None);
                x += dot;
            }
            x += 2.0 * gap;
            for (l, what) in [(undo, Do::Undo), (copy, Do::Copy)] {
                let w = l.1 + 2.0 * pad;
                let over = spot(x, x + w, what);
                let c = if what == Do::Copy { D2D1_COLOR_F { a: if over { 1.0 } else { 0.85 }, ..accent } } else { colour(0xffffff, if over { 0.1 } else { 0.0 }) };
                pill(x, x + w, 17.0 * k, c)?;
                let ink = match what {
                    Do::Copy => colour(0x000000, 0.9),
                    _ => colour(0xffffff, if self.marks.is_empty() { 0.35 } else { 1.0 }),
                };
                t.DrawTextLayout(v((x + pad, cy - l.2 / 2.0)), &l.0, &t.CreateSolidColorBrush(&ink, None)?, D2D1_DRAW_TEXT_OPTIONS_NONE);
                x += w + gap;
            }
            t.EndDraw(None, None)?;
        }
        self.spots = spots;
        Ok(())
    }
    /// The picture with everything on it.
    fn result(&self) -> Result<Pixels> {
        let (w, h) = (self.base.w, self.base.h);
        on_bitmap(&self.base, w, h, |d| unsafe {
            d.to.BeginDraw();
            let drawn = self.scene(&d);
            d.to.EndDraw(None, None)?;
            drawn
        })
    }
}
/// Paint without a window.
fn on_bitmap(picture: &Pixels, w: u32, h: u32, paint: impl FnOnce(Drawing) -> Result<()>) -> Result<Pixels> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let b = f.CreateBitmap(w, h, &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?;
        paint(drawing(picture, |f, p, _| f.CreateWicBitmapRenderTarget(&b, p))?)?;
        let mut out = Pixels { w, h, bgra: vec![0; w as usize * h as usize * 4] };
        b.CopyPixels(std::ptr::null(), w * 4, &mut out.bgra)?;
        out.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
        Ok(out)
    }
}
/// What it looks like with something in it, for `--render draw`; `draw-result` is what comes out of that.
pub fn sample(result: bool, accent: Color, k: f32) -> Result<Pixels> {
    let mut e = Editor::new(crate::snip::sample(false, crate::snip::Want::Picture, accent, 1.0)?, accent);
    (e.size, e.k) = (((1360.0 * k) as u32, (840.0 * k) as u32), k);
    e.marks = vec![
        Mark::Blocks(Area(300, 380, 640, 470)),
        Mark::Arrow { from: (900.0, 250.0), to: (560.0, 300.0), colour: COLOURS[0], width: 5.0 },
        Mark::Text { at: (910.0, 230.0), text: "Größe 8 👍".encode_utf16().collect(), colour: COLOURS[1], size: 24.0 },
    ];
    e.typing = true;
    e.cover();
    if result {
        return e.result();
    }
    let base = e.base.clone();
    on_bitmap(&base, e.size.0, e.size.1, |d| {
        e.draw = Some(d);
        e.paint()
    })
}

const MARGIN: f32 = 20.0;
const BAR: f32 = 72.0;

thread_local! {
    static EDITOR: RefCell<Option<Editor>> = const { RefCell::new(None) };
}
fn with<R>(f: impl FnOnce(&mut Editor) -> R) -> Option<R> {
    EDITOR.with_borrow_mut(|e| e.as_mut().map(f))
}
static OPEN: AtomicUsize = AtomicUsize::new(0);
/// Is somebody drawing?
pub fn open() -> bool {
    OPEN.load(SeqCst) > 0
}

unsafe fn finish(h: HWND) {
    let r = with(|e| {
        e.settle();
        e.result().map(|p| e.done = Some(p))
    });
    unsafe {
        match r {
            // It stays open, so that nothing is lost.
            Some(Err(e)) => _ = MessageBoxW(Some(h), &HSTRING::from(e.message()), &HSTRING::from(tr("That did not work")), MB_ICONWARNING),
            _ => PostQuitMessage(0),
        }
    }
}
unsafe fn act(h: HWND, d: Do) {
    with(|e| match d {
        Do::Tool(t) => {
            e.settle();
            e.tool = t;
        }
        Do::Colour(c) => {
            e.colour = c;
            if let Some(Mark::Text { colour, .. }) = e.marks.last_mut().filter(|_| e.typing) {
                *colour = c;
            }
        }
        Do::Undo => e.undo(),
        Do::Copy => {}
    });
    if d == Do::Copy {
        unsafe { finish(h) };
    }
}
fn target(h: HWND, e: &Editor) -> Result<Drawing> {
    drawing(&e.base, |f, p, _| unsafe {
        let size = D2D_SIZE_U { width: e.size.0, height: e.size.1 };
        f.CreateHwndRenderTarget(p, &D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: h, pixelSize: size, presentOptions: D2D1_PRESENT_OPTIONS_NONE })?.cast()
    })
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = ((l.0 & 0xffff) as i16 as f32, (l.0 >> 16 & 0xffff) as i16 as f32);
    unsafe {
        match m {
            WM_MOUSEMOVE => _ = with(|e| e.at = at),
            WM_LBUTTONDOWN => {
                if let Some(d) = with(|e| e.press(at)).flatten() {
                    act(h, d);
                } else {
                    SetCapture(h);
                }
            }
            WM_LBUTTONUP => {
                with(|e| {
                    e.at = at;
                    e.release();
                });
                let _ = ReleaseCapture();
            }
            // Taken away by something else: this drag is over.
            WM_CAPTURECHANGED => _ = EDITOR.with(|e| e.try_borrow_mut().map(|mut e| e.as_mut().map(|e| e.from = None))),
            WM_CHAR => _ = with(|e| e.typed(w.0 as u16)),
            WM_KEYDOWN => {
                let (ctrl, shift) = (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0);
                // Held down, the Enter that ends a text must not end the drawing as well.
                let again = l.0 >> 30 & 1 == 1;
                let typing = with(|e| e.typing).unwrap_or_default();
                match VIRTUAL_KEY(w.0 as u16) {
                    VK_Z if ctrl => act(h, Do::Undo),
                    VK_C | VK_S if ctrl && !again => act(h, Do::Copy),
                    VK_RETURN if typing && shift => {
                        _ = with(|e| {
                            if let Some(Mark::Text { text, .. }) = e.marks.last_mut() {
                                text.push(10);
                            }
                        })
                    }
                    VK_RETURN | VK_ESCAPE if typing => _ = with(|e| e.settle()),
                    VK_RETURN if !again => act(h, Do::Copy),
                    VK_ESCAPE if !again => _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)),
                    VK_1 if !typing => act(h, Do::Tool(Tool::Arrow)),
                    VK_2 if !typing => act(h, Do::Tool(Tool::Text)),
                    VK_3 if !typing => act(h, Do::Tool(Tool::Blocks)),
                    _ => return DefWindowProcW(h, m, w, l),
                }
            }
            WM_CLOSE => {
                let changed = with(|e| {
                    e.settle();
                    !e.marks.is_empty()
                });
                if changed == Some(true) && MessageBoxW(Some(h), &HSTRING::from(tr("Discard the changes?")), &HSTRING::from(tr("Draw on it")), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
                    return LRESULT(0);
                }
                PostQuitMessage(0);
            }
            WM_SIZE => {
                _ = with(|e| {
                    e.size = ((l.0 & 0xffff).max(1) as u32, (l.0 >> 16 & 0xffff).max(1) as u32);
                    let size = D2D_SIZE_U { width: e.size.0, height: e.size.1 };
                    if let Some(d) = &e.draw {
                        if d.to.cast::<ID2D1HwndRenderTarget>().and_then(|t| t.Resize(&size)).is_err() {
                            e.draw = None;
                        }
                    }
                })
            }
            WM_DPICHANGED => {
                with(|e| e.k = (w.0 & 0xffff) as f32 / 96.0);
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_GETMINMAXINFO => {
                let k = GetDpiForWindow(h) as f32 / 96.0;
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (SMALLEST.0 * k) as i32, y: (SMALLEST.1 * k) as i32 };
                return LRESULT(0);
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                with(|e| {
                    // The graphics card may have been reset meanwhile. Once more with a new target, then.
                    for _ in 0..2 {
                        if e.draw.is_none() {
                            e.draw = target(h, e).ok();
                        }
                        if e.paint().is_ok() {
                            break;
                        }
                        e.draw = None;
                    }
                });
                return LRESULT(0);
            }
            _ => return DefWindowProcW(h, m, w, l),
        }
        let _ = InvalidateRect(Some(h), None, false);
    }
    LRESULT(0)
}
const SMALLEST: (f32, f32) = (640.0, 360.0);

/// `None` if nothing came of it. Blocks until the window is closed, so call it on a thread of its own.
pub fn edit(picture: Pixels, accent: Color) -> Result<Option<Pixels>> {
    OPEN.fetch_add(1, SeqCst);
    let r = show(Editor::new(picture, accent));
    EDITOR.set(None);
    OPEN.fetch_sub(1, SeqCst);
    r
}
fn show(mut e: Editor) -> Result<Option<Pixels>> {
    let (all, at) = (util::monitors(), util::cursor());
    let here = all.iter().find(|m| (m.x..m.x + m.w).contains(&at.0) && (m.y..m.y + m.h).contains(&at.1)).or(all.first()).ok_or(Error::from(E_FAIL))?;
    e.k = here.scale;
    let room = |have: i32, want: f32, least: f32| (want * e.k).max(least * e.k).min(have as f32 * 0.86) as i32;
    let (w, h) = (room(here.w, e.base.w as f32 / e.k + 2.0 * MARGIN, 860.0), room(here.h, e.base.h as f32 / e.k + 2.0 * MARGIN + BAR, 420.0));
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let class = w!("LeisteDraw");
        // The icon has the first number in the program. Once the class is there, this does nothing.
        let icon = LoadIconW(Some(hi.into()), PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: class, hIcon: icon, hCursor: LoadCursorW(None, IDC_CROSS)?, ..Default::default() });
        let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
        AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0), (e.k * 96.0) as u32)?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let title = HSTRING::from(tr("Draw on it"));
        EDITOR.set(Some(e));
        let window = CreateWindowExW(WINDOW_EX_STYLE(0), class, &title, WS_OVERLAPPEDWINDOW, here.x + (here.w - w) / 2, here.y + (here.h - h) / 2, w, h, None, None, Some(hi.into()), None)?;
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let mut c = RECT::default();
        GetClientRect(window, &mut c)?;
        with(|e| (e.size, e.k) = ((c.right.max(1) as u32, c.bottom.max(1) as u32), GetDpiForWindow(window) as f32 / 96.0));
        // An error now is told; later there is something to lose.
        let ready = with(|e| {
            e.draw = Some(target(window, e)?);
            e.paint()
        });
        if let Some(Err(e)) = ready {
            let _ = DestroyWindow(window);
            return Err(e);
        }
        let _ = ShowWindow(window, SW_SHOWNORMAL);
        util::foreground(window);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        let e = EDITOR.take();
        let _ = DestroyWindow(window);
        Ok(e.and_then(|e| e.done))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn editor() -> Editor {
        let bgra = (0..64 * 64u32).flat_map(|i| [(i % 251) as u8, (i / 64) as u8, 7, 255]).collect();
        let mut e = Editor::new(Pixels { w: 64, h: 64, bgra }, smooth_core::color::rgb(0));
        // Large enough for the picture as it is, at the place (100, 20).
        (e.size, e.k) = ((264, 176), 1.0);
        e
    }
    fn drag(e: &mut Editor, a: Point, b: Point) {
        e.press(a);
        e.at = b;
        e.release();
    }
    #[test]
    fn unreadable_only_where_wanted() {
        let mut e = editor();
        e.tool = Tool::Blocks;
        let (z, o) = e.view();
        assert_eq!(z, 1.0);
        drag(&mut e, (o.0 + 8.0, o.1 + 8.0), (o.0 + 39.0, o.1 + 39.0));
        let at = |p: &Pixels, x: usize, y: usize| p.bgra.as_chunks::<4>().0[y * 64 + x];
        assert_eq!(at(&e.base, 8, 8), at(&e.base, 23, 23), "one colour in a square");
        assert_ne!(at(&e.base, 8, 8), at(&e.base, 24, 24));
        for (x, y) in [(7, 8), (8, 7), (40, 39), (39, 40)] {
            assert_eq!(at(&e.base, x, y), at(&e.original, x, y));
        }
        e.undo();
        assert_eq!(e.base, e.original);
    }
    #[test]
    fn writing() {
        let mut e = editor();
        e.tool = Tool::Text;
        e.press((120.0, 40.0));
        "a👍".encode_utf16().chain([27, 8]).for_each(|c| e.typed(c));
        assert!(matches!(&e.marks[..], [Mark::Text { text, .. }] if *text == [97]), "all of the last character is gone");
        // The next one ends it, and nothing remains of a text without letters.
        e.press((130.0, 50.0));
        e.settle();
        assert_eq!((e.marks.len(), e.typing), (1, false));
        e.typed(98);
        assert!(matches!(&e.marks[..], [Mark::Text { text, .. }] if *text == [97]));
    }
    /// Opens a real window, so it needs a screen.
    #[test]
    #[ignore]
    fn in_a_window() {
        use std::time::Duration;
        let run = |how: fn(HWND, &dyn Fn(u32, usize, isize))| {
            let (tx, rx) = std::sync::mpsc::channel();
            let picture = Pixels { w: 900, h: 400, bgra: (0..900 * 400u32).flat_map(|i| [(i % 251) as u8, 90, 200, 255]).collect() };
            let before = picture.clone();
            util::thread("draw", move || tx.send(edit(picture, smooth_core::color::rgb(0x7aa2f7)).unwrap()).unwrap());
            let find = || unsafe { FindWindowW(w!("LeisteDraw"), None) }.ok().filter(|h| unsafe { IsWindowVisible(*h) }.as_bool());
            let h = (0..300).find_map(|_| find().or_else(|| (std::thread::sleep(Duration::from_millis(10)), None).1)).expect("no window");
            how(h, &|m, w, l| unsafe { PostMessageW(Some(h), m, WPARAM(w), LPARAM(l)).unwrap() });
            (before, rx.recv_timeout(Duration::from_secs(5)).expect("it stays open"))
        };
        const fn at(x: isize, y: isize) -> isize {
            y << 16 | x
        }
        // An arrow, something covered, a word, and Enter twice: one ends the word, the next one is for the picture.
        let (before, after) = run(|_, post| {
            for (key, to) in [('1', at(400, 200)), ('3', at(500, 300))] {
                post(WM_KEYDOWN, key as usize, 0);
                post(WM_LBUTTONDOWN, 1, at(200, 100));
                post(WM_MOUSEMOVE, 1, to);
                post(WM_LBUTTONUP, 0, to);
            }
            post(WM_KEYDOWN, '2' as usize, 0);
            post(WM_LBUTTONDOWN, 1, at(300, 350));
            post(WM_LBUTTONUP, 0, at(300, 350));
            "Hallo".chars().for_each(|c| post(WM_CHAR, c as usize, 0));
            post(WM_KEYDOWN, VK_RETURN.0 as usize, 0);
            post(WM_KEYDOWN, VK_RETURN.0 as usize, 0);
        });
        let after = after.unwrap();
        assert_eq!((after.w, after.h), (900, 400));
        let changed =
            |x: std::ops::Range<usize>, y: std::ops::Range<usize>| y.flat_map(|y| x.clone().map(move |x| (y * 900 + x) * 4)).filter(|i| before.bgra[*i..*i + 4] != after.bgra[*i..*i + 4]).count();
        assert!(changed(200..450, 100..270) > 30_000, "covered");
        assert!(changed(280..380, 300..380) > 200, "the word");
        assert_eq!(changed(600..900, 0..400), 0, "nothing elsewhere");
        // Nothing drawn: Esc closes it without a question.
        assert_eq!(run(|_, post| post(WM_KEYDOWN, VK_ESCAPE.0 as usize, 0)).1, None);
    }
    #[test]
    fn arrows() {
        let (foot, c) = head((0.0, 0.0), (100.0, 0.0), 4.0);
        assert_eq!((foot, c[0]), ((82.0, 0.0), (100.0, 0.0)));
        assert_eq!((c[1].1, c[2].1), (-c[2].1, -c[1].1));
        assert!(head((5.0, 5.0), (5.0, 5.0), 4.0).1.iter().all(|p| p.0.is_finite() && p.1.is_finite()));
        // A click is no arrow.
        let mut e = editor();
        drag(&mut e, (120.0, 40.0), (121.0, 41.0));
        assert!(e.marks.is_empty());
    }
}
