//! What Discord says about a call over its local connection (RPC), without the connection itself.
use serde_json::{json, Value};

/// What the user lets us do there: see who is in the call, mute, and leave it.
pub const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];
/// Has to be entered at Discord too, though nothing ever goes there.
pub const BACK: &str = "http://127.0.0.1";
const IN_CALL: [&str; 5] = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Which picture; empty for the one Discord gives to everybody without one.
    pub face: String,
    pub muted: bool,
    pub deaf: bool,
    pub talking: bool,
    /// How loud the user has them, for their own ears only: 100 is normal.
    pub volume: u32,
    /// The user does not want to hear them.
    pub hushed: bool,
}
impl Person {
    pub const LOUDEST: u32 = 200;
    /// Where the picture is.
    pub fn picture(&self) -> String {
        match self.face.as_str() {
            "" => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (self.id.parse::<u64>().unwrap_or(0) >> 22) % 6),
            f => format!("https://cdn.discordapp.com/avatars/{}/{f}.png?size=128", self.id),
        }
    }
    fn read(v: &Value) -> Option<Person> {
        let (u, s) = (&v["user"], &v["voice_state"]);
        let id = u["id"].as_str().filter(|i| is_id(i))?;
        let on = |k: [&str; 2]| k.iter().any(|k| s[*k] == true);
        let name = [&v["nick"], &u["global_name"], &u["username"]].into_iter().find_map(|n| n.as_str().filter(|n| !n.trim().is_empty()));
        let face = u["avatar"].as_str().filter(|a| a.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')).unwrap_or("");
        let deaf = on(["deaf", "self_deaf"]);
        Some(Person {
            id: id.into(),
            name: name.unwrap_or("?").into(),
            face: face.into(),
            muted: deaf || on(["mute", "self_mute"]) || s["suppress"] == true,
            deaf,
            talking: false,
            volume: v["volume"].as_f64().map_or(100, |v| (v.round() as u32).min(Self::LOUDEST)),
            hushed: v["mute"] == true,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Room {
    pub id: String,
    /// Empty for a call between friends.
    pub name: String,
    pub people: Vec<Person>,
}
/// The numbers Discord gives to everything, an application too.
pub fn is_id(s: &str) -> bool {
    (5..=20).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Debug, PartialEq)]
pub enum Out {
    Send(Value),
    /// It is there, and wants to know who we are.
    Hello,
    /// The user has said yes; this buys a key.
    Code(String),
    /// The key fits.
    In,
    /// It does not, or no longer.
    Locked,
    /// The user has said no, or Discord has.
    No(String),
    Trouble(String),
}

/// One conversation with Discord.
#[derive(Default)]
pub struct Talk {
    sent: u32,
    pub room: Option<Room>,
    pub muted: bool,
    pub deaf: bool,
    /// Which one the user is.
    pub me: String,
}
impl Talk {
    pub fn say(&mut self, cmd: &str, args: Value) -> Value {
        self.sent += 1;
        json!({ "cmd": cmd, "nonce": self.sent.to_string(), "args": args })
    }
    fn follow(&mut self, cmd: &str, evt: &str, args: Value) -> Out {
        let mut v = self.say(cmd, args);
        v["evt"] = evt.into();
        Out::Send(v)
    }
    fn ask(&mut self, cmd: &str) -> Out {
        Out::Send(self.say(cmd, json!({})))
    }
    /// Somebody louder, quieter or not at all. Shown at once, or the slider would jump back while it is moved.
    pub fn hear_them(&mut self, id: &str, volume: u32, hushed: bool) -> Value {
        if let Some(p) = self.room.as_mut().and_then(|r| r.people.iter_mut().find(|p| p.id == id)) {
            (p.volume, p.hushed) = (volume, hushed);
        }
        self.say("SET_USER_VOICE_SETTINGS", json!({ "user_id": id, "volume": volume.min(Person::LOUDEST), "mute": hushed }))
    }
    fn leave(&mut self) -> Vec<Out> {
        let Some(r) = self.room.take() else { return vec![] };
        IN_CALL.map(|e| self.follow("UNSUBSCRIBE", e, json!({ "channel_id": r.id }))).into()
    }
    /// What follows from a message.
    pub fn hear(&mut self, v: &Value) -> Vec<Out> {
        let (cmd, evt, d) = (v["cmd"].as_str().unwrap_or(""), v["evt"].as_str().unwrap_or(""), &v["data"]);
        if evt == "ERROR" {
            let why = d["message"].as_str().unwrap_or("").to_string();
            return match cmd {
                "AUTHENTICATE" => vec![Out::Locked],
                "AUTHORIZE" => vec![Out::No(why)],
                "SET_VOICE_SETTINGS" | "SELECT_VOICE_CHANNEL" => vec![Out::Trouble(why)],
                // What is shown already is not so.
                "SET_USER_VOICE_SETTINGS" => vec![Out::Trouble(why), self.ask("GET_SELECTED_VOICE_CHANNEL")],
                _ => vec![],
            };
        }
        match (cmd, evt) {
            ("DISPATCH", "READY") => vec![Out::Hello],
            ("AUTHORIZE", _) => d["code"].as_str().map(|c| Out::Code(c.into())).into_iter().collect(),
            ("AUTHENTICATE", _) => {
                self.me = d["user"]["id"].as_str().unwrap_or("").into();
                let (none, more) = (json!({}), ["GET_VOICE_SETTINGS", "GET_SELECTED_VOICE_CHANNEL"]);
                let mut all = vec![Out::In, self.follow("SUBSCRIBE", "VOICE_CHANNEL_SELECT", none.clone()), self.follow("SUBSCRIBE", "VOICE_SETTINGS_UPDATE", none)];
                all.extend(more.map(|m| self.ask(m)));
                all
            }
            ("DISPATCH", "VOICE_CHANNEL_SELECT") => {
                let mut all = if self.room.as_ref().is_some_and(|r| d["channel_id"] != r.id.as_str()) { self.leave() } else { vec![] };
                if d["channel_id"].is_string() {
                    all.push(self.ask("GET_SELECTED_VOICE_CHANNEL"));
                }
                all
            }
            ("GET_SELECTED_VOICE_CHANNEL", _) => {
                let Some(id) = d["id"].as_str().filter(|i| is_id(i)) else { return self.leave() };
                let people = d["voice_states"].as_array().into_iter().flatten().filter_map(Person::read).collect();
                let new = self.room.as_ref().is_none_or(|r| r.id != id);
                let mut all = if new { self.leave() } else { vec![] };
                self.room = Some(Room { id: id.into(), name: d["name"].as_str().unwrap_or("").into(), people });
                if new {
                    all.extend(IN_CALL.map(|e| self.follow("SUBSCRIBE", e, json!({ "channel_id": id }))));
                }
                all
            }
            ("GET_VOICE_SETTINGS" | "SET_VOICE_SETTINGS", _) | ("DISPATCH", "VOICE_SETTINGS_UPDATE") => {
                self.muted = d["mute"].as_bool().unwrap_or(self.muted);
                self.deaf = d["deaf"].as_bool().unwrap_or(self.deaf);
                vec![]
            }
            ("DISPATCH", _) => {
                if let Some(r) = &mut self.room {
                    r.hear(evt, d);
                }
                vec![]
            }
            _ => vec![],
        }
    }
}
impl Room {
    fn hear(&mut self, evt: &str, d: &Value) {
        match evt {
            "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => {
                let Some(mut p) = Person::read(d) else { return };
                match self.people.iter_mut().find(|x| x.id == p.id) {
                    Some(x) => {
                        p.talking = x.talking && !p.muted;
                        if d["volume"].is_null() {
                            (p.volume, p.hushed) = (x.volume, x.hushed);
                        }
                        *x = p;
                    }
                    None => self.people.push(p),
                }
            }
            "VOICE_STATE_DELETE" => self.people.retain(|p| d["user"]["id"] != p.id.as_str()),
            "SPEAKING_START" | "SPEAKING_STOP" => {
                if let Some(p) = self.people.iter_mut().find(|p| d["user_id"] == p.id.as_str()) {
                    p.talking = evt == "SPEAKING_START";
                }
            }
            _ => {}
        }
    }
}

/// A message on the way: what kind it is, how long, and then the text.
pub fn pack(kind: u32, v: &Value) -> Vec<u8> {
    let text = v.to_string();
    [&kind.to_le_bytes()[..], &(text.len() as u32).to_le_bytes(), text.as_bytes()].concat()
}
/// Takes the first whole message out of what has come. An error if that cannot be one.
pub fn unpack(b: &mut Vec<u8>) -> Result<Option<(u32, Value)>, String> {
    let Some((head, rest)) = b.split_at_checked(8) else { return Ok(None) };
    let long = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (kind, len) = (long(0), long(4) as usize);
    if kind > 4 || len > 8 << 20 {
        return Err("not a message".into());
    }
    let Some(text) = rest.get(..len) else { return Ok(None) };
    let v = serde_json::from_slice(text).map_err(|e| e.to_string())?;
    b.drain(..8 + len);
    Ok(Some((kind, v)))
}
/// A form as a web server wants it.
pub fn form(all: &[(&str, &str)]) -> String {
    let safe = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    all.iter().map(|(k, v)| format!("{k}={}", safe(v))).collect::<Vec<_>>().join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, nick: Option<&str>, muted: bool) -> Value {
        json!({ "nick": nick, "user": { "id": id, "username": "user", "avatar": "a_12ab" }, "voice_state": { "self_mute": muted, "self_deaf": false } })
    }
    fn sent(all: &[Out]) -> Vec<String> {
        let one = |o: &Out| if let Out::Send(v) = o { Some(format!("{} {}", v["cmd"].as_str()?, v["evt"].as_str().unwrap_or(""))) } else { None };
        all.iter().filter_map(one).collect()
    }
    #[test]
    fn a_call_from_start_to_end() {
        let mut t = Talk::default();
        assert_eq!(t.hear(&json!({ "cmd": "DISPATCH", "evt": "READY", "data": {} })), [Out::Hello]);
        assert_eq!(t.hear(&json!({ "cmd": "AUTHENTICATE", "evt": "ERROR", "data": { "message": "x" } })), [Out::Locked]);
        assert_eq!(t.hear(&json!({ "cmd": "AUTHENTICATE", "data": {} }))[0], Out::In);
        assert!(t.hear(&json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "data": null })).is_empty() && t.room.is_none());

        let all = t.hear(&json!({ "cmd": "DISPATCH", "evt": "VOICE_CHANNEL_SELECT", "data": { "channel_id": "11111" } }));
        assert_eq!(sent(&all), ["GET_SELECTED_VOICE_CHANNEL "]);
        let channel = json!({ "cmd": "GET_SELECTED_VOICE_CHANNEL", "data": { "id": "11111", "name": "Lobby", "voice_states": [person("10001", Some("mia"), false), person("10002", None, true)] } });
        assert_eq!(sent(&t.hear(&channel)).len(), 5);
        // The same again is no reason to follow it twice.
        assert!(t.hear(&channel).is_empty());
        let on = |evt: &str, data: Value| json!({ "cmd": "DISPATCH", "evt": evt, "data": data });
        t.hear(&on("SPEAKING_START", json!({ "user_id": "10001" })));
        t.hear(&on("VOICE_STATE_CREATE", person("10003", Some("leo"), false)));
        t.hear(&on("VOICE_STATE_DELETE", person("10002", None, false)));
        let r = t.room.clone().unwrap();
        assert_eq!(r.people.iter().map(|p| (p.name.as_str(), p.talking, p.muted)).collect::<Vec<_>>(), [("mia", true, false), ("leo", false, false)]);
        // Who goes mute is silent at once.
        t.hear(&on("VOICE_STATE_UPDATE", person("10001", Some("mia"), true)));
        assert!(!t.room.as_ref().unwrap().people[0].talking);
        let mia = |t: &Talk| t.room.as_ref().map(|r| (r.people[0].volume, r.people[0].hushed)).unwrap();
        assert_eq!(mia(&t), (100, false));
        let said = t.hear_them("10001", 150, true);
        assert_eq!((&said["args"], mia(&t)), (&json!({ "user_id": "10001", "volume": 150, "mute": true }), (150, true)));
        // News about something else leaves it, and a no is looked into.
        t.hear(&on("VOICE_STATE_UPDATE", person("10001", Some("mia"), false)));
        assert_eq!(mia(&t), (150, true));
        assert_eq!(sent(&t.hear(&json!({ "cmd": "SET_USER_VOICE_SETTINGS", "evt": "ERROR", "data": {} }))), ["GET_SELECTED_VOICE_CHANNEL "]);
        t.hear(&on("VOICE_SETTINGS_UPDATE", json!({ "deaf": true })));
        assert!(t.deaf && !t.muted);
        let all = t.hear(&on("VOICE_CHANNEL_SELECT", json!({ "channel_id": null })));
        assert!(all.len() == 5 && sent(&all)[0].starts_with("UNSUBSCRIBE") && t.room.is_none());
    }
    #[test]
    fn pictures_come_from_discord_only() {
        let p = |id: &str, a: &str| Person::read(&json!({ "user": { "id": id, "username": "x", "avatar": a } })).map(|p| p.picture());
        assert_eq!(p("80351110224678912", "ab12").unwrap(), "https://cdn.discordapp.com/avatars/80351110224678912/ab12.png?size=128");
        assert_eq!(p("80351110224678912", "../x?").unwrap(), "https://cdn.discordapp.com/embed/avatars/5.png");
        assert_eq!(p("../../x", "ab"), None);
    }
    #[test]
    fn messages_come_in_pieces() {
        let b = [pack(1, &json!({ "a": 1 })), pack(3, &json!({}))].concat();
        let (mut got, mut all) = (vec![], vec![]);
        for x in &b {
            got.push(*x);
            if let Some(m) = unpack(&mut got).unwrap() {
                all.push(m);
            }
        }
        assert_eq!(all, [(1, json!({ "a": 1 })), (3, json!({}))]);
        assert!(unpack(&mut vec![9, 0, 0, 0, 1, 0, 0, 0]).is_err() && unpack(&mut vec![1, 0, 0, 0, 255, 255, 255, 255]).is_err());
        assert_eq!(form(&[("a", "b c"), ("u", BACK)]), "a=b%20c&u=http%3A%2F%2F127.0.0.1");
    }
}
