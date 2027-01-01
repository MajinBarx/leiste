//! Extensions for the browser: what the package from the store looks like, and what one may do.
use serde_json::Value;

/// The extension this page of the store is about.
pub fn store_id(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("https://")?;
    let path = rest.strip_prefix("chromewebstore.google.com/detail/").or_else(|| rest.strip_prefix("chrome.google.com/webstore/detail/"))?;
    path.split(['?', '#']).next()?.split('/').find(|p| is_id(p))
}
pub fn is_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| (b'a'..=b'p').contains(&b))
}
pub const STORE: &str = "https://chromewebstore.google.com/category/extensions";
/// Where the package is. With `have` only the answer whether there is a newer one.
pub fn address(id: &str, engine: &str, have: Option<&str>) -> String {
    let (response, v) = have.map_or(("redirect", String::new()), |v| ("updatecheck", format!("%26v%3D{v}")));
    format!("https://clients2.google.com/service/update2/crx?response={response}&acceptformat=crx3&prodversion={engine}&x=id%3D{id}{v}%26uc")
}
/// Does the answer of the store offer another version?
pub fn newer(answer: &str) -> bool {
    answer.split_once("<updatecheck ").and_then(|a| a.1.split_once('>')).is_some_and(|a| a.0.contains("status=\"ok\""))
}

/// The next field of a message in the format of protocol buffers: its number, its bytes, and what follows.
fn field(b: &[u8]) -> Option<(u64, &[u8], &[u8])> {
    fn number(b: &[u8]) -> Option<(u64, &[u8])> {
        let n = b.iter().take(10).position(|x| x & 0x80 == 0)?;
        let v = b[..=n].iter().enumerate().try_fold(0u64, |v, (i, x)| Some(v | u64::from(x & 0x7f).checked_shl(7 * i as u32)?))?;
        Some((v, &b[n + 1..]))
    }
    let (tag, b) = number(b)?;
    let (len, b) = number(b).filter(|_| tag & 7 == 2)?;
    let (v, rest) = b.split_at_checked(usize::try_from(len).ok()?)?;
    Some((tag >> 3, v, rest))
}
fn fields(mut b: &[u8]) -> Vec<(u64, &[u8])> {
    let mut all = vec![];
    while let Some((n, v, rest)) = field(b) {
        all.push((n, v));
        b = rest;
    }
    all
}
/// The key and the archive in a package, if the key is the one this number was made from. `sum` is SHA-256 in hexadecimal.
// shortcut: the signature is not checked, as it comes from the store over HTTPS. Do that before packages come from elsewhere.
pub fn unpack<'a>(b: &'a [u8], id: &str, sum: impl Fn(&[u8]) -> String) -> Option<(&'a [u8], &'a [u8])> {
    let long = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    if b.get(..4)? != b"Cr24" || long(4)? != 3 {
        return None;
    }
    let (head, zip) = b.get(12..)?.split_at_checked(long(8)?)?;
    // Two kinds of keys; in both of them the key is the first thing.
    let keys = fields(head).into_iter().filter(|f| matches!(f.0, 2 | 3)).filter_map(|f| fields(f.1).into_iter().find(|f| f.0 == 1));
    let key = keys.map(|k| k.1).find(|k| letters(&sum(k)) == id)?;
    Some((key, zip))
}
/// The number of an extension: the first half of the sum, with letters from a to p.
fn letters(hex: &str) -> String {
    hex.chars().take(32).filter_map(|c| c.to_digit(16)).map(|d| (b'a' + d as u8) as char).collect()
}
pub fn base64(b: &[u8]) -> String {
    const ALL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() { ALL[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// What the user should know before they say yes.
#[derive(Clone, Debug, PartialEq)]
pub enum Right {
    Everywhere,
    /// On these sites.
    Sites(String),
    Visits,
    Copied,
    Programs,
    Way,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    /// The small page it shows when it is clicked, and the one with its settings.
    pub popup: Option<String>,
    pub options: Option<String>,
    pub icon: Option<String>,
    pub rights: Vec<Right>,
}
/// A path inside of the extension, and nothing else.
fn inner(v: &Value) -> Option<String> {
    let p = v.as_str()?.trim_start_matches('/');
    (!p.is_empty() && !p.contains(['\\', ':']) && p.split('/').all(|s| s != "..")).then(|| p.into())
}
/// `messages` gives the words of a language. Nothing for one of the old kind, which the engine no longer runs.
pub fn manifest(text: &str, messages: impl Fn(&str) -> Option<String>) -> Option<Manifest> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let version = v["version"].as_str().filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))?;
    if v["manifest_version"].as_u64()? < 3 {
        return None;
    }
    let name = v["name"].as_str()?;
    let name = match name.strip_prefix("__MSG_").and_then(|n| n.strip_suffix("__")) {
        Some(key) => [crate::i18n::tag(), v["default_locale"].as_str().unwrap_or("en")]
            .iter()
            .flat_map(|l| [l.replace('-', "_"), l.split(['-', '_']).next().unwrap_or("").into()])
            .filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
            .find_map(|l| {
                let m: Value = serde_json::from_str(messages(&l)?.trim_start_matches('\u{feff}')).ok()?;
                let (_, w) = m.as_object()?.iter().find(|m| m.0.eq_ignore_ascii_case(key))?;
                Some(w["message"].as_str()?.to_string())
            })
            .unwrap_or_else(|| key.into()),
        None => name.into(),
    };
    let size = |k: &str| k.parse::<u32>().unwrap_or(0);
    let icon = v["icons"].as_object().and_then(|i| i.iter().filter(|i| size(i.0) <= 128).max_by_key(|i| size(i.0))).and_then(|i| inner(i.1));
    Some(Manifest {
        name: name.chars().filter(|c| !c.is_control()).take(80).collect(),
        version: version.into(),
        popup: inner(&v["action"]["default_popup"]),
        options: inner(&v["options_ui"]["page"]).or_else(|| inner(&v["options_page"])),
        icon,
        rights: rights(&v),
    })
}
fn rights(v: &Value) -> Vec<Right> {
    let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect::<Vec<_>>();
    let may = list(&v["permissions"]);
    let has = |any: &[&str]| may.iter().any(|m| any.contains(&m.as_str()));
    let mut sites = list(&v["host_permissions"]);
    sites.extend(v["content_scripts"].as_array().into_iter().flatten().flat_map(|c| list(&c["matches"])));
    let mut hosts: Vec<&str> = sites.iter().filter(|s| *s != "<all_urls>").map(|s| s.split_once("://").map_or(s.as_str(), |s| s.1).split('/').next().unwrap_or("").trim_start_matches("*.")).collect();
    hosts.sort();
    hosts.dedup();
    let all = sites.iter().any(|s| s == "<all_urls>") || hosts.iter().any(|h| !h.contains('.') || h.contains('*')) || has(&["debugger"]);
    [
        all.then_some(Right::Everywhere),
        (!all && !hosts.is_empty()).then(|| Right::Sites(hosts.join(", "))),
        // Who may read every page knows where somebody was.
        (!all && has(&["tabs", "webNavigation", "history", "topSites", "sessions", "webRequest"])).then_some(Right::Visits),
        has(&["clipboardRead"]).then_some(Right::Copied),
        has(&["nativeMessaging"]).then_some(Right::Programs),
        has(&["proxy"]).then_some(Right::Way),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The small page is a tab of its own for the engine, so it would take itself for the tab in front. This tells it which
/// one the user means.
///
/// It also notes how large the page is before its scripts run. Some ask for a size and then fill whatever they got.
pub fn bridge(front: &str) -> String {
    let front = serde_json::to_string(front).unwrap_or_default();
    format!(
        r#"(()=>{{addEventListener('keydown',e=>{{if(e.key==='Escape'&&!e.defaultPrevented)window.close()}});
const note=()=>{{const b=document.body,s=globalThis.lasurSize||[0,0];
if(b&&b.offsetWidth>innerWidth)globalThis.lasurSize=[Math.max(s[0],b.offsetWidth),Math.max(s[1],b.offsetHeight)]}};
document.addEventListener('readystatechange',note);document.addEventListener('DOMContentLoaded',note);document.addEventListener('load',note,true);
const t=globalThis.chrome&&chrome.tabs;if(!t||!t.query)return;const ask=t.query.bind(t),front={front};
const find=async o=>{{if(!o||!o.active&&!o.highlighted)return ask(o||{{}});
const all=(await ask({{}})).filter(x=>!(x.url||'').startsWith(location.origin));
return [...all.filter(x=>x.url===front),...all.sort((a,b)=>(b.lastAccessed||0)-(a.lastAccessed||0))].slice(0,1)}};
t.query=(o,then)=>{{const p=find(o);if(then)p.then(then);else return p}}}})()"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_of_the_store() {
        let id = "eimadpbcbfnmbkopoojfekhnkhdbieeh";
        assert_eq!(store_id(&format!("https://chromewebstore.google.com/detail/dark-reader/{id}?hl=de")), Some(id));
        assert_eq!(store_id(&format!("https://chrome.google.com/webstore/detail/{id}")), Some(id));
        assert_eq!(store_id(&format!("https://chromewebstore.google.com.evil.example/detail/x/{id}")), None);
        assert_eq!(store_id("https://chromewebstore.google.com/category/extensions"), None);
        assert!(newer(r#"<gupdate><app appid="x" status="ok"><updatecheck codebase="https://x" status="ok" version="2.0"/></app></gupdate>"#));
        assert!(!newer(r#"<gupdate><app appid="x" status="ok"><updatecheck status="noupdate"/></app></gupdate>"#));
    }
    #[test]
    fn packages() {
        let sum = |b: &[u8]| if b == b"key" { "0f".repeat(32) } else { "11".repeat(32) };
        let id = "ap".repeat(16);
        let proof = |k: &[u8]| [&[0x12, k.len() as u8 + 2, 0x0a, k.len() as u8], k].concat();
        let head = [proof(b"other"), proof(b"key")].concat();
        let b = [&b"Cr24\x03\0\0\0"[..], &[head.len() as u8, 0, 0, 0], &head, b"PK.."].concat();
        assert_eq!(unpack(&b, &id, sum), Some((&b"key"[..], &b"PK.."[..])));
        assert_eq!(unpack(&b, &"ab".repeat(16), sum), None);
        for n in 0..b.len() {
            unpack(&b[..n], &id, sum);
        }
        assert_eq!(field(&[0x12, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01, 1]), None);
        assert_eq!(["", "M", "Ma", "Man"].map(|s| base64(s.as_bytes())), ["", "TQ==", "TWE=", "TWFu"]);
    }
    #[test]
    fn what_it_may() {
        let of = |t: &str| manifest(t, |l| (l == "en").then(|| r#"{"appname":{"message":"Real"}}"#.into()));
        let m = of(r#"{"manifest_version":3,"name":"__MSG_appName__","default_locale":"en","version":"1.2","action":{"default_popup":"/a/p.html"},"options_page":"../x","icons":{"16":"a.png","128":"b.png","512":"c.png"},
            "permissions":["storage","tabs","nativeMessaging"],"host_permissions":["https://*.a.com/*","*://b.org/x"]}"#)
        .unwrap();
        assert_eq!((m.name.as_str(), m.popup.as_deref(), m.options, m.icon.as_deref()), ("Real", Some("a/p.html"), None, Some("b.png")));
        assert_eq!(m.rights, [Right::Sites("a.com, b.org".into()), Right::Visits, Right::Programs]);
        for all in ["<all_urls>", "https://*/*", "*://*/*", "http://*.com/*"] {
            let m = of(&format!(r#"{{"manifest_version":3,"name":"x","version":"1","content_scripts":[{{"matches":["{all}"]}}]}}"#)).unwrap();
            assert_eq!(m.rights, [Right::Everywhere], "{all}");
        }
        assert_eq!(of(r#"{"manifest_version":2,"name":"x","version":"1"}"#), None);
        assert_eq!(of(r#"{"manifest_version":3,"name":"x","version":"../1"}"#), None);
    }
}
