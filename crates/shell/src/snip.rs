//! Taking a screenshot of a part of the screen. Everything stands still while somebody chooses: a picture of all
//! screens lies on top of them, darkened, and what is chosen is cut out of it. Drag an area, click a window, or press
//! Enter for the whole screen. The same goes for an area to film. It has a thread and a window of its own, so the bar goes on living beneath it.
use smooth_core::color::Color;
use smooth_core::i18n::tr;
use smooth_platform::image::Pixels;
use smooth_platform::{util, wins};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::Mutex;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

/// A part of the picture: left, top, right, bottom. The last two are just outside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area(pub i32, pub i32, pub i32, pub i32);
impl Area {
    /// Both corners belong to it, so that the last row of the screen can be reached.
    pub fn between(a: (i32, i32), b: (i32, i32)) -> Area {
        Area(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0) + 1, a.1.max(b.1) + 1)
    }
    pub fn within(self, o: Area) -> Option<Area> {
        let r = Area(self.0.max(o.0), self.1.max(o.1), self.2.min(o.2), self.3.min(o.3));
        (r.0 < r.2 && r.1 < r.3).then_some(r)
    }
    fn holds(&self, p: (i32, i32)) -> bool {
        (self.0..self.2).contains(&p.0) && (self.1..self.3).contains(&p.1)
    }
    pub fn size(&self) -> (i32, i32) {
        (self.2 - self.0, self.3 - self.1)
    }
    pub fn rect(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.0 as f32, top: self.1 as f32, right: self.2 as f32, bottom: self.3 as f32 }
    }
}
fn cut(p: &Pixels, a: Area) -> Pixels {
    let (w, h) = a.size();
    let row = |y: i32| ((y as usize * p.w as usize + a.0 as usize) * 4)..((y as usize * p.w as usize + a.2 as usize) * 4);
    Pixels { w: w as u32, h: h as u32, bgra: (a.1..a.3).flat_map(|y| &p.bgra[row(y)]).copied().collect() }
}

/// What the area is chosen for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Want {
    Picture,
    /// Only the text in it.
    Text,
    Video,
}
pub struct Chosen {
    pub picture: Pixels,
    /// Where it is on the desktop.
    pub at: Area,
    pub want: Want,
    /// A video with sound.
    pub sound: bool,
}

/// A click that slips a little is still a click.
const SLIP: i32 = 4;

pub struct Drawing {
    pub to: ID2D1RenderTarget,
    pub picture: ID2D1Bitmap,
    pub write: IDWriteFactory,
}
struct View {
    picture: Pixels,
    screens: Vec<(Area, f32)>,
    /// Front to back.
    windows: Vec<Area>,
    accent: Color,
    want: Want,
    sound: bool,
    at: (i32, i32),
    from: Option<(i32, i32)>,
    chosen: Option<Area>,
    draw: Option<Drawing>,
}
impl View {
    fn whole(&self) -> Area {
        Area(0, 0, self.picture.w as i32, self.picture.h as i32)
    }
    fn screen(&self) -> (Area, f32) {
        self.screens.iter().find(|s| s.0.holds(self.at)).copied().unwrap_or((self.whole(), 1.0))
    }
    fn dragged(&self) -> Option<Area> {
        let f = self.from?;
        let far = (f.0 - self.at.0).abs() >= SLIP || (f.1 - self.at.1).abs() >= SLIP;
        far.then(|| Area::between(f, self.at)).and_then(|a| a.within(self.whole()))
    }
    /// What would be taken right now.
    fn aim(&self) -> Option<Area> {
        self.dragged().or_else(|| self.windows.iter().find(|w| w.holds(self.at)).and_then(|w| w.within(self.whole())))
    }

    fn paint(&self) -> Result<()> {
        let Some(d) = &self.draw else { return Ok(()) };
        let (screen, k) = self.screen();
        let dragged = self.dragged();
        let aim = self.aim();
        unsafe {
            let t = &d.to;
            let brush = |c: D2D1_COLOR_F| t.CreateSolidColorBrush(&c, None);
            let grey = |v: f32, a: f32| D2D1_COLOR_F { r: v, g: v, b: v, a };
            let accent = D2D1_COLOR_F { r: self.accent.r, g: self.accent.g, b: self.accent.b, a: 1.0 };
            t.BeginDraw();
            let all = self.whole().rect();
            t.DrawBitmap(&d.picture, Some(&all), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&all));
            t.FillRectangle(&all, &brush(grey(0.0, 0.45))?);
            if let Some(a) = aim {
                let r = a.rect();
                t.DrawBitmap(&d.picture, Some(&r), 1.0, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&r));
                let w = if dragged.is_some() { k.round().max(1.0) } else { 2.0 * k };
                // Around what is taken, not on it. A window at the edge of the screen has no room there.
                let e = if a.within(screen).is_some_and(|b| b == screen) { -w / 2.0 } else { w / 2.0 };
                let edge = D2D_RECT_F { left: r.left - e, top: r.top - e, right: r.right + e, bottom: r.bottom + e };
                t.DrawRectangle(&edge, &brush(if dragged.is_some() { grey(1.0, 0.95) } else { accent })?, w, None);
            }
            let (x, y) = (self.at.0 as f32 + 0.5, self.at.1 as f32 + 0.5);
            let s = screen.rect();
            if dragged.is_none() {
                let line = brush(grey(1.0, 0.55))?;
                t.DrawLine(Vector2 { X: s.left, Y: y }, Vector2 { X: s.right, Y: y }, &line, 1.0, None);
                t.DrawLine(Vector2 { X: x, Y: s.top }, Vector2 { X: x, Y: s.bottom }, &line, 1.0, None);
            }

            // The magnifier, beside the pointer and on the same screen.
            let (r, gap, zoom) = (62.0 * k, 26.0 * k, (8.0 * k).round());
            let foot = 40.0 * k;
            let cx = if x + gap + 2.0 * r > s.right { x - gap - r } else { x + gap + r };
            let cy = if y + gap + 2.0 * r + foot > s.bottom { y - gap - r - foot } else { y + gap + r };
            let lens = D2D1_ELLIPSE { point: Vector2 { X: cx, Y: cy }, radiusX: r, radiusY: r };
            let glass = t.CreateBitmapBrush(
                &d.picture,
                Some(&D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR }),
                Some(&D2D1_BRUSH_PROPERTIES { opacity: 1.0, transform: Matrix3x2 { M11: zoom, M12: 0.0, M21: 0.0, M22: zoom, M31: cx - x * zoom, M32: cy - y * zoom } }),
            )?;
            t.FillEllipse(&lens, &glass);
            let q = zoom / 2.0;
            t.DrawRectangle(&D2D_RECT_F { left: cx - q, top: cy - q, right: cx + q, bottom: cy + q }, &brush(accent)?, 1.5 * k, None);
            t.DrawEllipse(&lens, &brush(grey(0.0, 0.35))?, 4.0 * k, None);
            t.DrawEllipse(&lens, &brush(grey(1.0, 0.9))?, 1.5 * k, None);

            let label = |text: &str, cx: f32, cy: f32| -> Result<()> {
                let f = d.write.CreateTextFormat(w!("Segoe UI Variable Text"), None, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, 13.0 * k, w!(""))?;
                f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let text: Vec<u16> = text.encode_utf16().collect();
                let mut m = DWRITE_TEXT_METRICS::default();
                d.write.CreateTextLayout(&text, &f, 4000.0, 100.0)?.GetMetrics(&mut m)?;
                let (w, h) = (m.width / 2.0 + 12.0 * k, 14.0 * k);
                let cx = cx.max(s.left + w + 6.0 * k).min(s.right - w - 6.0 * k);
                let r = D2D_RECT_F { left: cx - w, top: cy - h, right: cx + w, bottom: cy + h };
                let round = D2D1_ROUNDED_RECT { rect: r, radiusX: h, radiusY: h };
                t.FillRoundedRectangle(&round, &brush(D2D1_COLOR_F { r: 0.09, g: 0.1, b: 0.14, a: 0.88 })?);
                t.DrawRoundedRectangle(&round, &brush(grey(1.0, 0.22))?, k, None);
                t.DrawText(&text, &f, &r, &brush(grey(1.0, 1.0))?, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
                Ok(())
            };
            let i = (self.at.1.clamp(0, self.picture.h as i32 - 1) as usize * self.picture.w as usize + self.at.0.clamp(0, self.picture.w as i32 - 1) as usize) * 4;
            let p = &self.picture.bgra[i..i + 3];
            label(&format!("#{:02X}{:02X}{:02X}", p[2], p[1], p[0]), cx, cy + r + 22.0 * k)?;
            if let Some(a) = aim {
                let (w, h) = a.size();
                let (up, down) = (a.1 as f32 - 22.0 * k, a.3 as f32 + 22.0 * k);
                // Above it, or below, or inside where neither is on the screen.
                let y = if up - 16.0 * k > s.top {
                    up
                } else if down + 16.0 * k < s.bottom {
                    down
                } else {
                    a.1.max(screen.1) as f32 + 28.0 * k
                };
                label(&format!("{w} × {h}"), (a.0 + a.2) as f32 / 2.0, y)?;
            }
            if self.from.is_none() {
                let hint = match self.want {
                    Want::Text => tr("Drag over the text to copy it · T: picture · Esc: cancel").to_string(),
                    Want::Picture => tr("Drag an area or click a window · Enter: whole screen · T: copy text · V: video · Esc: cancel").to_string(),
                    Want::Video => {
                        let sound = if self.sound { tr("Video with sound") } else { tr("Video without sound") };
                        format!("{sound} · {}", tr("Drag an area or click a window · Enter: whole screen · S: sound · V: picture · Esc: cancel"))
                    }
                };
                label(&hint, (s.left + s.right) / 2.0, s.bottom - 90.0 * k)?;
            }
            t.EndDraw(None, None)
        }
    }
}

thread_local! {
    static VIEW: RefCell<Option<View>> = const { RefCell::new(None) };
}
/// Do something with the view, unless it is over already.
fn with<R>(f: impl FnOnce(&mut View) -> R) -> Option<R> {
    VIEW.with_borrow_mut(|v| v.as_mut().map(f))
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let at = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
    let end = |a: Option<Area>| {
        with(|v| v.chosen = a);
        unsafe { PostQuitMessage(0) };
    };
    unsafe {
        match m {
            WM_MOUSEMOVE => {
                let space = GetKeyState(VK_SPACE.0 as i32) < 0;
                with(|v| {
                    // With the space bar held, all of it moves.
                    if let Some(f) = v.from.as_mut().filter(|_| space) {
                        *f = (f.0 + at.0 - v.at.0, f.1 + at.1 - v.at.1);
                    }
                    v.at = at;
                });
                let _ = InvalidateRect(Some(h), None, false);
            }
            WM_LBUTTONDOWN => {
                SetCapture(h);
                with(|v| (v.at, v.from) = (at, Some(at)));
            }
            WM_LBUTTONUP => {
                let aim = with(|v| {
                    v.at = at;
                    v.from.and_then(|_| v.aim())
                });
                let _ = ReleaseCapture();
                match aim.flatten() {
                    Some(a) => end(Some(a)),
                    None => {
                        with(|v| v.from = None);
                        let _ = InvalidateRect(Some(h), None, false);
                    }
                }
            }
            WM_RBUTTONUP | WM_DISPLAYCHANGE => end(None),
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize => end(None),
            WM_KEYDOWN if w.0 == VK_RETURN.0 as usize => end(with(|v| v.screen().0)),
            WM_KEYDOWN if [VK_T, VK_V, VK_S].iter().any(|k| w.0 == k.0 as usize) => {
                with(|v| {
                    // The key that chose it takes it back.
                    let turn = |to| if v.want == to { Want::Picture } else { to };
                    match VIRTUAL_KEY(w.0 as u16) {
                        VK_T => v.want = turn(Want::Text),
                        // One video at a time.
                        VK_V if !smooth_platform::record::on() => v.want = turn(Want::Video),
                        VK_S if v.want == Want::Video => v.sound ^= true,
                        _ => {}
                    }
                });
                let _ = InvalidateRect(Some(h), None, false);
            }
            // Somebody has gone elsewhere.
            WM_ACTIVATE if w.0 & 0xffff == 0 => end(None),
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let _ = ValidateRect(Some(h), None);
                if with(|v| v.paint()).is_some_and(|r| r.is_err()) {
                    end(None);
                }
            }
            _ => return DefWindowProcW(h, m, w, l),
        }
    }
    LRESULT(0)
}

/// Everything that is on the screens now.
fn freeze(o: Area) -> Option<Pixels> {
    let (w, h) = o.size();
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let b = CreateCompatibleBitmap(screen, w, h);
        let was = SelectObject(dc, b.into());
        let ok = BitBlt(dc, 0, 0, w, h, Some(screen), o.0, o.1, SRCCOPY | CAPTUREBLT).is_ok();
        SelectObject(dc, was);
        let p = ok.then(|| smooth_platform::image::from_hbitmap(b)).flatten();
        let _ = DeleteObject(b.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        p.map(|mut p| {
            p.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
            p
        })
    }
}

pub fn drawing(p: &Pixels, target: impl FnOnce(&ID2D1Factory, &D2D1_RENDER_TARGET_PROPERTIES, D2D_SIZE_U) -> Result<ID2D1RenderTarget>) -> Result<Drawing> {
    unsafe {
        let f: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let format = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE };
        let size = D2D_SIZE_U { width: p.w, height: p.h };
        // One unit is one pixel, whatever the scaling.
        let to = target(&f, &D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: format, dpiX: 96.0, dpiY: 96.0, ..Default::default() }, size)?;
        to.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let picture = to.CreateBitmap(size, Some(p.bgra.as_ptr() as _), p.w * 4, &D2D1_BITMAP_PROPERTIES { pixelFormat: format, dpiX: 96.0, dpiY: 96.0 })?;
        Ok(Drawing { to, picture, write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? })
    }
}
/// What it looks like over a made-up screen, for `--render snip`, `snip-window` and `snip-video`.
pub fn sample(drag: bool, want: Want, accent: Color, k: f32) -> Result<Pixels> {
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::*;
    let (w, h) = ((1280.0 * k) as u32, (720.0 * k) as u32);
    let at = |x: f32, y: f32| ((x * k) as i32, (y * k) as i32);
    let window = Area::between(at(180.0, 110.0), at(760.0, 520.0));
    let dot = |x: u32, y: u32| {
        if window.holds((x as i32, y as i32)) {
            [240 - (y / 9 % 2 * 14) as u8, 236, 232, 255]
        } else {
            [(90 + x * 120 / w) as u8, (70 + y * 60 / h) as u8, (60 + x * 90 / w) as u8, 255]
        }
    };
    let picture = Pixels { w, h, bgra: (0..h).flat_map(|y| (0..w).flat_map(move |x| dot(x, y))).collect() };
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let b = f.CreateBitmap(w, h, &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?;
        let draw = drawing(&picture, |f, p, _| f.CreateWicBitmapRenderTarget(&b, p))?;
        let mut out = Pixels { w, h, bgra: vec![0; (w * h * 4) as usize] };
        let screens = vec![(Area(0, 0, w as i32, h as i32), k)];
        View { picture, screens, windows: vec![window], accent, want, sound: true, at: at(620.0, 400.0), from: drag.then(|| at(300.0, 200.0)), chosen: None, draw: Some(draw) }.paint()?;
        b.CopyPixels(std::ptr::null(), w * 4, &mut out.bgra)?;
        out.bgra.as_chunks_mut::<4>().0.iter_mut().for_each(|q| q[3] = 255);
        Ok(out)
    }
}

static OPEN: AtomicBool = AtomicBool::new(false);
/// Is somebody choosing right now?
pub fn open() -> bool {
    OPEN.load(SeqCst)
}
/// What was taken last, where it is on the desktop.
static LAST: Mutex<Option<Area>> = Mutex::new(None);

/// The same area as last time, as it looks now. `None` if there is none, or no longer a screen there.
pub fn again() -> Option<Pixels> {
    let last = (*LAST.lock().unwrap())?;
    (!open() && last.within(desk(&util::monitors())) == Some(last)).then(|| freeze(last)).flatten()
}
/// All of one screen.
pub fn screen(id: isize) -> Option<Area> {
    util::monitors().iter().find(|m| m.id == id).map(|m| Area(m.x, m.y, m.x + m.w, m.y + m.h))
}
/// This part of the desktop, as it looks now.
pub fn take(a: Area) -> Option<Pixels> {
    *LAST.lock().unwrap() = Some(a);
    freeze(a)
}
/// All screens together.
fn desk(all: &[util::Monitor]) -> Area {
    let edge = |f: fn(&util::Monitor) -> i32| all.iter().map(f);
    Area(edge(|m| m.x).min().unwrap_or(0), edge(|m| m.y).min().unwrap_or(0), edge(|m| m.x + m.w).max().unwrap_or(0), edge(|m| m.y + m.h).max().unwrap_or(0))
}
/// What was chosen; `None` if nothing was. Blocks until then, so call it on a thread of its own.
pub fn choose(accent: Color, want: Want, sound: bool) -> Result<Option<Chosen>> {
    if OPEN.swap(true, SeqCst) {
        return Ok(None);
    }
    let r = show(accent, want, sound);
    VIEW.set(None);
    OPEN.store(false, SeqCst);
    r
}
fn show(accent: Color, want: Want, sound: bool) -> Result<Option<Chosen>> {
    let all = util::monitors();
    let desk = desk(&all);
    let origin = (desk.0, desk.1);
    let here = |l: i32, t: i32, r: i32, b: i32| Area(l - origin.0, t - origin.1, r - origin.0, b - origin.1);
    let windows = wins::frames().into_iter().map(|(l, t, r, b)| here(l, t, r, b)).collect();
    let picture = freeze(desk).ok_or(Error::from(E_FAIL))?;
    let at = util::cursor();
    let before = wins::foreground();
    unsafe {
        let hi = GetModuleHandleW(None)?;
        let class = w!("LeisteSnip");
        // Once it is there, this does nothing.
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi.into(), lpszClassName: class, hCursor: LoadCursorW(None, IDC_CROSS)?, ..Default::default() });
        let (w, h) = desk.size();
        let window = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, class, &HSTRING::from(tr("Screenshot")), WS_POPUP, desk.0, desk.1, w, h, None, None, Some(hi.into()), None)?;
        let hidden = |on: bool| {
            let on = BOOL(on as i32);
            let _ = DwmSetWindowAttribute(window, DWMWA_CLOAK, &on as *const _ as _, 4);
        };
        let draw =
            drawing(&picture, |f, p, size| f.CreateHwndRenderTarget(p, &D2D1_HWND_RENDER_TARGET_PROPERTIES { hwnd: window, pixelSize: size, presentOptions: D2D1_PRESENT_OPTIONS_NONE })?.cast());
        let ready = draw.and_then(|d| {
            let screens = all.iter().map(|m| (here(m.x, m.y, m.x + m.w, m.y + m.h), m.scale)).collect();
            VIEW.set(Some(View { picture, screens, windows, accent, want, sound, at: (at.0 - origin.0, at.1 - origin.1), from: None, chosen: None, draw: Some(d) }));
            // Shown only once it has something to show, or it would flash.
            hidden(true);
            let _ = ShowWindow(window, SW_SHOWNA);
            with(|v| v.paint()).unwrap_or(Ok(()))
        });
        if ready.is_ok() {
            hidden(false);
            util::foreground(window);
            let _ = SetFocus(Some(window));
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                DispatchMessageW(&m);
            }
        }
        let v = VIEW.take();
        let _ = DestroyWindow(window);
        ready?;
        if before != 0 && wins::exists(before) {
            util::foreground(util::hwnd(before));
        }
        Ok(v.and_then(|v| {
            let a = v.chosen?;
            let at = Area(a.0 + origin.0, a.1 + origin.1, a.2 + origin.0, a.3 + origin.1);
            *LAST.lock().unwrap() = Some(at);
            Some(Chosen { picture: cut(&v.picture, a), at, want: v.want, sound: v.sound })
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_a_drag_takes() {
        // Backwards is the same as forwards, and both corners are in it.
        assert_eq!(Area::between((9, 7), (2, 3)), Area(2, 3, 10, 8));
        assert_eq!(Area::between((2, 3), (9, 7)), Area(2, 3, 10, 8));
        // A window that hangs over the edge is cut there, and one elsewhere is not on the picture.
        let screen = Area(0, 0, 10, 10);
        assert_eq!(Area(-8, 5, 4, 20).within(screen), Some(Area(0, 5, 4, 10)));
        assert_eq!(Area(10, 0, 20, 10).within(screen), None);
    }
    #[test]
    fn a_click_takes_the_window_in_front() {
        let picture = Pixels { w: 100, h: 100, bgra: vec![] };
        let mut v = View {
            picture,
            screens: vec![],
            windows: vec![Area(10, 10, 50, 50), Area(0, 0, 100, 100)],
            accent: smooth_core::color::rgb(0),
            want: Want::Picture,
            sound: false,
            at: (20, 20),
            from: Some((22, 21)),
            chosen: None,
            draw: None,
        };
        assert_eq!(v.aim(), Some(Area(10, 10, 50, 50)));
        v.at = (60, 20);
        assert_eq!(v.aim(), Some(Area(22, 20, 61, 22)), "a drag is not a click");
        v.from = None;
        assert_eq!(v.aim(), Some(Area(0, 0, 100, 100)));
    }
    /// Needs a screen.
    #[test]
    #[ignore]
    fn the_same_area_again() {
        *LAST.lock().unwrap() = Some(Area(10, 10, 60, 40));
        let p = again().unwrap();
        assert_eq!((p.w, p.h, p.bgra.len()), (50, 30, 6000));
        *LAST.lock().unwrap() = Some(Area(1_000_000, 0, 1_000_010, 10));
        assert!(again().is_none(), "that screen is gone");
    }
    #[test]
    fn cutting() {
        let bgra = (0..12u8).flat_map(|i| [i; 4]).collect();
        let p = cut(&Pixels { w: 4, h: 3, bgra }, Area(1, 1, 3, 3));
        assert_eq!((p.w, p.h, p.bgra.iter().step_by(4).copied().collect::<Vec<_>>()), (2, 2, vec![5, 6, 9, 10]));
    }
}
