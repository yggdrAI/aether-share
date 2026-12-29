//! What was received, and where it is now. Sorting is a step of its own after a transfer: it only ever moves whole, verified
//! files, never changes one, never takes a name that is in use, and if it fails the file stays where it arrived.
use crate::engine::{Engine, Event};
use crate::names;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Datelike, Local};
use iroh::EndpointId;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};

const MOST: usize = 5000;
const FILE: &str = "received.json";

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Photo,
    Video,
    Music,
    Document,
    Archive,
    /// Can run or install something
    App,
    Folder,
    Other,
}
impl What {
    /// By the ending of the name alone; the content is not looked at
    pub fn of(name: &str) -> Self {
        match ending(name).as_str() {
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "bmp" | "tif" | "tiff" | "svg" | "raw" | "dng" | "cr2" | "cr3" | "nef" | "arw" | "psd" => Self::Photo,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "m4v" | "3gp" | "wmv" | "mpg" | "mpeg" | "mts" => Self::Video,
            "mp3" | "flac" | "wav" | "ogg" | "opus" | "m4a" | "aac" | "wma" | "aiff" | "mid" => Self::Music,
            "pdf" | "doc" | "docx" | "odt" | "rtf" | "txt" | "md" | "xls" | "xlsx" | "ods" | "csv" | "ppt" | "pptx" | "odp" | "epub" | "mobi" | "pages" | "numbers" | "key" => Self::Document,
            "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "iso" => Self::Archive,
            "exe" | "msi" | "msix" | "appx" | "bat" | "cmd" | "com" | "scr" | "pif" | "cpl" | "ps1" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "wsh" | "hta" | "lnk" | "url" | "reg" | "inf" | "jar"
            | "apk" | "apks" | "xapk" | "deb" | "rpm" | "appimage" | "flatpakref" | "desktop" | "run" | "sh" | "bash" | "zsh" | "fish" | "py" | "pl" | "rb" | "dmg" | "pkg" | "app" | "command"
            | "chm" | "scf" | "msc" | "gadget" | "application" => Self::App,
            _ => Self::Other,
        }
    }
    fn folder(self) -> &'static str {
        match self {
            Self::Photo => "Photos",
            Self::Video => "Videos",
            Self::Music => "Music",
            Self::Document => "Documents",
            Self::Archive => "Archives",
            Self::App => "Apps",
            Self::Folder => "Folders",
            Self::Other => "Other",
        }
    }
}
fn ending(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default()
}

/// Everything that is given has to fit; a rule that says nothing fits everything
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Rule {
    /// Chosen by the person; also the category of what it sorts
    pub name: String,
    pub on: bool,
    /// Inside the folder for received files. {type} {device} {year} {month} {day} are filled in
    pub folder: String,
    pub kinds: Vec<What>,
    pub devices: Vec<EndpointId>,
    /// Without the dot
    pub endings: Vec<String>,
    pub contains: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Organize {
    /// Sort by itself when something arrives. Off unless the person turns it on
    pub on: bool,
    /// The first one that fits counts
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub transfer: String,
    pub name: String,
    /// As it was sent, without a number that told it apart in one folder
    pub sent: String,
    pub what: What,
    pub path: PathBuf,
    /// The folder for received files at that time; rules sort inside of it
    pub root: PathBuf,
    /// Where it was before the last move, to put it back
    pub before: Option<PathBuf>,
    pub peer: EndpointId,
    pub peer_name: String,
    /// Inside, for a folder
    pub files: usize,
    pub bytes: u64,
    /// Of a single file, when it arrived
    pub hash: Option<String>,
    pub received: u64,
    /// The rule that sorted it
    pub category: Option<String>,
    /// Why it could not be sorted
    pub note: Option<String>,
}
/// An item as it is right now
#[derive(Clone, Debug, Serialize)]
pub struct Shown {
    #[serde(flatten)]
    pub item: Item,
    pub missing: bool,
    /// May be opened from here, see `Item::opens`
    pub opens: bool,
    /// An earlier item with the same content
    pub same_as: Option<String>,
}
/// What sorting would do
#[derive(Clone, Debug, Serialize)]
pub struct Move {
    pub id: String,
    pub name: String,
    pub from: PathBuf,
    pub to: PathBuf,
    pub rule: String,
}
/// Something that just arrived, in its place
pub(crate) struct Arrived {
    pub path: PathBuf,
    pub sent: String,
    pub folder: bool,
    pub files: usize,
    pub bytes: u64,
    pub hash: Option<String>,
}

impl Rule {
    pub fn check(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty() && self.name.len() <= 100, "a rule needs a name");
        ensure!(self.folder.len() <= 300 && self.folder.split(['/', '\\']).any(|p| !p.trim().is_empty()), "the rule \"{}\" needs a folder", self.name);
        let rest = ["{type}", "{device}", "{year}", "{month}", "{day}"].iter().fold(self.folder.clone(), |s, t| s.replace(t, ""));
        ensure!(!rest.contains(['{', '}']), "the rule \"{}\" uses something in braces that does not exist", self.name);
        Ok(())
    }
    fn fits(&self, i: &Item) -> bool {
        let name = i.name.to_lowercase();
        self.on
            && (self.kinds.is_empty() || self.kinds.contains(&i.what))
            && (self.devices.is_empty() || self.devices.contains(&i.peer))
            && (self.endings.is_empty() || i.what != What::Folder && self.endings.iter().any(|e| e.trim().trim_start_matches('.').eq_ignore_ascii_case(&ending(&name))))
            && name.contains(&self.contains.trim().to_lowercase())
    }
    fn target(&self, i: &Item) -> PathBuf {
        let at = DateTime::from_timestamp(i.received as i64, 0).unwrap_or_default().with_timezone(&Local);
        // Split first: a device called "../x" must stay one name
        inside(&i.root, &self.folder, |p| {
            p.replace("{type}", i.what.folder())
                .replace("{year}", &format!("{:04}", at.year()))
                .replace("{month}", &format!("{:02}", at.month()))
                .replace("{day}", &format!("{:02}", at.day()))
                .replace("{device}", &i.peer_name)
        })
    }
}
/// A folder below `root`, whatever is written in `folder`
fn inside(root: &Path, folder: &str, fill: impl Fn(&str) -> String) -> PathBuf {
    folder.split(['/', '\\']).filter(|p| !p.trim().is_empty()).fold(root.into(), |d, p| d.join(names::clean(fill(p).trim())))
}

fn plan(items: &[Item], rules: &[Rule]) -> Vec<Move> {
    let one = |i: &Item| {
        let r = rules.iter().find(|r| r.fits(i))?;
        let dir = r.target(i);
        let there = i.path.parent() == Some(&dir);
        (!there && fs::symlink_metadata(&i.path).is_ok()).then(|| Move { id: i.id.clone(), name: i.name.clone(), from: i.path.clone(), to: dir, rule: r.name.clone() })
    };
    items.iter().filter_map(one).collect()
}

// ---- moving
fn taken() -> io::Error {
    ErrorKind::AlreadyExists.into()
}
/// Gives `from` the name `to`, only if nothing has that name
fn rename_new(from: &Path, to: &Path, dir: bool) -> io::Result<()> {
    if dir && cfg!(windows) {
        // Windows itself refuses to replace a folder
        return if fs::symlink_metadata(to).is_ok() { Err(taken()) } else { fs::rename(from, to) };
    }
    // An empty one holds the name, so that nothing that appears in between can be overwritten
    if dir {
        fs::create_dir(to)?
    } else {
        drop(OpenOptions::new().write(true).create_new(true).open(to)?)
    }
    fs::rename(from, to).inspect_err(|_| {
        let _ = if dir { fs::remove_dir(to) } else { fs::remove_file(to) };
    })
}
fn numbered(from: &Path, dir: &Path, folder: bool, name: &str) -> Result<PathBuf, io::Error> {
    for n in 0..100_000 {
        let to = dir.join(names::numbered(name, n));
        match rename_new(from, &to, folder) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(taken())
}
/// Moves a file or folder into `dir`, as `name` or the next free one, also to another disk
pub(crate) fn shift(from: &Path, dir: &Path, name: &str) -> Result<PathBuf> {
    let m = fs::symlink_metadata(from).with_context(|| format!("{} is not there any more", from.display()))?;
    ensure!(m.is_file() || m.is_dir(), "{} is not a file or folder", from.display());
    if from.parent() == Some(dir) {
        return Ok(from.into());
    }
    ensure!(!dir.starts_with(from), "a folder cannot be moved into itself");
    fs::create_dir_all(dir).with_context(|| format!("cannot use {}", dir.display()))?;
    match numbered(from, dir, m.is_dir(), name) {
        Ok(p) => Ok(p),
        Err(e) if e.kind() == ErrorKind::CrossesDevices => {
            // Another disk: copy, compare, give it its name, and only then remove the first one
            let tmp = dir.join(format!(".aether-moving-{:x}", rand::random::<u64>()));
            let r = copy(from, &tmp).and_then(|_| numbered(&tmp, dir, m.is_dir(), name).context("cannot create it there"));
            if r.is_err() {
                let _ = remove(&tmp);
            } else {
                remove(from).context("it was copied, but the first one could not be removed")?;
            }
            r
        }
        Err(e) => Err(e).with_context(|| format!("cannot move {name}")),
    }
}
fn copy(from: &Path, to: &Path) -> Result<()> {
    let m = fs::symlink_metadata(from)?;
    if m.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy(&e.path(), &to.join(e.file_name()))?;
        }
        return Ok(());
    }
    ensure!(m.is_file(), "{} is not an ordinary file", from.display());
    fs::copy(from, to)?;
    let f = OpenOptions::new().write(true).open(to)?;
    let _ = m.modified().and_then(|t| f.set_modified(t));
    f.sync_all()?;
    ensure!(hash(from)? == hash(to)?, "the copy of {} differs", from.display());
    Ok(())
}
fn hash(p: &Path) -> Result<blake3::Hash> {
    let (mut f, mut h, mut b) = (File::open(p)?, blake3::Hasher::new(), vec![0; 1 << 20]);
    loop {
        match f.read(&mut b)? {
            0 => return Ok(h.finalize()),
            n => h.update(&b[..n]),
        };
    }
}
fn remove(p: &Path) -> io::Result<()> {
    if fs::symlink_metadata(p)?.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }
}

/// Whether both lead to one file. Windows and Android do not tell A from a
fn one(a: &Path, b: &Path) -> bool {
    a == b || cfg!(any(windows, target_os = "android")) && a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}
/// Something has this place now. An older entry that still claims it would open or delete the wrong file
fn claim(l: &mut Vec<Item>, path: &Path, id: &str) {
    l.retain(|i| i.id == id || !one(&i.path, path));
}

impl Engine {
    fn lib(&self) -> std::sync::MutexGuard<'_, Vec<Item>> {
        self.inner.items.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// One move at a time, so that two cannot work on the same file
    fn moving(&self) -> std::sync::MutexGuard<'_, ()> {
        self.inner.moving.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn keep(&self, change: impl FnOnce(&mut Vec<Item>)) {
        let mut l = self.lib();
        change(&mut l);
        let over = l.len().saturating_sub(MOST);
        l.drain(..over);
        if let Err(e) = self.inner.store.save(FILE, &*l) {
            tracing::error!("{e:#}");
        }
        drop(l);
        self.emit(Event::Items);
    }
    /// Records what arrived, and sorts it if the person wants that. Never fails: the files are safe already
    pub(crate) fn arrived(&self, transfer: &str, peer: EndpointId, peer_name: &str, root: &Path, sort: bool, list: Vec<Arrived>) -> Vec<Item> {
        let _one = self.moving();
        let received = crate::store::now();
        let mut new: Vec<Item> = list
            .into_iter()
            .map(|a| {
                let name = a.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Item {
                    id: format!("{:016x}", rand::random::<u64>()),
                    transfer: transfer.into(),
                    what: if a.folder { What::Folder } else { What::of(&name) },
                    name,
                    sent: a.sent,
                    path: a.path,
                    root: root.into(),
                    before: None,
                    peer,
                    peer_name: peer_name.into(),
                    files: a.files,
                    bytes: a.bytes,
                    hash: a.hash,
                    received,
                    category: None,
                    note: None,
                }
            })
            .collect();
        let o = self.config().organize;
        if sort && o.on {
            for m in plan(&new, &o.rules) {
                if let Some(i) = new.iter_mut().find(|i| i.id == m.id) {
                    match shift(&i.path, &m.to, &i.sent) {
                        Ok(p) => i.settle(p, Some(m.rule)),
                        Err(e) => i.note = Some(format!("Not sorted: {e:#}")),
                    }
                }
            }
        }
        self.keep(|l| {
            new.iter().for_each(|i| claim(l, &i.path, &i.id));
            l.extend(new.iter().cloned());
        });
        new
    }
    /// A file made room for a new one, and got another name
    pub(crate) fn renamed(&self, from: &Path, to: &Path) {
        if self.lib().iter().any(|i| one(&i.path, from)) {
            self.keep(|l| {
                for i in l.iter_mut().filter(|i| one(&i.path, from)) {
                    let (category, note) = (i.category.take(), i.note.take());
                    i.settle(to.into(), category);
                    (i.before, i.note) = (None, note);
                }
            });
        }
    }
    /// Newest first
    pub fn items(&self) -> Vec<Shown> {
        let l = self.lib().clone();
        let mut first: HashMap<String, String> = HashMap::new();
        let mut out: Vec<Shown> = l
            .into_iter()
            .map(|item| {
                let missing = fs::symlink_metadata(&item.path).is_err();
                let same_as = item.hash.clone().filter(|_| item.bytes > 0 && !missing).and_then(|h| match first.get(&h) {
                    Some(id) => Some(id.clone()),
                    None => {
                        first.insert(h, item.id.clone());
                        None
                    }
                });
                let opens = !missing && item.opens();
                Shown { item, missing, opens, same_as }
            })
            .collect();
        out.reverse();
        out
    }
    pub fn item(&self, id: &str) -> Result<Item> {
        self.lib().iter().find(|i| i.id == id).cloned().context("this is not in the list any more")
    }
    /// What these rules would do with everything that is there. Changes nothing
    pub fn preview(&self, rules: &[Rule]) -> Result<Vec<Move>> {
        rules.iter().try_for_each(Rule::check)?;
        let l = self.lib().clone();
        Ok(plan(&l, rules))
    }
    /// Sorts these by the rules that are set. Gives back how many were moved, and what went wrong
    pub fn sort(&self, ids: &[String]) -> (usize, Vec<String>) {
        let _one = self.moving();
        let l: Vec<Item> = self.lib().iter().filter(|i| ids.contains(&i.id)).cloned().collect();
        let (mut done, mut bad) = (vec![], vec![]);
        for m in plan(&l, &self.config().organize.rules) {
            let sent = l.iter().find(|i| i.id == m.id).map_or(m.name.as_str(), |i| &i.sent);
            match shift(&m.from, &m.to, sent) {
                Ok(p) => done.push((m, p)),
                Err(e) => bad.push(format!("{}: {e:#}", m.name)),
            }
        }
        let n = done.len();
        self.keep(|l| {
            for (m, p) in done {
                claim(l, &p, &m.id);
                if let Some(i) = l.iter_mut().find(|i| i.id == m.id) {
                    i.settle(p, Some(m.rule));
                }
            }
        });
        (n, bad)
    }
    /// `folder`: a full path, or one inside the folder for received files
    pub fn move_item(&self, id: &str, folder: &Path) -> Result<PathBuf> {
        let _one = self.moving();
        let i = self.item(id)?;
        let dir = if folder.is_absolute() { folder.into() } else { inside(&i.root, &folder.to_string_lossy(), |p| p.to_string()) };
        let p = shift(&i.path, &dir, &i.sent)?;
        let q = p.clone();
        self.keep(|l| {
            claim(l, &q, id);
            l.iter_mut().filter(|i| i.id == id).for_each(|i| i.settle(q.clone(), None));
        });
        Ok(p)
    }
    /// Undoes the last move
    pub fn put_back(&self, id: &str) -> Result<PathBuf> {
        let _one = self.moving();
        let i = self.item(id)?;
        let Some(dir) = i.before.as_ref().and_then(|b| b.parent()) else { bail!("it was not moved") };
        let p = shift(&i.path, dir, &i.sent)?;
        if let Some(old) = i.path.parent().filter(|d| *d != i.root && d.starts_with(&i.root)) {
            let _ = fs::remove_dir(old); // only goes if sorting left it empty
        }
        let q = p.clone();
        self.keep(|l| {
            claim(l, &q, id);
            for i in l.iter_mut().filter(|i| i.id == id) {
                i.settle(q.clone(), None);
                i.before = None;
            }
        });
        Ok(p)
    }
    /// Takes it off the list, and with `delete` also from the disk, for good
    pub fn remove_item(&self, id: &str, delete: bool) -> Result<()> {
        let _one = self.moving();
        let i = self.item(id)?;
        if delete && let Err(e) = remove(&i.path) {
            ensure!(e.kind() == ErrorKind::NotFound, "cannot delete {}: {e}", i.name);
        }
        self.keep(|l| l.retain(|i| i.id != id));
        Ok(())
    }
    /// The files stay
    pub fn clear_items(&self) {
        self.keep(Vec::clear);
    }
}
impl Item {
    /// Only kinds that are known to be looked at, not run. Everything else is shown in its folder, where the system can warn
    pub fn opens(&self) -> bool {
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.path.is_dir() && self.what == What::Folder || self.path.is_file() && matches!(What::of(&name), What::Photo | What::Video | What::Music | What::Document | What::Archive)
    }
    fn settle(&mut self, path: PathBuf, category: Option<String>) {
        if path != self.path {
            self.before = Some(std::mem::replace(&mut self.path, path));
        }
        self.name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        (self.category, self.note) = (category, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(name: &str, root: &Path) -> Item {
        let id = iroh::SecretKey::generate().public();
        Item {
            id: name.into(),
            transfer: "t".into(),
            name: name.into(),
            sent: name.into(),
            what: What::of(name),
            path: root.join(name),
            root: root.into(),
            before: None,
            peer: id,
            peer_name: "../Anna's phone".into(),
            files: 1,
            bytes: 1,
            hash: None,
            received: 1_750_000_000,
            category: None,
            note: None,
        }
    }
    fn rule(folder: &str) -> Rule {
        Rule { name: "r".into(), on: true, folder: folder.into(), ..Rule::default() }
    }
    #[test]
    fn rules_fit_what_they_say() {
        let i = item("Beach.JPG", Path::new("/r"));
        assert!(rule("x").fits(&i) && !Rule { on: false, ..rule("x") }.fits(&i));
        assert!(Rule { kinds: vec![What::Photo], endings: vec![".jpg".into()], contains: "BEACH".into(), devices: vec![i.peer], ..rule("x") }.fits(&i));
        for r in [
            Rule { kinds: vec![What::Video], ..rule("x") },
            Rule { endings: vec!["png".into()], ..rule("x") },
            Rule { contains: "city".into(), ..rule("x") },
            Rule { devices: vec![iroh::SecretKey::generate().public()], ..rule("x") },
        ] {
            assert!(!r.fits(&i), "{r:?}");
        }
    }
    #[test]
    fn rules_stay_inside_the_folder() {
        let i = item("a.jpg", Path::new("/r"));
        assert_eq!(rule("{type}/{year}/{month}").target(&i), Path::new("/r/Photos/2025/06"));
        assert_eq!(rule("From {device}").target(&i), Path::new("/r/From .._Anna's phone"));
        for f in ["../../etc", "/etc/x", "..\\..\\x", "{device}/..", "C:\\x", "a/./b"] {
            let t = rule(f).target(&i);
            assert!(t.starts_with("/r") && t.components().all(|c| !matches!(c, std::path::Component::ParentDir)), "{f}: {t:?}");
        }
        assert!(rule("").check().is_err() && rule(" / ").check().is_err() && rule("{home}").check().is_err() && rule("{type}/x").check().is_ok());
    }
    #[test]
    fn moving_never_overwrites() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a"), d.path().join("b"));
        fs::create_dir_all(a.join("dir/sub")).unwrap();
        fs::create_dir_all(b.join("dir")).unwrap();
        fs::write(a.join("x.txt"), "new").unwrap();
        fs::write(b.join("x.txt"), "old").unwrap();
        fs::write(b.join("dir/keep"), "old").unwrap();
        assert_eq!(shift(&a.join("x.txt"), &b, "x.txt").unwrap(), b.join("x (1).txt"));
        assert_eq!((fs::read_to_string(b.join("x.txt")).unwrap(), fs::read_to_string(b.join("x (1).txt")).unwrap()), ("old".into(), "new".into()));
        assert!(shift(&a.join("dir"), &a.join("dir/sub"), "dir").is_err());
        assert_eq!(shift(&a.join("dir"), &b, "dir").unwrap(), b.join("dir (1)"));
        assert!(b.join("dir/keep").exists() && b.join("dir (1)/sub").exists() && !a.join("dir").exists());
        assert!(shift(&a.join("gone"), &b, "gone").is_err());
        assert_eq!(shift(&b.join("x.txt"), &b, "x.txt").unwrap(), b.join("x.txt"));
        copy(&b.join("dir"), &a.join("copied")).unwrap(); // what happens between two disks
        assert_eq!(fs::read_to_string(a.join("copied/keep")).unwrap(), "old");
    }
}
