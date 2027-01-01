//! The connection to Discord on this computer: who is in the call, and the buttons for it.
//!
//! Discord only answers an application the user has made there, and after they have said yes in Discord itself.
use serde_json::{json, Value};
use smooth_core::discord::{form, pack, unpack, Out, Person, Room, Talk, BACK, SCOPES};
use smooth_core::ext::base64;
use smooth_core::store::write_atomic;
use smooth_platform::util::{self, data_dir};
use smooth_platform::{web, Post};
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::PeekNamedPipe;

#[derive(Clone, Debug, PartialEq, Default)]
pub enum Voice {
    /// Not set up.
    #[default]
    Off,
    /// Discord is not running.
    Away,
    /// The user has to say yes first.
    Locked,
    Asking,
    No(String),
    In {
        room: Option<Room>,
        muted: bool,
        deaf: bool,
        me: String,
    },
}
impl Voice {
    pub fn room(&self) -> Option<&Room> {
        if let Voice::In { room, .. } = self {
            room.as_ref()
        } else {
            None
        }
    }
    /// Somebody else in the call. How loud oneself is only the others can say.
    pub fn person(&mut self, id: &str) -> Option<&mut Person> {
        match self {
            Voice::In { room: Some(r), me, .. } if me != id => r.people.iter_mut().find(|p| p.id == id),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// Ask the user in Discord.
    Ask,
    Mute(bool),
    Deafen(bool),
    Leave,
    /// Who, how loud, and whether not at all.
    Person(String, u32, bool),
}
/// News, or why a button did nothing.
pub type Say = std::result::Result<Voice, String>;

/// Where Discord is; tests have one of their own.
struct Place {
    pipe: String,
    buy: fn(&str) -> std::result::Result<String, String>,
    keys: PathBuf,
}
/// Goes on until the sender is gone.
pub fn start(app: String, post: Post<Say>) -> Sender<Cmd> {
    let buy = |f: &str| web::post("https://discord.com/api/oauth2/token", f).map_err(|e| e.message());
    at(Place { pipe: r"\\.\pipe\discord-ipc-".into(), buy, keys: keys() }, app, post)
}
fn keys() -> PathBuf {
    data_dir().join("discord.key")
}
pub fn forget() {
    let _ = std::fs::remove_file(keys());
}
fn at(place: Place, app: String, post: Post<Say>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    util::thread("discord", move || {
        let mut line = Line { place, app, post, last: Voice::Off, asked: false, renewed: false, secret: String::new() };
        while !line.run(&rx) {
            // The next time it starts we are there within seconds.
            // Who has been turned away does not knock all the time.
            let pause = if matches!(line.last, Voice::No(_)) { 60 } else { 4 };
            match rx.recv_timeout(Duration::from_secs(pause)) {
                Ok(c) => line.asked |= c == Cmd::Ask,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    });
    tx
}

struct Line {
    place: Place,
    app: String,
    post: Post<Say>,
    last: Voice,
    /// The user wants to be asked. Discord puts its question in front of everything, so never without that.
    asked: bool,
    /// Once for each connection is enough.
    renewed: bool,
    /// Proves that whoever asked is the one who buys the key.
    secret: String,
}
impl Line {
    fn tell(&mut self, v: Voice) {
        if self.last != v {
            self.last = v.clone();
            (self.post)(Ok(v));
        }
    }
    /// True when nobody listens to us any more.
    fn run(&mut self, rx: &Receiver<Cmd>) -> bool {
        // shortcut: the first Discord that answers. Whoever runs several at once gets one of them.
        let open = |n| File::options().read(true).write(true).open(format!("{}{n}", self.place.pipe)).ok();
        let Some(pipe) = (0..10).find_map(open) else {
            self.tell(Voice::Away);
            return false;
        };
        match self.speak(pipe, rx) {
            Ok(over) => over,
            Err(e) => {
                // What it says itself stays to be read.
                self.tell(if e.kind() == ErrorKind::PermissionDenied { Voice::No(e.to_string()) } else { Voice::Away });
                false
            }
        }
    }
    fn speak(&mut self, mut pipe: File, rx: &Receiver<Cmd>) -> Result<bool> {
        self.renewed = false;
        pipe.write_all(&pack(0, &json!({ "v": 1, "client_id": self.app })))?;
        let (mut talk, mut got, mut inside) = (Talk::default(), vec![], false);
        loop {
            // shortcut: reading would block writing on the same pipe, so it is looked at now and then.
            let pause = if talk.room.is_some() || !inside { 40 } else { 250 };
            match rx.recv_timeout(Duration::from_millis(pause)) {
                Ok(c) => {
                    let v = match c {
                        Cmd::Ask if inside => continue,
                        Cmd::Ask => {
                            self.asked = true;
                            self.question(&mut talk)
                        }
                        Cmd::Mute(on) => talk.say("SET_VOICE_SETTINGS", json!({ "mute": on })),
                        Cmd::Deafen(on) => talk.say("SET_VOICE_SETTINGS", json!({ "deaf": on })),
                        Cmd::Person(id, volume, hushed) => talk.hear_them(&id, volume, hushed),
                        Cmd::Leave => talk.say("SELECT_VOICE_CHANNEL", json!({ "channel_id": null })),
                    };
                    pipe.write_all(&pack(1, &v))?;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(true),
            }
            let mut there = 0u32;
            unsafe { PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut there), None) }.map_err(Error::other)?;
            if there > 0 {
                let was = got.len();
                got.resize(was + there as usize, 0);
                pipe.read_exact(&mut got[was..])?;
            }
            while let Some((kind, v)) = unpack(&mut got).map_err(Error::other)? {
                match kind {
                    1 => {
                        for o in talk.hear(&v) {
                            if let Some(v) = self.answer(&mut talk, o, &mut inside) {
                                pipe.write_all(&pack(1, &v))?;
                            }
                        }
                    }
                    2 => return Err(Error::new(ErrorKind::PermissionDenied, v["message"].as_str().unwrap_or("Discord").to_string())),
                    3 => pipe.write_all(&pack(4, &v))?,
                    _ => {}
                }
            }
            if inside {
                self.tell(Voice::In { room: talk.room.clone(), muted: talk.muted, deaf: talk.deaf, me: talk.me.clone() });
            }
        }
    }
    fn answer(&mut self, talk: &mut Talk, o: Out, inside: &mut bool) -> Option<Value> {
        let key = |talk: &mut Talk, k: &Value| talk.say("AUTHENTICATE", json!({ "access_token": k["access_token"] }));
        match o {
            Out::Send(v) => Some(v),
            Out::In => {
                (*inside, self.asked) = (true, false);
                None
            }
            Out::Hello => match self.saved() {
                Some(k) => Some(key(talk, &k)),
                None => self.locked(talk),
            },
            // The key lasts for a week, and with it came another one to renew it.
            Out::Locked => {
                let old = self.saved().filter(|_| !std::mem::replace(&mut self.renewed, true));
                let more = old.as_ref().and_then(|k| k["refresh_token"].as_str());
                match more.map(|r| self.buy(&[("grant_type", "refresh_token"), ("refresh_token", r)])) {
                    Some(Ok(k)) => return Some(key(talk, &k)),
                    // Without a network it may still be good the next time.
                    Some(Err(e)) if !e.starts_with("HTTP 4") => {}
                    _ => drop(std::fs::remove_file(&self.place.keys)),
                }
                self.locked(talk)
            }
            Out::Code(c) => {
                let secret = std::mem::take(&mut self.secret);
                match self.buy(&[("grant_type", "authorization_code"), ("code", &c), ("redirect_uri", BACK), ("code_verifier", &secret)]) {
                    Ok(k) => Some(key(talk, &k)),
                    Err(e) => {
                        self.asked = false;
                        self.tell(Voice::No(e));
                        None
                    }
                }
            }
            Out::No(e) => {
                self.asked = false;
                self.tell(Voice::No(e));
                None
            }
            Out::Trouble(e) => {
                (self.post)(Err(e));
                None
            }
        }
    }
    fn locked(&mut self, talk: &mut Talk) -> Option<Value> {
        if self.asked {
            return Some(self.question(talk));
        }
        // Why it was a no stays to be read.
        if !matches!(self.last, Voice::No(_)) {
            self.tell(Voice::Locked);
        }
        None
    }
    fn question(&mut self, talk: &mut Talk) -> Value {
        let web = |b: &[u8]| base64(b).replace('+', "-").replace('/', "_").trim_end_matches('=').to_string();
        self.secret = web(&util::random());
        let sum = util::sha256(self.secret.as_bytes());
        let sum: Vec<u8> = (0..sum.len() / 2).filter_map(|i| u8::from_str_radix(&sum[2 * i..2 * i + 2], 16).ok()).collect();
        self.tell(Voice::Asking);
        talk.say("AUTHORIZE", json!({ "client_id": self.app, "scopes": SCOPES, "code_challenge": web(&sum), "code_challenge_method": "S256" }))
    }
    fn buy(&self, what: &[(&str, &str)]) -> std::result::Result<Value, String> {
        let text = (self.place.buy)(&form(&[&[("client_id", self.app.as_str())], what].concat()))?;
        let mut k: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if !k["access_token"].is_string() {
            return Err("Discord".into());
        }
        k["app"] = self.app.clone().into();
        // Only this user of this computer can read it.
        if let Some(b) = util::seal(k.to_string().as_bytes()) {
            let _ = write_atomic(&self.place.keys, &b);
        }
        Ok(k)
    }
    fn saved(&self) -> Option<Value> {
        let k: Value = serde_json::from_slice(&util::unseal(&std::fs::read(&self.place.keys).ok()?)?).ok()?;
        (k["app"] == self.app.as_str()).then_some(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::FromRawHandle;
    use std::sync::{Arc, Mutex};
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
    use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE};

    /// Something that answers like Discord.
    struct Fake(File, Vec<u8>);
    impl Fake {
        fn new(name: &str) -> Fake {
            let h = unsafe { CreateNamedPipeW(&HSTRING::from(format!("{name}0")), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 65536, 65536, 0, None) };
            assert!(!h.is_invalid());
            Fake(unsafe { File::from_raw_handle(h.0) }, vec![])
        }
        fn open(&mut self, app: &str) {
            let _ = unsafe { ConnectNamedPipe(HANDLE(self.0.as_raw_handle()), None) };
            assert_eq!(self.next(0), json!({ "v": 1, "client_id": app }));
            self.say(json!({ "cmd": "DISPATCH", "evt": "READY", "data": {} }));
        }
        fn say(&mut self, v: Value) {
            self.0.write_all(&pack(1, &v)).unwrap();
        }
        fn next(&mut self, want: u32) -> Value {
            loop {
                if let Some((kind, v)) = unpack(&mut self.1).unwrap() {
                    assert_eq!(kind, want);
                    return v;
                }
                let mut b = [0u8; 4096];
                let n = self.0.read(&mut b).unwrap();
                self.1.extend_from_slice(&b[..n]);
            }
        }
        /// The next one of this name; what comes before is of no interest.
        fn hear(&mut self, cmd: &str) -> Value {
            loop {
                let v = self.next(1);
                if v["cmd"] == cmd {
                    return v;
                }
            }
        }
    }
    #[test]
    fn from_the_first_yes_to_hanging_up() {
        static FORMS: Mutex<Vec<String>> = Mutex::new(vec![]);
        static FAILS: Mutex<Option<&str>> = Mutex::new(None);
        let buy = |f: &str| {
            FORMS.lock().unwrap().push(f.into());
            if let Some(e) = *FAILS.lock().unwrap() {
                return Err(e.to_string());
            }
            Ok(json!({ "access_token": if f.contains("refresh") { "second" } else { "first" }, "refresh_token": "more" }).to_string())
        };
        let name = format!(r"\\.\pipe\lasur-test-{}-", std::process::id());
        let keys = std::env::temp_dir().join(format!("lasur-test-{}.key", std::process::id()));
        let heard: Arc<Mutex<Vec<Say>>> = Default::default();
        let until = |what: &str, f: &dyn Fn(&Say) -> bool| {
            for _ in 0..500 {
                if heard.lock().unwrap().last().is_some_and(f) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("{what}: {:?}", heard.lock().unwrap());
        };
        let begin = || {
            let to = heard.clone();
            at(Place { pipe: name.clone(), buy, keys: keys.clone() }, "12345".into(), Arc::new(move |v| to.lock().unwrap().push(v)))
        };
        let mut d = Fake::new(&name);
        let tx = begin();
        d.open("12345");
        // Nobody is asked unless they want to be.
        until("locked", &|v| *v == Ok(Voice::Locked));
        tx.send(Cmd::Ask).unwrap();
        let q = d.hear("AUTHORIZE");
        assert_eq!((q["args"]["client_id"].as_str(), q["args"]["code_challenge"].as_str().map(str::len)), (Some("12345"), Some(43)));
        d.say(json!({ "cmd": "AUTHORIZE", "data": { "code": "c0de" } }));
        assert_eq!(d.hear("AUTHENTICATE")["args"]["access_token"], "first");
        let form = FORMS.lock().unwrap()[0].clone();
        let secret = form.split("code_verifier=").nth(1).unwrap();
        let sum: String = util::sha256(secret.as_bytes());
        let sum: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&sum[2 * i..2 * i + 2], 16).unwrap()).collect();
        assert_eq!(base64(&sum).replace('+', "-").replace('/', "_").trim_end_matches('='), q["args"]["code_challenge"]);
        assert!(!std::fs::read(&keys).unwrap().windows(5).any(|w| w == b"first"), "the key lies open");

        d.say(json!({ "cmd": "AUTHENTICATE", "data": {} }));
        d.hear("GET_SELECTED_VOICE_CHANNEL");
        let who = json!({ "nick": "mia", "user": { "id": "10001", "username": "m" }, "voice_state": {} });
        d.say(json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "data": { "id": "11111", "name": "Lobby", "voice_states": [who] } }));
        d.say(json!({ "cmd": "DISPATCH", "evt": "SPEAKING_START", "data": { "user_id": "10001" } }));
        until("mia speaks", &|v| v.as_ref().is_ok_and(|v| v.room().is_some_and(|r| r.people.len() == 1 && r.people[0].talking)));
        tx.send(Cmd::Mute(true)).unwrap();
        assert_eq!(d.hear("SET_VOICE_SETTINGS")["args"], json!({ "mute": true }));
        d.say(json!({ "cmd": "SET_VOICE_SETTINGS", "data": { "mute": true } }));
        until("muted", &|v| matches!(v, Ok(Voice::In { muted: true, .. })));
        tx.send(Cmd::Person("10001".into(), 60, false)).unwrap();
        assert_eq!(d.hear("SET_USER_VOICE_SETTINGS")["args"], json!({ "user_id": "10001", "volume": 60, "mute": false }));
        until("quieter", &|v| v.as_ref().is_ok_and(|v| v.room().is_some_and(|r| r.people[0].volume == 60)));
        tx.send(Cmd::Leave).unwrap();
        assert!(d.hear("SELECT_VOICE_CHANNEL")["args"]["channel_id"].is_null());
        d.say(json!({ "cmd": "SELECT_VOICE_CHANNEL", "evt": "ERROR", "data": { "message": "no" } }));
        until("why not", &|v| *v == Err("no".into()));
        d.say(json!({ "cmd": "DISPATCH", "evt": "VOICE_CHANNEL_SELECT", "data": { "channel_id": null } }));
        until("over", &|v| matches!(v, Ok(Voice::In { room: None, .. })));
        drop(tx);

        // The next time it goes by itself, with a new key when the old one is worn out.
        drop(d);
        let mut d = Fake::new(&name);
        let tx = begin();
        d.open("12345");
        assert_eq!(d.hear("AUTHENTICATE")["args"]["access_token"], "first");
        d.say(json!({ "cmd": "AUTHENTICATE", "evt": "ERROR", "data": { "message": "old" } }));
        assert_eq!(d.hear("AUTHENTICATE")["args"]["access_token"], "second");
        d.say(json!({ "cmd": "AUTHENTICATE", "data": {} }));
        until("in again", &|v| matches!(v, Ok(Voice::In { .. })));
        drop(d);
        until("Discord is gone", &|v| *v == Ok(Voice::Away));
        drop(tx);
        // Without a network the key is kept; once Discord refuses it, it is of no use.
        for (why, kept) in [("no network", true), ("HTTP 400 gone", false)] {
            *FAILS.lock().unwrap() = Some(why);
            heard.lock().unwrap().clear();
            let mut d = Fake::new(&name);
            let tx = begin();
            d.open("12345");
            d.hear("AUTHENTICATE");
            d.say(json!({ "cmd": "AUTHENTICATE", "evt": "ERROR", "data": {} }));
            until(why, &|v| *v == Ok(Voice::Locked));
            assert_eq!(keys.exists(), kept, "{why}");
            drop(tx);
        }
    }
}
