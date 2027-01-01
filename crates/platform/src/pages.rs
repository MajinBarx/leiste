//! Pages on the web, shown by WebView2. That is the engine of Edge; it is part of Windows, and Windows keeps it up to date.
//!
//! A page is drawn into a visual of ours, so glass can lie on it. In return the mouse has to be handed on.
//! Everything that happens is told through one function. It is called in the middle of things, so it must only take notes.
use crate::image::{self, Pixels};
use crate::util::take;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::core::{Result, *};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{IDataObject, IStream, STREAM_SEEK_SET};
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::HCURSOR;
use windows::UI::Composition::ContainerVisual;

pub use smooth_core::web::{Stage, Want};

/// A key with Ctrl, Shift and Alt.
pub type Stroke = (u16, bool, bool, bool);

pub enum Said {
    Url(String),
    Title(String),
    /// The picture of the page, if it has one.
    Icon(Option<Pixels>),
    Loading(bool),
    /// Whether it can go back, and forward.
    Way(bool, bool),
    Sound(bool),
    /// Something in the page wants the whole screen, or no longer.
    Full(bool),
    Cursor,
    /// Another page is wanted; whoever asked for it may want to talk to it.
    Opened(Popup),
    Ask(Ask),
    Load(Download),
    /// One of the keys `mine` said yes to.
    Key(Stroke),
    /// The keyboard leaves the page, by Tab: true if forward.
    Leave(bool),
    /// The page asks to be closed.
    Close,
    /// Its process ended. True if the whole engine did.
    Died(bool),
}
pub type Say = Rc<dyn Fn(Said)>;

fn ok<T: Default>(f: impl FnOnce(*mut T) -> Result<()>) -> Result<T> {
    let mut v = T::default();
    f(&mut v)?;
    Ok(v)
}
fn word(f: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    match f(&mut p) {
        Ok(()) if !p.is_null() => take(p),
        _ => String::new(),
    }
}
fn yes(f: impl FnOnce(*mut BOOL) -> Result<()>) -> bool {
    ok(f).is_ok_and(|b: BOOL| b.as_bool())
}
/// The engine itself, with everything it remembers in one folder.
#[derive(Clone)]
pub struct Engine {
    env: ICoreWebView2Environment,
    private: bool,
}
impl Engine {
    /// `done` comes later, from the loop for messages. A private one forgets everything once its last page is closed.
    pub fn start(dir: &Path, language: &str, private: bool, quiet: bool, done: impl FnOnce(Result<Engine>) + 'static) -> Result<()> {
        unsafe {
            let o = CoreWebView2EnvironmentOptions::default();
            o.set_language(language.into());
            // Every process that uses the folder has to say the same here, private ones too.
            o.set_are_browser_extensions_enabled(true);
            if quiet {
                o.set_additional_browser_arguments("--mute-audio --disable-features=HardwareMediaKeyHandling".into());
            }
            let o: ICoreWebView2EnvironmentOptions = o.into();
            let h = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |r, env| {
                done(r.and_then(|_| env.ok_or(E_FAIL.into())).map(|env| Engine { env, private }));
                Ok(())
            }));
            CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &HSTRING::from(dir.as_os_str()), &o, &h)
        }
    }
    /// A new page for this window, drawn into `visual`. `mine` says which keys the page does not get.
    pub fn page(&self, h: HWND, visual: &ContainerVisual, dark: bool, mine: fn(Stroke) -> bool, say: Say, done: impl FnOnce(Result<Page>) + 'static) -> Result<()> {
        let (me, visual) = (self.clone(), visual.clone());
        unsafe {
            let env: ICoreWebView2Environment10 = self.env.cast()?;
            let o = env.CreateCoreWebView2ControllerOptions()?;
            o.SetIsInPrivateModeEnabled(self.private)?;
            let h = h.0 as isize;
            let made = CreateCoreWebView2CompositionControllerCompletedHandler::create(Box::new(move |r, c| {
                done(r.and_then(|_| c.ok_or(E_FAIL.into())).and_then(|c| me.fit(c, &visual, dark, mine, say)));
                Ok(())
            }));
            env.CreateCoreWebView2CompositionControllerWithOptions(HWND(h as _), &o, &made)
        }
    }
    fn fit(&self, comp: ICoreWebView2CompositionController, visual: &ContainerVisual, dark: bool, mine: fn(Stroke) -> bool, say: Say) -> Result<Page> {
        unsafe {
            comp.SetRootVisualTarget(visual)?;
            let ctl: ICoreWebView2Controller = comp.cast()?;
            let web = ctl.CoreWebView2()?;
            let c3: ICoreWebView2Controller3 = ctl.cast()?;
            // We say how large a point is, in the same step as the size.
            c3.SetShouldDetectMonitorScaleChanges(false)?;
            c3.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            let s = web.Settings()?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetIsWebMessageEnabled(false)?;
            // Windows asks before it keeps a password, and never in a private window.
            s.cast::<ICoreWebView2Settings4>()?.SetIsPasswordAutosaveEnabled(!self.private)?;
            let page = Page { comp, ctl, web, allowed: Default::default(), blocks: Default::default(), blocked: Default::default() };
            page.dark(dark);
            page.listen(mine, say)?;
            page.guard(&self.env)?;
            Ok(page)
        }
    }
}

#[derive(Clone)]
pub struct Extension {
    pub id: String,
    pub name: String,
    pub on: bool,
    it: ICoreWebView2BrowserExtension,
}
impl Extension {
    pub fn enable(&self, on: bool, done: impl FnOnce() + 'static) -> Result<()> {
        let h = BrowserExtensionEnableCompletedHandler::create(Box::new(move |_| {
            done();
            Ok(())
        }));
        unsafe { self.it.Enable(on, &h) }
    }
    pub fn remove(&self, done: impl FnOnce() + 'static) -> Result<()> {
        let h = BrowserExtensionRemoveCompletedHandler::create(Box::new(move |_| {
            done();
            Ok(())
        }));
        unsafe { self.it.Remove(&h) }
    }
}

/// A page somebody asked for from another one.
pub struct Popup {
    pub url: String,
    pub by_hand: bool,
    args: ICoreWebView2NewWindowRequestedEventArgs,
    wait: ICoreWebView2Deferral,
}
impl Popup {
    /// This is the page; it goes there by itself.
    pub fn give(&self, p: &Page) -> Result<()> {
        unsafe { self.args.SetNewWindow(&p.web) }
    }
}
impl Drop for Popup {
    fn drop(&mut self) {
        // Without a page it is refused, and nothing opens elsewhere.
        let _ = unsafe { self.wait.Complete() };
    }
}
/// A page asks for something only the user can give. Dropped without an answer it is a no for now.
pub struct Ask {
    pub url: String,
    pub want: Want,
    args: ICoreWebView2PermissionRequestedEventArgs,
    wait: ICoreWebView2Deferral,
}
impl Ask {
    pub fn answer(self, yes: bool) {
        // Both are remembered for this site, and can be changed where its data is cleared.
        let _ = unsafe { self.args.SetState(if yes { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY }) };
    }
}
impl Drop for Ask {
    fn drop(&mut self) {
        unsafe {
            let mut s = COREWEBVIEW2_PERMISSION_STATE::default();
            if self.args.State(&mut s).is_ok() && s == COREWEBVIEW2_PERMISSION_STATE_DEFAULT {
                if let Ok(a) = self.args.cast::<ICoreWebView2PermissionRequestedEventArgs3>() {
                    let _ = a.SetSavesInProfile(false);
                }
                let _ = self.args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY);
            }
            let _ = self.wait.Complete();
        }
    }
}
#[derive(Clone)]
pub struct Download(ICoreWebView2DownloadOperation);
impl Download {
    pub fn path(&self) -> String {
        word(|p| unsafe { self.0.ResultFilePath(p) })
    }
    /// How much there is, and how much there will be; 0 if nobody knows.
    pub fn bytes(&self) -> (i64, i64) {
        unsafe { (ok(|p| self.0.BytesReceived(p)).unwrap_or(0), ok(|p| self.0.TotalBytesToReceive(p)).unwrap_or(0).max(0)) }
    }
    pub fn stage(&self) -> Stage {
        match ok(|p| unsafe { self.0.State(p) }) {
            Ok(COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS) => Stage::Going,
            Ok(COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED) => Stage::Done,
            _ => Stage::Failed,
        }
    }
    pub fn cancel(&self) {
        let _ = unsafe { self.0.Cancel() };
    }
    /// Call this whenever there is news.
    pub fn listen(&self, news: Rc<dyn Fn()>) -> Result<()> {
        let (a, b, mut t) = (news.clone(), news, 0);
        unsafe {
            self.0.add_BytesReceivedChanged(
                &BytesReceivedChangedEventHandler::create(Box::new(move |_, _| {
                    a();
                    Ok(())
                })),
                &mut t,
            )?;
            self.0.add_StateChanged(
                &StateChangedEventHandler::create(Box::new(move |_, _| {
                    b();
                    Ok(())
                })),
                &mut t,
            )
        }
    }
}

pub struct Page {
    comp: ICoreWebView2CompositionController,
    ctl: ICoreWebView2Controller,
    web: ICoreWebView2,
    /// The address the user went to: it is shown even if it is one of those left out elsewhere.
    allowed: Rc<RefCell<String>>,
    blocks: Rc<Cell<bool>>,
    blocked: Rc<Cell<u32>>,
}
impl Drop for Page {
    fn drop(&mut self) {
        let _ = unsafe { self.ctl.Close() };
    }
}
impl Page {
    #[allow(clippy::too_many_lines)]
    fn listen(&self, mine: fn(Stroke) -> bool, say: Say) -> Result<()> {
        let w = &self.web;
        let mut t = 0i64;
        // The name comes along, or the code given to it would mean another one.
        macro_rules! on {
            ($say:ident, $on:expr, $add:ident, $kind:ident, |$a:pat_param, $b:pat_param| $do:expr) => {{
                let $say = $say.clone();
                $on.$add(
                    &$kind::create(Box::new(move |$a, $b| {
                        $do;
                        Ok(())
                    })),
                    &mut t,
                )?;
            }};
        }
        unsafe {
            on!(say, w, add_SourceChanged, SourceChangedEventHandler, |p, _| if let Some(p) = p {
                say(Said::Url(word(|u| p.Source(u))))
            });
            on!(say, w, add_DocumentTitleChanged, DocumentTitleChangedEventHandler, |p, _| if let Some(p) = p {
                say(Said::Title(word(|u| p.DocumentTitle(u))))
            });
            on!(say, w, add_HistoryChanged, HistoryChangedEventHandler, |p, _| if let Some(p) = p {
                say(Said::Way(yes(|b| p.CanGoBack(b)), yes(|b| p.CanGoForward(b))))
            });
            let (allowed, blocked) = (self.allowed.clone(), self.blocked.clone());
            on!(say, w, add_NavigationStarting, NavigationStartingEventHandler, |_, a| {
                if let Some(a) = a {
                    allowed.replace(word(|u| a.Uri(u)));
                }
                blocked.set(0);
                say(Said::Loading(true))
            });
            on!(say, w, add_NavigationCompleted, NavigationCompletedEventHandler, |_, _| say(Said::Loading(false)));
            on!(say, w, add_ContainsFullScreenElementChanged, ContainsFullScreenElementChangedEventHandler, |p, _| if let Some(p) = p {
                say(Said::Full(yes(|b| p.ContainsFullScreenElement(b))))
            });
            on!(say, w, add_WindowCloseRequested, WindowCloseRequestedEventHandler, |_, _| say(Said::Close));
            on!(say, w, add_ProcessFailed, ProcessFailedEventHandler, |_, a| {
                let kind = a.and_then(|a| ok(|k| a.ProcessFailedKind(k)).ok());
                match kind {
                    Some(COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED) => say(Said::Died(true)),
                    Some(COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED) => say(Said::Died(false)),
                    _ => {}
                }
            });
            on!(say, w, add_NewWindowRequested, NewWindowRequestedEventHandler, |_, a| if let Some(args) = a {
                args.SetHandled(true)?;
                let (url, by_hand, wait) = (word(|u| args.Uri(u)), yes(|b| args.IsUserInitiated(b)), args.GetDeferral()?);
                say(Said::Opened(Popup { url, by_hand, args, wait }))
            });
            on!(say, w, add_PermissionRequested, PermissionRequestedEventHandler, |_, a| if let Some(args) = a {
                let want = match ok(|k| args.PermissionKind(k))? {
                    COREWEBVIEW2_PERMISSION_KIND_CAMERA => Want::Camera,
                    COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Want::Microphone,
                    COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Want::Location,
                    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => Want::Notifications,
                    COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => Want::Clipboard,
                    // For the rest Windows has words of its own.
                    _ => return Ok(()),
                };
                say(Said::Ask(Ask { url: word(|u| args.Uri(u)), want, wait: args.GetDeferral()?, args }))
            });
            on!(say, w.cast::<ICoreWebView2_4>()?, add_DownloadStarting, DownloadStartingEventHandler, |_, a| if let Some(a) = a {
                a.SetHandled(true)?;
                say(Said::Load(Download(a.DownloadOperation()?)))
            });
            on!(say, w.cast::<ICoreWebView2_8>()?, add_IsDocumentPlayingAudioChanged, IsDocumentPlayingAudioChangedEventHandler, |p, _| if let Some(p) =
                p.and_then(|p| p.cast::<ICoreWebView2_8>().ok())
            {
                say(Said::Sound(yes(|b| p.IsDocumentPlayingAudio(b))))
            });
            on!(say, w.cast::<ICoreWebView2_15>()?, add_FaviconChanged, FaviconChangedEventHandler, |p, _| if let Some(p) = p.and_then(|p| p.cast::<ICoreWebView2_15>().ok()) {
                let say = say.clone();
                let got = GetFaviconCompletedHandler::create(Box::new(move |r, s| {
                    say(Said::Icon(r.ok().and(s).and_then(|s| image::decode(&bytes(&s).ok()?, 64).ok())));
                    Ok(())
                }));
                p.GetFavicon(COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG, &got)?
            });
            on!(say, self.comp, add_CursorChanged, CursorChangedEventHandler, |_, _| say(Said::Cursor));
            on!(say, self.ctl, add_MoveFocusRequested, MoveFocusRequestedEventHandler, |_, a| if let Some(a) = a {
                a.SetHandled(true)?;
                say(Said::Leave(ok(|r| a.Reason(r))? != COREWEBVIEW2_MOVE_FOCUS_REASON_PREVIOUS))
            });
            on!(say, self.ctl, add_AcceleratorKeyPressed, AcceleratorKeyPressedEventHandler, |_, a| if let Some(a) = a {
                let down = matches!(ok(|k| a.KeyEventKind(k))?, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN);
                let held = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
                let key = (ok(|k| a.VirtualKey(k))? as u16, held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
                if down && mine(key) {
                    a.SetHandled(true)?;
                    say(Said::Key(key))
                }
            });
        }
        Ok(())
    }
    /// Leave out what comes from hosts that only advertise. The engine only asks us about those.
    fn guard(&self, env: &ICoreWebView2Environment) -> Result<()> {
        unsafe {
            let w: ICoreWebView2_22 = self.web.cast()?;
            for h in smooth_core::web::ADS {
                for form in [format!("*://{h}/*"), format!("*://*.{h}/*")] {
                    w.AddWebResourceRequestedFilterWithRequestSourceKinds(&HSTRING::from(form), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL)?;
                }
            }
            let (env, allowed, blocks, blocked, mut t) = (env.clone(), self.allowed.clone(), self.blocks.clone(), self.blocked.clone(), 0);
            let h = WebResourceRequestedEventHandler::create(Box::new(move |_, a| {
                let Some(a) = a.filter(|_| blocks.get()) else { return Ok(()) };
                let r = a.Request()?;
                let url = word(|u| r.Uri(u));
                if smooth_core::web::is_ad(&url) && *allowed.borrow() != url {
                    a.SetResponse(&env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?)?;
                    blocked.set(blocked.get() + 1);
                }
                Ok(())
            }));
            self.web.add_WebResourceRequested(&h, &mut t)
        }
    }
    pub fn block(&self, on: bool) {
        self.blocks.set(on);
    }
    /// How many requests of this page were left out.
    pub fn blocked(&self) -> u32 {
        self.blocked.get()
    }
    pub fn go(&self, url: &str) -> Result<()> {
        unsafe { self.web.Navigate(&HSTRING::from(url)) }
    }
    /// This runs in every page before its own scripts do; `done` comes once that is certain.
    pub fn before(&self, script: &str, done: impl FnOnce() + 'static) -> Result<()> {
        let h = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |_, _| {
            done();
            Ok(())
        }));
        unsafe { self.web.AddScriptToExecuteOnDocumentCreated(&HSTRING::from(script), &h) }
    }
    pub fn back(&self) {
        let _ = unsafe { self.web.GoBack() };
    }
    pub fn forward(&self) {
        let _ = unsafe { self.web.GoForward() };
    }
    pub fn reload(&self) {
        let _ = unsafe { self.web.Reload() };
    }
    pub fn stop(&self) {
        let _ = unsafe { self.web.Stop() };
    }
    pub fn dark(&self, on: bool) {
        unsafe {
            if let Ok(p) = self.web.cast::<ICoreWebView2_13>().and_then(|w| w.Profile()) {
                let _ = p.SetPreferredColorScheme(if on { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK } else { COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT });
            }
        }
    }
    pub fn mute(&self, on: bool) {
        if let Ok(w) = self.web.cast::<ICoreWebView2_8>() {
            let _ = unsafe { w.SetIsMuted(on) };
        }
    }
    pub fn muted(&self) -> bool {
        self.web.cast::<ICoreWebView2_8>().is_ok_and(|w| yes(|b| unsafe { w.IsMuted(b) }))
    }
    /// In pixels of the window.
    pub fn place(&self, r: RECT, scale: f32) -> Result<()> {
        unsafe {
            self.ctl.cast::<ICoreWebView2Controller3>()?.SetRasterizationScale(scale as f64)?;
            self.ctl.SetBounds(r)
        }
    }
    /// One that is not seen needs less: no frames, and no more memory than it must.
    pub fn show(&self, on: bool) {
        unsafe {
            let _ = self.ctl.SetIsVisible(on);
            if let Ok(w) = self.web.cast::<ICoreWebView2_19>() {
                let _ = w.SetMemoryUsageTargetLevel(if on { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW });
            }
        }
    }
    /// It belongs to another window now, and goes on with what it does.
    pub fn adopt(&self, h: HWND) {
        let _ = unsafe { self.ctl.SetParentWindow(h) };
        self.moved();
    }
    pub fn moved(&self) {
        let _ = unsafe { self.ctl.NotifyParentWindowPositionChanged() };
    }
    /// Give it the keyboard.
    pub fn focus(&self) {
        let _ = unsafe { self.ctl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
    }
    pub fn cursor(&self) -> HCURSOR {
        ok(|c| unsafe { self.comp.Cursor(c) }).unwrap_or_default()
    }
    /// A message of the mouse, at a place in the page.
    pub fn mouse(&self, message: u32, keys: u32, data: u32, at: (i32, i32)) {
        // The numbers are those of the messages.
        let (kind, keys) = (COREWEBVIEW2_MOUSE_EVENT_KIND(message as i32), COREWEBVIEW2_MOUSE_EVENT_VIRTUAL_KEYS(keys as i32));
        let _ = unsafe { self.comp.SendMouseInput(kind, keys, data, POINT { x: at.0, y: at.1 }) };
    }
    /// Run something in the page as if somebody had clicked there.
    fn by_hand(&self, script: &str, done: impl FnOnce(bool) + 'static) -> Result<()> {
        let args = format!(r#"{{"expression":{},"userGesture":true,"awaitPromise":true,"returnByValue":true}}"#, quoted(script));
        let h = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |r, json| {
            done(r.is_ok() && json.replace(' ', "").contains(r#""value":true"#));
            Ok(())
        }));
        unsafe { self.web.CallDevToolsProtocolMethod(w!("Runtime.evaluate"), &HSTRING::from(args), &h) }
    }
    /// The largest video of the page in a small window that stays on top, and back. Says whether there was one.
    // shortcut: a video in a frame of another site is not found, ask the frames too once somebody misses it.
    pub fn small(&self, done: impl FnOnce(bool) + 'static) -> Result<()> {
        self.by_hand(
            "(async()=>{if(document.pictureInPictureElement){await document.exitPictureInPicture();return true}\
             const v=[...document.querySelectorAll('video')].filter(v=>v.readyState>0).sort((a,b)=>b.clientWidth*b.clientHeight-a.clientWidth*a.clientHeight)[0];\
             if(!v)return false;v.disablePictureInPicture=false;await v.requestPictureInPicture();return true})()",
            done,
        )
    }
    pub fn print(&self) {
        if let Ok(w) = self.web.cast::<ICoreWebView2_16>() {
            let _ = unsafe { w.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER) };
        }
    }
    /// Cookies, saved pages, what was allowed: everything but the passwords.
    pub fn clear(&self, done: impl FnOnce(bool) + 'static) -> Result<()> {
        let h = ClearBrowsingDataCompletedHandler::create(Box::new(move |r| {
            done(r.is_ok());
            Ok(())
        }));
        let kinds = COREWEBVIEW2_BROWSING_DATA_KINDS_ALL_SITE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_BROWSING_HISTORY
            | COREWEBVIEW2_BROWSING_DATA_KINDS_DOWNLOAD_HISTORY
            | COREWEBVIEW2_BROWSING_DATA_KINDS_SETTINGS;
        unsafe { self.web.cast::<ICoreWebView2_13>()?.Profile()?.cast::<ICoreWebView2Profile2>()?.ClearBrowsingData(kinds, &h) }
    }
    fn profile(&self) -> Result<ICoreWebView2Profile7> {
        unsafe { self.web.cast::<ICoreWebView2_13>()?.Profile()?.cast() }
    }
    /// Take in an extension that lies unpacked in this folder. It is there again next time.
    pub fn add(&self, dir: &Path, done: impl FnOnce(Result<()>) + 'static) -> Result<()> {
        let h = ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |r, _| {
            done(r);
            Ok(())
        }));
        unsafe { self.profile()?.AddBrowserExtension(&HSTRING::from(dir.as_os_str()), &h) }
    }
    pub fn extensions(&self, done: impl FnOnce(Vec<Extension>) + 'static) -> Result<()> {
        let h = ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(move |_, l| {
            let n = l.as_ref().and_then(|l| ok(|n| unsafe { l.Count(n) }).ok()).unwrap_or(0);
            let one = |i| {
                let e = unsafe { l.as_ref()?.GetValueAtIndex(i) }.ok()?;
                Some(Extension { id: word(|p| unsafe { e.Id(p) }), name: word(|p| unsafe { e.Name(p) }), on: yes(|b| unsafe { e.IsEnabled(b) }), it: e })
            };
            done((0..n).filter_map(one).collect());
            Ok(())
        }));
        unsafe { self.profile()?.GetBrowserExtensions(&h) }
    }
    /// For tests: they leave nothing among what the user has downloaded.
    pub fn downloads_to(&self, dir: &str) {
        if let Ok(p) = self.web.cast::<ICoreWebView2_13>().and_then(|w| unsafe { w.Profile() }) {
            let _ = unsafe { p.SetDefaultDownloadFolderPath(&HSTRING::from(dir)) };
        }
    }
    /// The answer as JSON.
    pub fn run(&self, script: &str, done: impl FnOnce(String) + 'static) -> Result<()> {
        let h = ExecuteScriptCompletedHandler::create(Box::new(move |_, json| {
            done(json);
            Ok(())
        }));
        unsafe { self.web.ExecuteScript(&HSTRING::from(script), &h) }
    }
}
fn quoted(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => o.extend(['\\', c]),
            c if c.is_control() => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}
/// Everything in a stream, as long as it is no larger than an icon can be.
fn bytes(s: &IStream) -> Result<Vec<u8>> {
    let (mut all, mut part) = (vec![], [0u8; 8192]);
    unsafe {
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
        loop {
            let mut n = 0;
            s.Read(part.as_mut_ptr() as _, part.len() as u32, Some(&mut n)).ok()?;
            if n == 0 || all.len() > 4 << 20 {
                return Ok(all);
            }
            all.extend_from_slice(&part[..n as usize]);
        }
    }
}

/// Files and words that are dragged over the window go to the page under them.
pub trait Ground {
    /// The page here, and where in it. In pixels of the window.
    fn page(&self, at: (i32, i32)) -> Option<(Rc<Page>, (i32, i32))>;
}
#[implement(IDropTarget)]
struct Target {
    view: isize,
    ground: Box<dyn Ground>,
    over: RefCell<Option<(Rc<Page>, IDataObject)>>,
}
impl Target_Impl {
    fn at(&self, p: &POINTL) -> Option<(Rc<Page>, POINT)> {
        let mut c = POINT { x: p.x, y: p.y };
        let _ = unsafe { ScreenToClient(HWND(self.view as _), &mut c) };
        self.ground.page((c.x, c.y)).map(|(p, at)| (p, POINT { x: at.0, y: at.1 }))
    }
}
fn drops(p: &Page) -> Result<ICoreWebView2CompositionController3> {
    p.comp.cast()
}
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            let (Some(d), Some((page, at))) = (d.cloned(), self.at(p)) else {
                *effect = DROPEFFECT_NONE;
                return Ok(());
            };
            drops(&page)?.DragEnter(&d, keys.0, at, effect as *mut u32)?;
            self.over.replace(Some((page, d)));
        }
        Ok(())
    }
    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let over = self.over.borrow().clone();
        unsafe {
            match (over, self.at(p)) {
                (Some((page, _)), Some((_, at))) => drops(&page)?.DragOver(keys.0, at, effect as *mut u32),
                _ => {
                    *effect = DROPEFFECT_NONE;
                    Ok(())
                }
            }
        }
    }
    fn DragLeave(&self) -> Result<()> {
        match self.over.take() {
            Some((page, _)) => unsafe { drops(&page)?.DragLeave() },
            None => Ok(()),
        }
    }
    fn Drop(&self, d: Ref<IDataObject>, keys: MODIFIERKEYS_FLAGS, p: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        unsafe {
            match (self.over.take(), d.cloned(), self.at(p)) {
                (Some((page, _)), Some(d), Some((_, at))) => drops(&page)?.Drop(&d, keys.0, at, effect as *mut u32),
                _ => {
                    *effect = DROPEFFECT_NONE;
                    Ok(())
                }
            }
        }
    }
}
pub fn accept(view: HWND, ground: Box<dyn Ground>) -> Result<()> {
    let t: IDropTarget = Target { view: view.0 as isize, ground, over: Default::default() }.into();
    unsafe { RegisterDragDrop(view, &t) }
}
/// The version of the engine, or nothing if Windows has none.
pub fn version() -> Option<String> {
    let v = word(|p| unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), p) });
    (!v.is_empty()).then_some(v)
}
