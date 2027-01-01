//! Extensions on the disk. Each lies unpacked in a folder of its own, with one below for its version; the engine reads it there.
use smooth_core::ext::{self, Manifest};
use smooth_platform::util::{data_dir, sha256};
use smooth_platform::{pages, web};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone, Debug)]
pub struct Found {
    pub id: String,
    pub dir: PathBuf,
    pub m: Manifest,
}
impl Found {
    fn read(id: &str, dir: PathBuf) -> Option<Found> {
        let text = std::fs::read_to_string(dir.join("manifest.json")).ok()?;
        let m = ext::manifest(&text, |l| std::fs::read_to_string(dir.join("_locales").join(l).join("messages.json")).ok())?;
        Some(Found { id: id.into(), dir, m })
    }
    /// The address of one of its pages.
    pub fn page(&self, path: &str) -> String {
        format!("chrome-extension://{}/{path}", self.id)
    }
    /// From where it was unpacked to the place where it stays.
    pub fn settle(mut self) -> std::io::Result<Found> {
        let to = home().join(&self.id).join(&self.m.version);
        if to != self.dir {
            std::fs::create_dir_all(to.parent().unwrap_or(&to))?;
            if to.exists() {
                std::fs::remove_dir_all(&to)?;
            }
            std::fs::rename(&self.dir, &to)?;
            self.dir = to;
        }
        Ok(self)
    }
    /// Leave only this version.
    pub fn alone(&self) {
        for d in folders(&home().join(&self.id)).into_iter().filter(|d| *d != self.dir) {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
fn home() -> PathBuf {
    data_dir().join("extensions")
}
fn folders(of: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(of).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}
pub fn forget(id: &str) {
    if ext::is_id(id) {
        let _ = std::fs::remove_dir_all(home().join(id));
    }
}
/// What is there, by name.
pub fn all() -> Vec<Found> {
    let mut all: Vec<Found> = folders(&home())
        .into_iter()
        .filter_map(|d| {
            let id = d.file_name()?.to_str().filter(|n| ext::is_id(n))?.to_string();
            folders(&d).into_iter().filter_map(|v| Found::read(&id, v)).next_back()
        })
        .collect();
    all.sort_by_key(|f| f.m.name.to_lowercase());
    all
}
/// Get it from the store. It takes a while, so not on the thread of the window.
pub fn fetch(id: &str) -> Option<Found> {
    let b = web::fetch(&ext::address(id, &pages::version()?, None), 150 << 20, |_| {}).ok()?;
    unpack(id, &b)
}
pub fn unpack(id: &str, b: &[u8]) -> Option<Found> {
    let (key, zip) = ext::unpack(b, id, sha256)?;
    let dir = home().join(format!("new-{id}"));
    let pack = dir.with_extension("zip");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::write(&pack, zip).ok()?;
    // Part of Windows. It does not write beside the folder, whatever the names in the archive say.
    let tar = PathBuf::from(std::env::var_os("SystemRoot")?).join("System32").join("tar.exe");
    let done = std::process::Command::new(tar).arg("-xf").arg(&pack).arg("-C").arg(&dir).creation_flags(CREATE_NO_WINDOW.0).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&pack);
    let found = || {
        // The store puts its own notes in there, which the engine does not want to see.
        let _ = std::fs::remove_dir_all(dir.join("_metadata"));
        let file = dir.join("manifest.json");
        let text = std::fs::read_to_string(&file).ok()?;
        let mut v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        // With its key it keeps its number, wherever it lies.
        v.as_object_mut()?.insert("key".into(), ext::base64(key).into());
        std::fs::write(&file, v.to_string()).ok()?;
        Found::read(id, dir.clone())
    };
    let f = if done { found() } else { None };
    if f.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    f
}
/// Newer versions of what is there.
pub fn updates() -> Vec<Found> {
    let Some(engine) = pages::version() else { return vec![] };
    let newer = |f: &Found| web::get(&ext::address(&f.id, &engine, Some(&f.m.version))).is_ok_and(|a| ext::newer(&a));
    all().iter().filter(|f| newer(f)).filter_map(|f| fetch(&f.id)).collect()
}
