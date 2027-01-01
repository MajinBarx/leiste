//! What the browser knows without showing anything: where typed words lead, what was visited, what is blocked, and what it
//! tells the notch.
use crate::config::Engine;
use crate::search;
use serde::{Deserialize, Serialize};

/// The address somebody meant, or a search for it. Only what a page can be: never a script or a file.
pub fn target(typed: &str, engine: Engine) -> String {
    let t = typed.trim();
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let (name, port) = host.split_once(':').unwrap_or((host, "80"));
    let whole = !t.contains(char::is_whitespace) && port.parse::<u16>().is_ok();
    let local = name.eq_ignore_ascii_case("localhost") || name.parse::<std::net::Ipv4Addr>().is_ok();
    let end = name.rsplit_once('.').filter(|n| !n.0.is_empty()).map_or("", |n| n.1);
    if opens(t) && !t.contains(char::is_whitespace) {
        t.into()
    } else if local && whole {
        format!("http://{t}")
    } else if whole && !name.contains('@') && end.chars().count() > 1 && end.chars().all(char::is_alphabetic) {
        format!("https://{t}")
    } else if let Some((_, u)) = search::shortcut(t) {
        u
    } else {
        engine.url(t)
    }
}
/// Is this something the browser may be asked to open from outside?
pub fn opens(url: &str) -> bool {
    ["https://", "http://"].iter().any(|s| url.len() > s.len() && url.get(..s.len()).is_some_and(|b| b.eq_ignore_ascii_case(s)))
}
/// `www.` and what is before the host are left out. Who signs in with a name before an `@` is not where the page is.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |r| r.1);
    let all = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    let all = all.rsplit('@').next().unwrap_or("");
    let all = match all.find(']') {
        Some(i) if all.starts_with('[') => &all[..=i],
        _ => all.split(':').next().unwrap_or(""),
    };
    all.strip_prefix("www.").unwrap_or(all)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Site {
    pub url: String,
    pub title: String,
    /// How often it was visited, and when last.
    pub times: u32,
    pub at: i64,
}
/// What is kept between two days.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Book {
    pub marks: Vec<Site>,
    /// The newest is the last.
    pub visits: Vec<Site>,
    /// The tabs that were open, and the one in front.
    pub tabs: Vec<Site>,
    pub on: usize,
    /// Leave out advertising, except on these hosts.
    pub block: bool,
    pub spared: Vec<String>,
    pub window: Option<(i32, i32, i32, i32, bool)>,
    /// When somebody last looked for newer extensions.
    pub looked: i64,
    /// The extensions beside the address, from the left.
    pub pins: Vec<String>,
}
impl Default for Book {
    fn default() -> Self {
        Self { marks: vec![], visits: vec![], tabs: vec![], on: 0, block: true, spared: vec![], window: None, looked: 0, pins: vec![] }
    }
}
impl Book {
    const MOST: usize = 5000;
    pub fn visit(&mut self, url: &str, title: &str, now: i64) {
        if !opens(url) {
            return;
        }
        let was = self.visits.iter().position(|v| v.url == url).map(|i| self.visits.remove(i));
        let title = if title.is_empty() { was.as_ref().map_or("", |w| &w.title) } else { title };
        self.visits.push(Site { url: url.into(), title: title.into(), times: was.as_ref().map_or(0, |w| w.times) + 1, at: now });
        self.visits.drain(..self.visits.len().saturating_sub(Self::MOST));
    }
    /// The title comes after the page.
    pub fn named(&mut self, url: &str, title: &str) {
        for v in self.visits.iter_mut().rev().chain(&mut self.marks).filter(|v| v.url == url) {
            v.title = title.into();
        }
    }
    pub fn marked(&self, url: &str) -> bool {
        self.marks.iter().any(|m| m.url == url)
    }
    pub fn mark(&mut self, url: &str, title: &str) {
        if self.marked(url) {
            self.marks.retain(|m| m.url != url);
        } else if opens(url) {
            self.marks.push(Site { url: url.into(), title: title.into(), ..Default::default() });
        }
    }
    /// What was meant while somebody types: bookmarks first, then by how often and how lately.
    pub fn suggest(&self, typed: &str, now: i64, most: usize) -> Vec<Site> {
        let words: Vec<String> = typed.to_lowercase().split_whitespace().map(String::from).collect();
        if words.is_empty() {
            return vec![];
        }
        let score = |s: &Site, mark: bool| {
            let (url, title) = (s.url.to_lowercase(), s.title.to_lowercase());
            if !words.iter().all(|w| url.contains(w) || title.contains(w)) {
                return None;
            }
            let begins = host(&url).starts_with(&words[0]) as i64 * 400;
            let root = (url.split("://").nth(1).is_some_and(|r| r.trim_end_matches('/').find('/').is_none())) as i64 * 60;
            let days = (now - s.at).max(0) / 86400;
            Some(begins + root + mark as i64 * 200 + (s.times.min(20) as i64) * 10 + (60 - days).max(0))
        };
        let mut all: Vec<(i64, &Site)> = self.marks.iter().filter_map(|s| Some((score(s, true)?, s))).collect();
        all.extend(self.visits.iter().rev().filter(|v| !self.marked(&v.url)).filter_map(|s| Some((score(s, false)?, s))));
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        all.into_iter().take(most).map(|s| s.1.clone()).collect()
    }
    pub fn blocks_on(&self, url: &str) -> bool {
        self.block && !self.spared.iter().any(|h| h == host(url))
    }
}

/// Hosts that only serve advertising, or only watch who reads what. Everything below them counts too.
// shortcut: written by hand and short, take a list that is kept up to date once sites find ways around it.
pub const ADS: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "googletagservices.com",
    "adservice.google.com",
    "adnxs.com",
    "adsrvr.org",
    "adform.net",
    "adition.com",
    "yieldlab.net",
    "amazon-adsystem.com",
    "advertising.com",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "pubmatic.com",
    "rubiconproject.com",
    "openx.net",
    "casalemedia.com",
    "indexww.com",
    "smartadserver.com",
    "teads.tv",
    "sharethrough.com",
    "media.net",
    "bidswitch.net",
    "gumgum.com",
    "33across.com",
    "3lift.com",
    "sovrn.com",
    "lijit.com",
    "contextweb.com",
    "spotxchange.com",
    "springserve.com",
    "serving-sys.com",
    "flashtalking.com",
    "moatads.com",
    "adsafeprotected.com",
    "doubleverify.com",
    "scorecardresearch.com",
    "quantserve.com",
    "quantcount.com",
    "bluekai.com",
    "demdex.net",
    "everesttech.net",
    "krxd.net",
    "exelator.com",
    "agkn.com",
    "rlcdn.com",
    "tapad.com",
    "crwdcntrl.net",
    "mathtag.com",
    "turn.com",
    "zemanta.com",
    "revcontent.com",
    "mgid.com",
    "adroll.com",
    "hotjar.com",
    "mouseflow.com",
    "fullstory.com",
    "crazyegg.com",
    "clarity.ms",
    "bat.bing.com",
    "ads.linkedin.com",
    "ads-twitter.com",
    "analytics.twitter.com",
    "analytics.tiktok.com",
    "connect.facebook.net",
    "ioam.de",
    "iocnt.net",
    "emetriq.de",
    "theadex.com",
    "stroeerdigital.de",
    "stroeerdigitalgroup.de",
    "adup-tech.com",
    "plista.com",
    "ligatus.com",
    "popads.net",
    "popcash.net",
    "propellerads.com",
    "exoclick.com",
    "adsterra.com",
    "juicyads.com",
    "trafficjunky.net",
    "id5-sync.com",
    "liadm.com",
    "onetag-sys.com",
    "360yield.com",
    "adkernel.com",
    "smaato.net",
    "inmobi.com",
    "applovin.com",
    "unityads.unity3d.com",
];
pub fn is_ad(url: &str) -> bool {
    let h = host(url).to_ascii_lowercase();
    ADS.iter().any(|a| h.strip_suffix(a).is_some_and(|r| r.is_empty() || r.ends_with('.')))
}

// What a window tells the notch, and what the notch answers.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Going,
    Done,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub id: u32,
    pub path: String,
    pub got: i64,
    /// 0 if nobody knows.
    pub all: i64,
    pub stage: Stage,
}
impl Load {
    pub fn name(&self) -> &str {
        self.path.rsplit('\\').next().unwrap_or("")
    }
    pub fn part(&self) -> f32 {
        if self.stage == Stage::Done {
            1.0
        } else if self.all > 0 {
            (self.got as f32 / self.all as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Want {
    Camera,
    Microphone,
    Location,
    Notifications,
    Clipboard,
}
/// A page wants something only the user can give.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Question {
    pub id: u32,
    pub host: String,
    pub want: Want,
}
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub window: isize,
    /// The title of a page that makes a sound.
    pub sound: Option<String>,
    pub loads: Vec<Load>,
    pub ask: Option<Question>,
}
/// How far everything that is on its way has come; `None` if nothing is.
pub fn progress<'a>(loads: impl Iterator<Item = &'a Load>) -> Option<(usize, f32)> {
    let going: Vec<&Load> = loads.filter(|l| l.stage == Stage::Going).collect();
    let all: f32 = going.iter().map(|l| l.part()).sum();
    (!going.is_empty()).then_some((going.len(), all / going.len() as f32))
}
/// Sent to the window of a browser as the first number of `ANSWER`, with the number of the download or question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Order {
    Allow = 1,
    Deny,
    Cancel,
    /// Take it off the list; the file stays.
    Forget,
    /// Come to the front with the page that plays.
    Show,
}
impl Order {
    pub fn of(n: usize) -> Option<Order> {
        [Order::Allow, Order::Deny, Order::Cancel, Order::Forget, Order::Show].into_iter().find(|o| *o as usize == n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_words_lead_somewhere() {
        let to = |t: &str| target(t, Engine::DuckDuckGo);
        assert_eq!(to("heise.de/news"), "https://heise.de/news");
        assert_eq!(to(" https://a.b/c?d=e "), "https://a.b/c?d=e");
        assert_eq!(to("localhost:3000/x"), "http://localhost:3000/x");
        assert_eq!(to("192.168.1.1"), "http://192.168.1.1");
        assert_eq!(to("www.irgendwas.museum"), "https://www.irgendwas.museum");
        for words in ["wetter in köln", "was ist rust?", "localhost:abc", "https://", "max@post.de", "3.14", "javascript:alert(1)", "file:///c:/x"] {
            assert!(to(words).starts_with("https://duckduckgo.com/?q="), "{words}: {}", to(words));
        }
    }
    #[test]
    fn the_host_is_the_real_one() {
        assert_eq!(host("https://www.example.com:8080/a?b#c"), "example.com");
        assert_eq!(host("https://bank.com@evil.example/x"), "evil.example");
        assert_eq!(host("https://evil.example\\@bank.com/"), "evil.example");
        assert_eq!(host("http://[::1]:80/"), "[::1]");
    }
    #[test]
    fn ads_are_known_by_their_host() {
        assert!(is_ad("https://securepubads.g.doubleclick.net/tag/js/gpt.js") && is_ad("https://criteo.com/"));
        // Neither something that only ends the same way nor an address in an address.
        assert!(!is_ad("https://return.com/") && !is_ad("https://a.de/?u=https://criteo.com/") && !is_ad("https://notcriteo.com/"));
        let mut b = Book::default();
        assert!(b.blocks_on("https://www.a.de/x"));
        b.spared.push("a.de".into());
        assert!(!b.blocks_on("https://www.a.de/x") && b.blocks_on("https://b.de/"));
    }
    #[test]
    fn what_was_visited_comes_back() {
        let mut b = Book::default();
        let now = 100 * 86400;
        b.visit("https://github.com/", "", now - 9 * 86400);
        b.visit("https://github.com/", "GitHub", now);
        b.visit("https://news.example/github-is-down", "News", now);
        b.visit("about:blank", "no", now);
        assert_eq!((b.visits.len(), b.visits[0].times), (2, 2));
        b.visit("https://github.com/", "", now);
        assert_eq!(b.visits[1].title, "GitHub");
        let found = |b: &Book, t| b.suggest(t, now, 5).into_iter().map(|s| s.url).collect::<Vec<_>>();
        assert_eq!(found(&b, "git"), ["https://github.com/", "https://news.example/github-is-down"]);
        assert_eq!(found(&b, "news down"), ["https://news.example/github-is-down"]);
        assert!(found(&b, "  ").is_empty());
        b.mark("https://github.com/", "GitHub");
        assert!(b.marked("https://github.com/") && found(&b, "git").len() == 2);
        b.mark("https://github.com/", "GitHub");
        assert!(b.marks.is_empty());
    }
    #[test]
    fn downloads_add_up() {
        let l = |got, all, stage| Load { id: 1, path: "C:\\a\\b.zip".into(), got, all, stage };
        let all = [l(50, 100, Stage::Going), l(5, 0, Stage::Going), l(9, 9, Stage::Done)];
        assert_eq!(progress(all.iter()), Some((2, 0.25)));
        assert_eq!((progress(all[2..].iter()), all[0].name()), (None, "b.zip"));
        assert_eq!((Order::of(3), Order::of(9)), (Some(Order::Cancel), None));
    }
}
