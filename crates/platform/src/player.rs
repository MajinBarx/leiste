//! Videos and music, played by what Windows brings along (`MediaPlayer`, which is Media Foundation underneath). It tells the rest of
//! Windows what is on by itself, so the keys of a keyboard work and the notch shows it.
use crate::image::Pixels;
use crate::Post;
use smooth_core::play::Kind;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::Arc;
use windows::core::*;
use windows::Foundation::{Size, TimeSpan, TypedEventHandler};
use windows::Media::Core::{MediaDecoderStatus, MediaSource};
use windows::Media::MediaPlaybackType;
use windows::Media::Playback::*;
use windows::Storage::FileProperties::{ThumbnailMode, ThumbnailOptions, ThumbnailType};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{IRandomAccessStreamReference, RandomAccessStreamReference};
use windows::Win32::Foundation::E_FAIL;
use windows::UI::Composition::{Compositor, ICompositionSurface};

/// What happened, and to which file: the number that was given with it.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// Its size, or nothing if there is only sound.
    Opened(isize, Option<(f32, f32)>),
    Ended(isize),
    Failed(isize),
    /// Play and pause.
    Changed,
    /// Keys of the keyboard, or the notch.
    Next,
    Previous,
}

/// A file that is ready to be played.
pub struct Film {
    item: MediaPlaybackItem,
    pub title: String,
    pub artist: String,
    pub cover: Option<Pixels>,
}
/// Opens the file, so not for the thread of a window.
pub fn film(path: &str, kind: Kind) -> Result<Film> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.join()?;
    let item = MediaPlaybackItem::Create(&MediaSource::CreateFromStorageFile(&file)?)?;
    let name = || crate::util::file_stem(path);
    let (title, artist) = match kind {
        Kind::Sound => file.Properties().and_then(|p| p.GetMusicPropertiesAsync()).and_then(|p| p.join()).and_then(|p| Ok((p.Title()?.to_string(), p.Artist()?.to_string()))).unwrap_or_default(),
        _ => Default::default(),
    };
    let title = if title.trim().is_empty() { name() } else { title };
    // Without a picture of its own there is only the icon of a program.
    let mode = if kind == Kind::Sound { ThumbnailMode::MusicView } else { ThumbnailMode::VideosView };
    let thumb = file.GetThumbnailAsync(mode, 512, ThumbnailOptions::None).and_then(|t| t.join()).ok().filter(|t| t.Type().is_ok_and(|t| t == ThumbnailType::Image));
    let thumb = thumb.and_then(|t| RandomAccessStreamReference::CreateFromStream(&t).ok());
    let show = item.GetDisplayProperties()?;
    if kind == Kind::Sound {
        show.SetType(MediaPlaybackType::Music)?;
        show.MusicProperties()?.SetTitle(&HSTRING::from(&title))?;
        show.MusicProperties()?.SetArtist(&HSTRING::from(&artist))?;
    } else {
        show.SetType(MediaPlaybackType::Video)?;
        show.VideoProperties()?.SetTitle(&HSTRING::from(&title))?;
    }
    if let Some(t) = &thumb {
        show.SetThumbnail(t)?;
    }
    item.ApplyDisplayProperties(&show)?;
    let cover = thumb.filter(|_| kind == Kind::Sound).and_then(|t| crate::media::cover(&t.cast::<IRandomAccessStreamReference>().ok()?));
    Ok(Film { item, title, artist, cover })
}

pub struct Player {
    it: MediaPlayer,
    /// Which file it is on.
    on: Arc<AtomicIsize>,
}
impl Player {
    /// `seen`: whether the rest of Windows is told what is on.
    pub fn new(say: Post<Said>, seen: bool) -> Result<Player> {
        let it = MediaPlayer::new()?;
        let on = Arc::new(AtomicIsize::new(0));
        it.SetAutoPlay(false)?;
        let (s, n) = (say.clone(), on.clone());
        it.MediaOpened(&TypedEventHandler::new(move |p: Ref<MediaPlayer>, _| {
            s(Said::Opened(n.load(Relaxed), p.as_ref().and_then(size)));
            Ok(())
        }))?;
        let (s, n) = (say.clone(), on.clone());
        it.MediaEnded(&TypedEventHandler::new(move |_, _| {
            s(Said::Ended(n.load(Relaxed)));
            Ok(())
        }))?;
        let (s, n) = (say.clone(), on.clone());
        it.MediaFailed(&TypedEventHandler::new(move |_, _| {
            s(Said::Failed(n.load(Relaxed)));
            Ok(())
        }))?;
        let s = say.clone();
        it.PlaybackSession()?.PlaybackStateChanged(&TypedEventHandler::new(move |_, _| {
            s(Said::Changed);
            Ok(())
        }))?;
        let c = it.CommandManager()?;
        c.SetIsEnabled(seen)?;
        for b in [c.NextBehavior()?, c.PreviousBehavior()?] {
            b.SetEnablingRule(MediaCommandEnablingRule::Always)?;
        }
        let s = say.clone();
        c.NextReceived(&TypedEventHandler::new(move |_, _| {
            s(Said::Next);
            Ok(())
        }))?;
        c.PreviousReceived(&TypedEventHandler::new(move |_, _| {
            say(Said::Previous);
            Ok(())
        }))?;
        Ok(Player { it, on })
    }
    /// Where the pictures appear. It stays the same for every file.
    pub fn surface(&self, c: &Compositor) -> Result<ICompositionSurface> {
        self.it.GetSurface(c)?.CompositionSurface()
    }
    /// How large they are shown, in pixels.
    pub fn resize(&self, w: f32, h: f32) {
        let _ = self.it.SetSurfaceSize(Size { Width: w.max(1.0), Height: h.max(1.0) });
    }
    pub fn load(&self, f: &Film, number: isize) -> Result<()> {
        self.on.store(number, Relaxed);
        self.it.SetSource(&f.item)
    }
    /// Silence, and the file is free again.
    pub fn unload(&self) {
        self.on.store(-1, Relaxed);
        let _ = self.it.SetSource(None);
    }
    pub fn play(&self, on: bool) {
        let _ = if on { self.it.Play() } else { self.it.Pause() };
    }
    pub fn playing(&self) -> bool {
        self.it.PlaybackSession().and_then(|s| s.PlaybackState()).is_ok_and(|s| matches!(s, MediaPlaybackState::Playing | MediaPlaybackState::Buffering | MediaPlaybackState::Opening))
    }
    /// Where it is and how long it takes, in seconds.
    pub fn time(&self) -> (f64, f64) {
        let s = self.it.PlaybackSession();
        let of = |t: Result<TimeSpan>| t.map_or(0.0, |t| t.Duration as f64 / TICKS);
        s.map_or((0.0, 0.0), |s| (of(s.Position()), of(s.NaturalDuration())))
    }
    pub fn seek(&self, to: f64) {
        let to = TimeSpan { Duration: (to.clamp(0.0, self.time().1) * TICKS) as i64 };
        let _ = self.it.PlaybackSession().and_then(|s| s.SetPosition(to));
    }
    pub fn loud(&self, volume: f32, muted: bool) {
        let _ = self.it.SetVolume(volume.clamp(0.0, 1.0) as f64);
        let _ = self.it.SetIsMuted(muted);
    }
    /// It begins again at 1 with every file.
    pub fn speed(&self, by: f32) {
        let _ = self.it.PlaybackSession().and_then(|s| s.SetPlaybackRate(by as f64));
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.it.Close();
    }
}
const TICKS: f64 = 1e7;

/// A video whose pictures Windows cannot read still has its sound. Then this is nothing, too.
fn size(p: &MediaPlayer) -> Option<(f32, f32)> {
    let seen = || -> Result<bool> {
        let tracks = p.Source()?.cast::<MediaPlaybackItem>()?.VideoTracks()?;
        if tracks.Size()? == 0 {
            return Err(E_FAIL.into());
        }
        let s = tracks.GetAt(0)?.SupportInfo()?.DecoderStatus()?;
        Ok(matches!(s, MediaDecoderStatus::FullySupported | MediaDecoderStatus::Degraded))
    };
    let s = p.PlaybackSession().ok()?;
    let (w, h) = (s.NaturalVideoWidth().ok()?, s.NaturalVideoHeight().ok()?);
    (w > 0 && h > 0 && seen().unwrap_or(false)).then_some((w as f32, h as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager as Manager;

    /// Needs a song with a title in `SONG`. Nothing is heard, but it is in the notch for a moment.
    #[test]
    #[ignore]
    fn windows_knows_what_is_on() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let p = Player::new(Arc::new(move |s| _ = tx.lock().unwrap().send(s)), true).unwrap();
        p.loud(0.0, true);
        let f = film(&std::env::var("SONG").unwrap(), Kind::Sound).unwrap();
        p.load(&f, 7).unwrap();
        let heard = |what: Said| while rx.recv_timeout(Duration::from_secs(5)).unwrap() != what {};
        heard(Said::Opened(7, None));
        p.play(true);
        let since = Instant::now();
        let s = loop {
            assert!(since.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(50));
            let all = Manager::RequestAsync().unwrap().join().unwrap().GetSessions().unwrap();
            let mine = all.into_iter().find(|s| s.TryGetMediaPropertiesAsync().and_then(|m| m.join()).and_then(|m| m.Title()).is_ok_and(|t| t == f.title.as_str()));
            if let Some(s) = mine.filter(|_| p.playing()) {
                break s;
            }
        };
        println!("{:?}", s.SourceAppUserModelId());
        let c = s.GetPlaybackInfo().unwrap().Controls().unwrap();
        assert!(c.IsNextEnabled().unwrap() && c.IsPreviousEnabled().unwrap() && c.IsPauseEnabled().unwrap());
        assert!(s.TrySkipNextAsync().unwrap().join().unwrap());
        heard(Said::Next);
        assert!(s.TryPauseAsync().unwrap().join().unwrap());
        while p.playing() {
            assert!(since.elapsed() < Duration::from_secs(8));
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
