//! Looks for a newer version on GitHub, and fetches it if the person says so. Nothing here installs anything.
//! What is fetched has to be listed in a file of checksums that carries the project's signature. The key for that is not
//! on GitHub: nobody who gets into the account can hand out a version that the owner has not signed.
use crate::engine::{Engine, Event};
use anyhow::{Context, Result, ensure};
use data_encoding::HEXLOWER;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/yggdrAI/aether-share";
pub const PAGE: &str = "https://github.com/yggdrAI/aether-share/releases/latest";
const KEY: &str = "14a4c912c236e3a6e9a81acc90a2dfd3dc82e829cb3fd615c8f201351fa77c02";
const SUMS: &str = "SHA256SUMS";
/// No package is anywhere near that large
const MOST: u64 = 1 << 30;

#[derive(Clone, Debug, Serialize)]
pub struct Release {
    pub version: String,
    /// As written on GitHub: text, not to be trusted as HTML
    pub notes: String,
    pub page: String,
    pub published: String,
    /// Bytes to fetch; nothing if there is no package for this kind of installation
    pub size: Option<u64>,
    #[serde(skip)]
    files: Vec<Asset>,
}
#[derive(Clone, Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}
#[derive(Deserialize)]
struct Answer {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    #[default]
    Idle,
    Checking,
    Loading {
        done: u64,
    },
    /// Fetched and verified; waits for the person
    Ready {
        path: PathBuf,
    },
    Failed {
        why: String,
    },
}
#[derive(Clone, Debug, Default, Serialize)]
pub struct Update {
    /// When GitHub answered last, 0 for never
    pub checked: u64,
    /// Newer than this one
    pub release: Option<Release>,
    pub now: Step,
}
/// Where to ask, whom to believe, and which package fits this installation
#[derive(Clone)]
pub struct Source {
    pub api: String,
    pub key: String,
    /// The end of the package's name, such as "windows-x64-setup.exe"
    pub package: Option<String>,
    pub version: String,
    /// Whether this program can show a new version to somebody. The command line cannot, and never asks by itself
    pub watch: bool,
    /// The network costs money by the byte: look, but fetch only when asked to
    pub metered: bool,
}
impl Default for Source {
    fn default() -> Self {
        Self { api: API.into(), key: KEY.into(), package: None, version: env!("CARGO_PKG_VERSION").into(), watch: false, metered: false }
    }
}

fn number(v: &str) -> Option<[u64; 3]> {
    let mut p = v.trim_start_matches('v').split('.').map(|n| n.parse().ok());
    let v = [p.next()??, p.next()??, p.next()??];
    p.next().is_none().then_some(v)
}
/// The checksum of `file`, if the list is genuine and belongs to this version
fn listed(sums: &[u8], signature: &[u8], key: &str, version: &str, file: &str) -> Result<String> {
    let key: [u8; 32] = HEXLOWER.decode(key.as_bytes()).ok().and_then(|k| k.try_into().ok()).context("the key is damaged")?;
    let signature: [u8; 64] = signature.try_into().ok().context("the signature is damaged")?;
    let signature = iroh::Signature::from_bytes(&signature);
    iroh::PublicKey::from_bytes(&key)?.verify(sums, &signature).ok().context("the signature is not from Aether Share. Do not install this version by hand either")?;
    let text = std::str::from_utf8(sums)?;
    // Otherwise an old, genuine version with known holes could be passed off as this one
    ensure!(text.lines().next() == Some(&format!("# aether-share {version}")), "the checksums belong to another version");
    let sum = text.lines().filter_map(|l| l.split_once("  ")).find(|l| l.1 == file).context("the package is not in the list of checksums")?.0;
    ensure!(sum.len() == 64, "the list of checksums is damaged");
    Ok(sum.to_lowercase())
}

impl Engine {
    pub fn update(&self) -> Update {
        self.news().clone()
    }
    fn news(&self) -> std::sync::MutexGuard<'_, Update> {
        self.inner.update.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn source(&self) -> Source {
        self.inner.source.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
    pub fn set_source(&self, s: Source) {
        *self.inner.source.lock().unwrap_or_else(|e| e.into_inner()) = s;
    }
    pub fn set_metered(&self, on: bool) {
        self.inner.source.lock().unwrap_or_else(|e| e.into_inner()).metered = on;
    }
    fn step(&self, s: Step) {
        self.news().now = s;
        self.emit(Event::Update);
    }
    fn web(&self) -> Result<reqwest::Client> {
        let s = self.source();
        let b = reqwest::Client::builder().tls_backend_preconfigured(self.tls()).user_agent("aether-share").connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30));
        // Tests ask a server on this computer
        Ok(b.https_only(!s.api.starts_with("http://127.0.0.1:")).build()?)
    }

    /// Asks GitHub, which sees this device's IP address and nothing else about it
    pub async fn check_update(&self) -> Result<()> {
        let Ok(_one) = self.inner.updating.try_lock() else { return Ok(()) };
        self.step(Step::Checking);
        match self.look().await {
            Ok(r) => {
                if r.is_none() {
                    // This is the newest: the package it came from is of no use any more
                    let _ = tokio::fs::remove_dir_all(self.updates()).await;
                }
                let mut n = self.news();
                // What was fetched already stays ready
                let ready = r.as_ref().filter(|r| r.size.is_some()).and_then(|r| self.package(r)).map(|p| self.updates().join(p)).filter(|p| p.is_file());
                *n = Update { checked: crate::store::now(), release: r, now: ready.map_or(Step::Idle, |path| Step::Ready { path }) };
                drop(n);
                self.emit(Event::Update);
                Ok(())
            }
            Err(e) => {
                self.step(Step::Failed { why: format!("{e:#}") });
                Err(e)
            }
        }
    }
    async fn look(&self) -> Result<Option<Release>> {
        let s = self.source();
        let r = self.web()?.get(format!("{}/releases/latest", s.api)).header("Accept", "application/vnd.github+json").send().await.context("GitHub cannot be reached. Is this device online?")?;
        match r.status().as_u16() {
            404 => anyhow::bail!("GitHub shows no released version of Aether Share"),
            403 | 429 => anyhow::bail!("GitHub wants a break from this network. Try again in an hour"),
            _ => {}
        }
        let a: Answer = serde_json::from_slice(&small(r, 4 << 20).await?).context("GitHub's answer cannot be read")?;
        let (new, own) = (number(&a.tag_name).context("the version's name cannot be read")?, number(&s.version).context("no version")?);
        if new <= own {
            return Ok(None);
        }
        let version = a.tag_name.trim_start_matches('v').to_string();
        let mut r = Release { version, notes: a.body.unwrap_or_default(), page: a.html_url, published: a.published_at.unwrap_or_default(), size: None, files: a.assets };
        ensure!(r.page.starts_with("https://github.com/") || s.api.starts_with("http://127.0.0.1:"), "the page is somewhere else");
        r.size = self.package(&r).and_then(|n| r.files.iter().find(|f| f.name == n)).map(|f| f.size);
        Ok(Some(r))
    }
    fn package(&self, r: &Release) -> Option<String> {
        self.source().package.map(|p| format!("aether-share-{}-{p}", r.version))
    }
    fn updates(&self) -> PathBuf {
        self.inner.store.dir.join("updates")
    }

    /// Fetches the package and verifies it. It is not installed
    pub async fn load_update(&self) -> Result<PathBuf> {
        let _one = self.inner.updating.try_lock().ok().context("this is going on already")?;
        self.step(Step::Loading { done: 0 });
        match self.fetch().await {
            Ok(path) => {
                self.step(Step::Ready { path: path.clone() });
                Ok(path)
            }
            Err(e) => {
                self.step(Step::Failed { why: format!("{e:#}") });
                Err(e)
            }
        }
    }
    async fn fetch(&self) -> Result<PathBuf> {
        let r = self.news().release.clone().context("look for a new version first")?;
        let name = self.package(&r).context("there is no package for this kind of installation")?;
        let file = |n: &str| r.files.iter().find(|f| f.name == n).with_context(|| format!("{n} is missing in this version"));
        let (package, sums, signature) = (file(&name)?.clone(), file(SUMS)?.clone(), file(&format!("{SUMS}.sig"))?.clone());
        ensure!(package.size <= MOST, "the package is too large");
        let web = self.web()?;
        let get = async |a: &Asset| web.get(&a.browser_download_url).send().await.and_then(|r| r.error_for_status()).context("the download does not start");
        let (sums, signature) = (small(get(&sums).await?, 1 << 20).await?, small(get(&signature).await?, 1024).await?);
        let sum = listed(&sums, &signature, &self.source().key, &r.version, &name)?;

        let dir = self.updates();
        tokio::fs::create_dir_all(&dir).await?;
        let to = dir.join(&name);
        if checksum(&to).await.is_ok_and(|s| s == sum) {
            return Ok(to);
        }
        // Older ones are of no use any more
        let mut old = tokio::fs::read_dir(&dir).await?;
        while let Some(f) = old.next_entry().await? {
            let _ = tokio::fs::remove_file(f.path()).await;
        }
        let part = dir.join("new.part");
        let got = async {
            let (mut web, mut f, mut done, mut told) = (get(&package).await?, tokio::fs::File::create(&part).await?, 0u64, 0u64);
            while let Some(b) = web.chunk().await.context("the connection was lost")? {
                done += b.len() as u64;
                ensure!(done <= package.size, "more came than was announced");
                f.write_all(&b).await.context("cannot write. Is the disk full?")?;
                if done - told >= 1 << 19 {
                    told = done;
                    self.step(Step::Loading { done });
                }
            }
            f.sync_all().await?;
            drop(f);
            ensure!(checksum(&part).await? == sum, "the package is damaged or was changed on the way");
            tokio::fs::rename(&part, &to).await?;
            Ok(())
        };
        if let Err(e) = got.await {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(e);
        }
        Ok(to)
    }
    /// The verified package, checked once more right before it is used
    pub async fn ready_update(&self) -> Result<PathBuf> {
        let Step::Ready { path } = self.update().now else { anyhow::bail!("fetch the new version first") };
        // After a restart, only the signature says what the file has to be
        let again = self.load_update().await?;
        ensure!(again == path, "the new version changed. Look at it again");
        Ok(path)
    }
    /// The installation did not work: says why, and leaves everything as it was
    pub fn update_failed(&self, why: String) {
        self.step(Step::Failed { why });
    }
    /// Looks if a day has passed, and fetches what is new. Does nothing if the person switched that off
    pub async fn stay_new(&self) -> Result<()> {
        let s = self.source();
        if !s.watch || !self.config().auto_update {
            return Ok(());
        }
        if crate::store::now().saturating_sub(self.update().checked) > 24 * 3600 {
            self.check_update().await?;
        }
        let u = self.update();
        if !s.metered && u.release.is_some_and(|r| r.size.is_some()) && matches!(u.now, Step::Idle | Step::Failed { .. }) {
            self.load_update().await?;
        }
        Ok(())
    }
    pub(crate) async fn daily(self) {
        let wait = |s| tokio::time::sleep(Duration::from_secs(s));
        tokio::select! { _ = wait(20) => {}, _ = self.stopping() => return }
        loop {
            // After a failure not at once again: a damaged package would be fetched over and over
            let pause = tokio::select! { r = self.stay_new() => if r.is_ok() { 60 } else { 3600 }, _ = self.stopping() => return };
            tokio::select! { _ = wait(pause) => {}, _ = self.stopping() => return }
        }
    }
}

async fn small(mut r: reqwest::Response, most: usize) -> Result<Vec<u8>> {
    ensure!(r.status().is_success(), "GitHub answers {}", r.status());
    let mut out = vec![];
    while let Some(b) = r.chunk().await.context("the connection was lost")? {
        ensure!(out.len() + b.len() <= most, "the answer is too large");
        out.extend_from_slice(&b);
    }
    Ok(out)
}
async fn checksum(p: &Path) -> Result<String> {
    let p = p.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let (mut f, mut h) = (std::fs::File::open(p)?, Sha256::new());
        let mut b = vec![0; 1 << 20];
        loop {
            match std::io::Read::read(&mut f, &mut b)? {
                0 => return Ok(HEXLOWER.encode(&h.finalize())),
                n => h.update(&b[..n]),
            }
        }
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_have_an_order() {
        assert!(number("v0.10.0") > number("0.9.9") && number("1.0.0") > number("v0.99.0"));
        assert!(["", "1", "1.2", "1.2.3.4", "1.2.x", "v1.2.3-beta"].iter().all(|v| number(v).is_none()));
    }
    #[test]
    fn only_signed_lists_count() {
        let k = iroh::SecretKey::generate();
        let key = HEXLOWER.encode(k.public().as_bytes());
        let list = format!("# aether-share 1.2.3\n{}  aether-share-1.2.3-x.exe\n", "a".repeat(64));
        let s = k.sign(list.as_bytes()).to_bytes();
        assert_eq!(listed(list.as_bytes(), &s, &key, "1.2.3", "aether-share-1.2.3-x.exe").unwrap(), "a".repeat(64));
        assert!(listed(list.as_bytes(), &s, &key, "1.2.4", "aether-share-1.2.3-x.exe").is_err(), "an old list for a new version");
        assert!(listed(list.as_bytes(), &s, &key, "1.2.3", "other.exe").is_err());
        assert!(listed(list.replace('a', "b").as_bytes(), &s, &key, "1.2.3", "aether-share-1.2.3-x.exe").is_err());
        assert!(listed(list.as_bytes(), &s, KEY, "1.2.3", "aether-share-1.2.3-x.exe").is_err(), "somebody else's signature");
        assert!(listed(list.as_bytes(), &s[..63], &key, "1.2.3", "aether-share-1.2.3-x.exe").is_err());
        assert!(iroh::PublicKey::from_bytes(&HEXLOWER.decode(KEY.as_bytes()).unwrap().try_into().unwrap()).is_ok());
    }
}
