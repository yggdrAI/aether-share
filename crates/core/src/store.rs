//! Everything kept on this device: its key, settings, trusted devices and history. Plain files, written whole and swapped in.
use crate::library::Organize;
use anyhow::{Context, Result, bail};
use iroh::{EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Conflict {
    /// Keep both: the new one becomes "name (1)"
    #[default]
    Rename,
    /// The new one takes the name, the old one becomes "name (1)": nothing is lost
    Overwrite,
    /// Keep the one that is there
    Skip,
}

/// Reaching devices outside the local network. Off unless the person turns it on.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Internet {
    #[default]
    Off,
    /// The public servers of the iroh project help to find the way; if there is none, they pass on encrypted data
    Public,
    /// The same with a relay of one's own
    Relay(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub name: String,
    pub downloads: PathBuf,
    pub conflict: Conflict,
    pub internet: Internet,
    /// Be found, and look for others, on the local network
    pub discovery: bool,
    /// UDP. If it is taken, a free one is used and announced instead.
    pub port: u16,
    /// Files sent at the same time within one transfer
    pub streams: usize,
    /// Transfers running at the same time
    pub parallel: usize,
    /// Bytes a second for sending, 0 for no limit
    pub limit: u64,
    /// How long to keep trying after a connection is lost, in seconds
    pub retry_for: u64,
    /// Sorting what arrives
    pub organize: Organize,
    /// Ask GitHub once a day whether there is a new version. Off unless the person turns it on
    pub check_updates: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            name: device_name(),
            downloads: downloads(),
            conflict: Conflict::Rename,
            internet: Internet::Off,
            discovery: true,
            port: 45710,
            streams: 6,
            parallel: 3,
            limit: 0,
            retry_for: 600,
            organize: Organize::default(),
            check_updates: false,
        }
    }
}

fn device_name() -> String {
    let n = fs::read_to_string("/etc/hostname").ok().or_else(|| std::env::var("COMPUTERNAME").ok()).unwrap_or_default();
    let n = n.trim();
    if n.is_empty() { "My device".into() } else { n.into() }
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map_or_else(|| ".".into(), PathBuf::from)
}

fn downloads() -> PathBuf {
    // user-dirs.dirs holds the folder's name in the person's own language
    let dirs = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home().join(".config"), PathBuf::from).join("user-dirs.dirs");
    let own = fs::read_to_string(dirs).ok().and_then(|t| {
        let v = t.lines().find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR="))?.trim_matches('"').to_string();
        Some(match v.strip_prefix("$HOME/") {
            Some(r) => home().join(r),
            None => PathBuf::from(v),
        })
    });
    own.filter(|p| p.is_absolute()).unwrap_or_else(|| home().join("Downloads"))
}

/// Where the data lives if nothing else is said
pub fn default_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map_or_else(home, PathBuf::from).join("Aether Share")
    } else {
        std::env::var_os("XDG_DATA_HOME").map_or_else(|| home().join(".local/share"), PathBuf::from).join("aether-share")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Peer {
    pub id: EndpointId,
    pub name: String,
    pub platform: String,
    /// Files from it need no confirmation
    #[serde(default)]
    pub auto_accept: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub added: u64,
    #[serde(default)]
    pub seen: u64,
    /// Where it was last reached
    #[serde(default)]
    pub addr: Option<EndpointAddr>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub incoming: bool,
    pub peer: EndpointId,
    pub peer_name: String,
    pub title: String,
    pub files: usize,
    pub bytes: u64,
    pub state: String,
    pub error: Option<String>,
    pub route: String,
    pub started: u64,
    pub ended: u64,
    /// Where received files are, or the text itself is not kept
    pub place: Option<PathBuf>,
}

pub struct Store {
    pub dir: PathBuf,
    _lock: fs::File,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
        }
        // One program for each key: two would answer for each other
        let lock = fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("lock"))?;
        if !fs4::fs_std::FileExt::try_lock_exclusive(&lock)? {
            bail!("Aether Share is running already with the data in {}", dir.display());
        }
        Ok(Self { dir: dir.into(), _lock: lock })
    }

    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        read_json(&self.dir.join(name))
    }
    pub fn save<T: Serialize>(&self, name: &str, v: &T) -> Result<()> {
        write_json(&self.dir.join(name), v)
    }

    pub fn key(&self) -> Result<SecretKey> {
        let p = self.dir.join("device.key");
        match fs::read(&p) {
            Ok(b) => Ok(SecretKey::from_bytes(&b.as_slice().try_into().context("device.key is damaged")?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let k = SecretKey::generate();
                write_private(&p, &k.to_bytes())?;
                Ok(k)
            }
            Err(e) => Err(e).context("cannot read device.key"),
        }
    }
}

pub fn read_json<T: DeserializeOwned>(p: &Path) -> Result<Option<T>> {
    match fs::read(p) {
        Ok(b) => serde_json::from_slice(&b).map(Some).with_context(|| format!("{} is damaged", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("cannot read {}", p.display())),
    }
}
pub fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    write_private(p, &serde_json::to_vec_pretty(v)?)
}
/// Readable by its owner only, from the first moment on; whole or not at all
fn write_private(p: &Path, b: &[u8]) -> Result<()> {
    let tmp = p.with_extension(format!("{:x}.tmp", rand::random::<u64>()));
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let r = o.open(&tmp).and_then(|mut f| f.write_all(b).and_then(|_| f.sync_all())).and_then(|_| fs::rename(&tmp, p));
    if r.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    r.with_context(|| format!("cannot write {}", p.display()))
}
