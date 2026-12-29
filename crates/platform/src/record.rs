//! Films a part of a screen into an MP4 file, with what the computer plays. Windows does the work: the compositor hands
//! over the pictures, and Media Foundation encodes them, on the graphics card where it can. Nothing leaves the computer.
use crate::audio::enumerator;
use crate::util::{hwnd, monitors, take, Monitor};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

/// Time is counted in these: 100 ns.
const SECOND: u64 = 10_000_000;
/// shortcut: always 30 pictures a second, make it a choice when somebody films games.
const FPS: u64 = 30;
/// Encoders do not take less than this, or more.
const LEAST: i32 = 160;
const MOST: i32 = 4096;
const RATE: u64 = 48_000;

static ON: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(false);

pub fn on() -> bool {
    ON.load(SeqCst)
}
pub fn stop() {
    STOP.store(true, SeqCst);
}
/// Stop, and wait until the file is complete: without its end it cannot be played.
pub fn finish(wait: Duration) {
    stop();
    let since = Instant::now();
    while on() && since.elapsed() < wait {
        std::thread::sleep(Duration::from_millis(20));
    }
}
/// Some editions of Windows come without Media Foundation. It is loaded late (see `build.rs`), so ask before using it.
pub fn possible() -> bool {
    [w!("mfplat.dll"), w!("mfreadwrite.dll")].into_iter().all(|d| unsafe { LoadLibraryExW(d, None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok())
}

/// Film this part of the desktop (left, top, right, bottom) until `stop` is called. `false`: it ended before that, but
/// what there is has been saved.
pub fn record(area: (i32, i32, i32, i32), path: &Path, sound: bool, begun: impl FnOnce()) -> Result<bool> {
    if ON.swap(true, SeqCst) {
        return Err(E_ACCESSDENIED.into());
    }
    struct Off;
    impl Drop for Off {
        fn drop(&mut self) {
            ON.store(false, SeqCst);
        }
    }
    let _off = Off;
    STOP.store(false, SeqCst);
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE)?;
        let r = film(area, path, sound, MOST, begun);
        let _ = MFShutdown();
        if r.is_err() {
            // It has no end, so nothing can play it.
            let _ = std::fs::remove_file(path);
        }
        r
    }
}

/// The screen that shows most of the area, and where it is on it: x, y, width, height. Even numbers, as videos want them.
fn place(a: (i32, i32, i32, i32), all: &[Monitor]) -> Option<(&Monitor, [i32; 4])> {
    let shared = |m: &Monitor| {
        let (l, t, r, b) = (a.0.max(m.x), a.1.max(m.y), a.2.min(m.x + m.w), a.3.min(m.y + m.h));
        (r > l && b > t).then_some((l - m.x, t - m.y, r - l, b - t))
    };
    let (m, (x, y, w, h)) = all.iter().filter_map(|m| Some((m, shared(m)?))).max_by_key(|(_, s)| s.2 as i64 * s.3 as i64)?;
    let size = |v: i32, most: i32| v.max(LEAST).min(most) & !1;
    let (w, h) = (size(w, m.w), size(h, m.h));
    Some((m, [x.min(m.w - w), y.min(m.h - h), w, h]))
}
/// The size of the video: smaller than the area only if that is too big for the encoder.
fn fit(w: i32, h: i32, most: i32) -> (u32, u32) {
    let k = (most as f64 / w.max(h) as f64).min(1.0);
    let f = |v: i32| (v as f64 * k) as u32 & !1;
    (f(w), f(h))
}

fn now() -> u64 {
    let (mut t, mut f) = (0, 1);
    unsafe {
        let _ = QueryPerformanceCounter(&mut t);
        let _ = QueryPerformanceFrequency(&mut f);
    }
    (t as u128 * SECOND as u128 / f as u128) as u64
}
fn pair(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}

unsafe fn device() -> Result<ID3D11Device> {
    let video = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    let mut last = Error::empty();
    for (kind, flags) in [(D3D_DRIVER_TYPE_HARDWARE, video), (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT)] {
        let mut d = None;
        match D3D11CreateDevice(None, kind, HMODULE::default(), flags, None, D3D11_SDK_VERSION, Some(&mut d), None, None) {
            Ok(()) => return d.ok_or(E_FAIL.into()),
            Err(e) => last = e,
        }
    }
    Err(last)
}

unsafe fn film(area: (i32, i32, i32, i32), path: &Path, sound: bool, most: i32, begun: impl FnOnce()) -> Result<bool> {
    let all = monitors();
    let (m, [x, y, w, h]) = place(area, &all).ok_or(E_INVALIDARG)?;
    let d3d = device()?;
    // The encoder uses it from threads of its own.
    let _ = d3d.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
    let gpu = d3d.GetImmediateContext()?;
    let out = Out::new(&d3d, path, (w as u32, h as u32), fit(w, h, most), sound)?;

    let item: GraphicsCaptureItem = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(HMONITOR(hwnd(m.id).0))?;
    let size = item.Size()?;
    let shared: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&d3d.cast::<IDXGIDevice>()?)?.cast()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&shared, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, size)?;
    let session = pool.CreateCaptureSession(&item)?;
    // Not every Windows can do without the yellow border.
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture()?;

    // A new texture for each new picture, because the encoder keeps them for a while.
    let shape = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        ..Default::default()
    };
    let part = D3D11_BOX { left: x as u32, top: y as u32, front: 0, right: (x + w) as u32, bottom: (y + h) as u32, back: 1 };
    let newest = |picture: &mut Option<ID3D11Texture2D>| -> Result<()> {
        let mut frame = None;
        while let Ok(f) = pool.TryGetNextFrame() {
            frame = Some(f);
        }
        let Some(f) = frame else { return Ok(()) };
        if f.ContentSize()? != size {
            // The screen has another resolution now.
            return Err(E_ABORT.into());
        }
        let from: ID3D11Texture2D = f.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
        let mut to = None;
        d3d.CreateTexture2D(&shape, None, Some(&mut to))?;
        let to = to.ok_or(E_FAIL)?;
        gpu.CopySubresourceRegion(&to, 0, 0, 0, 0, &from, 0, Some(&part));
        *picture = Some(to);
        Ok(())
    };

    let mut picture = None;
    let since = Instant::now();
    while picture.is_none() {
        if since.elapsed() > Duration::from_secs(3) {
            return Err(E_FAIL.into());
        }
        std::thread::sleep(Duration::from_millis(5));
        newest(&mut picture)?;
    }
    let start = now();
    let mut ears = sound.then(|| Ears { ear: None, looked: None, written: 0 });
    begun();

    let mut next = 0;
    let mut step = || -> Result<()> {
        newest(&mut picture)?;
        let n = (now() - start) * FPS / SECOND;
        // If the encoder cannot keep up, a picture less is better than a full memory.
        if n >= next && !out.behind() {
            out.picture(picture.as_ref().unwrap(), n)?;
            next = n + 1;
        }
        match &mut ears {
            Some(e) => e.hear(&out, start),
            None => Ok(()),
        }
    };
    let mut whole = true;
    while !STOP.load(SeqCst) {
        if step().is_err() {
            whole = false;
            break;
        }
        let due = start + (((now() - start) * FPS / SECOND) + 1) * SECOND / FPS;
        std::thread::sleep(Duration::from_nanos(due.saturating_sub(now()) * 100));
    }
    let _ = session.Close();
    let _ = pool.Close();
    out.writer.Finalize()?;
    Ok(whole)
}

/// The file.
struct Out {
    writer: IMFSinkWriter,
    video: u32,
    audio: u32,
    // Lives as long as the writer.
    _devices: IMFDXGIDeviceManager,
}
impl Out {
    unsafe fn new(d3d: &ID3D11Device, path: &Path, from: (u32, u32), to: (u32, u32), sound: bool) -> Result<Out> {
        let (mut token, mut devices) = (0, None);
        MFCreateDXGIDeviceManager(&mut token, &mut devices)?;
        let devices = devices.ok_or(E_FAIL)?;
        devices.ResetDevice(d3d, token)?;
        let mut a = None;
        MFCreateAttributes(&mut a, 4)?;
        let a = a.ok_or(E_FAIL)?;
        a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        a.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &devices)?;
        // It would wait for sound while the pictures are ahead, and both come from the same thread.
        a.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1)?;
        let writer = MFCreateSinkWriterFromURL(&HSTRING::from(path), None, &a)?;

        let picture = |kind: &GUID, (w, h): (u32, u32)| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, kind)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(w, h))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(FPS as u32, 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            Ok(t)
        };
        let t = picture(&MFVideoFormat_H264, to)?;
        // Enough for small letters to stay readable.
        t.SetUINT32(&MF_MT_AVG_BITRATE, (to.0 as u64 * to.1 as u64 * FPS / 8).clamp(2_000_000, 40_000_000) as u32)?;
        t.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
        // What every player takes for granted in a video of this kind.
        t.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        let video = writer.AddStream(&t)?;
        writer.SetInputMediaType(video, &picture(&MFVideoFormat_ARGB32, from)?, None)?;

        let mut audio = 0;
        if sound {
            let wave = |kind: &GUID, bytes: u32| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, kind)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE as u32)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes)?;
                Ok(t)
            };
            audio = writer.AddStream(&wave(&MFAudioFormat_AAC, 24_000)?)?;
            let t = wave(&MFAudioFormat_PCM, RATE as u32 * 4)?;
            t.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            writer.SetInputMediaType(audio, &t, None)?;
        }
        writer.BeginWriting()?;
        Ok(Out { writer, video, audio, _devices: devices })
    }
    unsafe fn behind(&self) -> bool {
        let mut s = MF_SINK_WRITER_STATISTICS { cb: size_of::<MF_SINK_WRITER_STATISTICS>() as u32, ..Default::default() };
        self.writer.GetStatistics(self.video, &mut s).is_ok() && s.qwNumSamplesReceived.saturating_sub(s.qwNumSamplesEncoded) > FPS
    }
    unsafe fn put(&self, stream: u32, b: &IMFMediaBuffer, at: u64, long: u64) -> Result<()> {
        let s = MFCreateSample()?;
        s.AddBuffer(b)?;
        s.SetSampleTime(at as i64)?;
        s.SetSampleDuration(long as i64)?;
        self.writer.WriteSample(stream, &s)
    }
    unsafe fn picture(&self, t: &ID3D11Texture2D, n: u64) -> Result<()> {
        let b = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, t, 0, false)?;
        b.SetCurrentLength(b.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
        self.put(self.video, &b, n * SECOND / FPS, SECOND / FPS)
    }
    unsafe fn sound(&self, s: &[u8], from: u64) -> Result<()> {
        let b = MFCreateMemoryBuffer(s.len() as u32)?;
        let mut p = std::ptr::null_mut();
        b.Lock(&mut p, None, None)?;
        std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
        b.Unlock()?;
        b.SetCurrentLength(s.len() as u32)?;
        self.put(self.audio, &b, from * SECOND / RATE, s.len() as u64 / 4 * SECOND / RATE)
    }
}

/// How much silence belongs before a sound of moment `at`, when there is sound up to `written`. `None`: the sound is
/// late, because the clocks differ or the output has changed, and is left out.
fn silence(written: u64, at: u64) -> Option<u64> {
    // A few milliseconds are only the clock being read at another moment; filling them would crackle.
    const CLOSE: u64 = RATE / 50;
    match at.checked_sub(written) {
        Some(gap) => Some(if gap > CLOSE { gap } else { 0 }),
        None => (written - at < CLOSE * 5).then_some(0),
    }
}

/// An output, listened to.
struct Ear {
    device: String,
    client: IAudioClient,
    sound: IAudioCaptureClient,
}
impl Ear {
    unsafe fn new(d: &IMMDevice) -> Result<Ear> {
        let client: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
        let f = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * 4, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
        let how = AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, how, SECOND as i64, 0, &f, None)?;
        let sound = client.GetService()?;
        client.Start()?;
        Ok(Ear { device: take(d.GetId()?), client, sound })
    }
}
impl Drop for Ear {
    fn drop(&mut self) {
        let _ = unsafe { self.client.Stop() };
    }
}

struct Ears {
    ear: Option<Ear>,
    looked: Option<Instant>,
    /// Samples in the file so far.
    written: u64,
}
impl Ears {
    /// Whatever has been played since last time. Windows says nothing while nothing plays, and that is silence.
    unsafe fn hear(&mut self, out: &Out, start: u64) -> Result<()> {
        if self.looked.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.looked = Some(Instant::now());
            // Headphones may come or go. Without any output the video goes on in silence.
            let usual = enumerator().and_then(|e| e.GetDefaultAudioEndpoint(eRender, eMultimedia)).ok();
            let id = usual.as_ref().and_then(|d| d.GetId().ok()).map(take).unwrap_or_default();
            if self.ear.as_ref().is_none_or(|e| e.device != id) {
                self.ear = usual.and_then(|d| Ear::new(&d).ok());
            }
        }
        let mut b: Vec<u8> = vec![];
        let have = |b: &Vec<u8>| self.written + b.len() as u64 / 4;
        if let Some(e) = &self.ear {
            let mut read = || -> Result<()> {
                while e.sound.GetNextPacketSize()? > 0 {
                    let (mut p, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                    e.sound.GetBuffer(&mut p, &mut n, &mut flags, None, Some(&mut at))?;
                    let bytes = n as usize * 4;
                    // What was played before the first picture does not belong to it.
                    let moment = at.checked_sub(start).map(|t| t * RATE / SECOND);
                    if let Some(gap) = moment.and_then(|m| silence(have(&b), m)) {
                        b.resize(b.len() + gap as usize * 4, 0);
                        if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || p.is_null() {
                            b.resize(b.len() + bytes, 0);
                        } else {
                            b.extend_from_slice(std::slice::from_raw_parts(p, bytes));
                        }
                    }
                    e.sound.ReleaseBuffer(n)?;
                }
                Ok(())
            };
            if read().is_err() {
                self.ear = None;
            }
        }
        // Not up to this moment, because a sound from a moment ago may still come.
        let quiet = ((now() - start) * RATE / SECOND).saturating_sub(have(&b));
        if quiet > RATE / 2 {
            b.resize(b.len() + (quiet - RATE / 4) as usize * 4, 0);
        }
        if !b.is_empty() {
            out.sound(&b, self.written)?;
            self.written += b.len() as u64 / 4;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(x: i32, w: i32, h: i32) -> Monitor {
        Monitor { id: x as isize, name: String::new(), x, y: 0, w, h, scale: 1.0, primary: x == 0 }
    }
    #[test]
    fn where_it_films() {
        let all = [screen(0, 2560, 1440), screen(2560, 1920, 1080)];
        let at = |a| place(a, &all).map(|(m, r)| (m.id, r));
        assert_eq!(at((10, 20, 811, 621)), Some((0, [10, 20, 800, 600])), "even numbers");
        assert_eq!(at((2500, 0, 3560, 1000)), Some((2560, [0, 0, 1000, 1000])), "the screen with most of it");
        assert_eq!(at((2550, 1430, 2560, 1440)), Some((0, [2400, 1280, 160, 160])), "a tiny one grows, but stays on the screen");
        assert_eq!(at((0, 2000, 10, 2010)), None);
        assert_eq!((fit(2560, 1440, MOST), fit(5120, 1440, MOST)), ((2560, 1440), (4096, 1152)));
    }
    #[test]
    fn silence_where_nothing_played() {
        assert_eq!(silence(48_000, 48_100), Some(0), "only the clock");
        assert_eq!(silence(48_000, 96_000), Some(48_000));
        assert_eq!(silence(48_000, 47_900), Some(0));
        assert_eq!(silence(48_000, 24_000), None, "too late");
    }
    /// Needs a screen and an encoder. `FILM`: the file, `AREA`: left,top,right,bottom.
    #[test]
    #[ignore]
    fn films() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let var = |n: &str, or: &str| std::env::var(n).unwrap_or(or.into());
        let a: Vec<i32> = var("AREA", "0,0,1280,720").split(',').map(|n| n.parse().unwrap()).collect();
        let (area, path) = ((a[0], a[1], a[2], a[3]), std::path::PathBuf::from(var("FILM", "film.mp4")));
        let secs = var("SECS", "5").parse().unwrap();
        assert!(possible());
        let whole = if let Ok(most) = var("MOST", "").parse() {
            unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
                film(area, &path, true, most, move || drop(std::thread::spawn(move || (std::thread::sleep(Duration::from_secs(secs)), stop()))))
            }
        } else {
            record(area, &path, var("SOUND", "1") == "1", move || drop(std::thread::spawn(move || (std::thread::sleep(Duration::from_secs(secs)), stop()))))
        };
        assert!(whole.unwrap());
        assert!(!on() && path.metadata().unwrap().len() > 1000);
    }
}
