//! What goes over the wire. Described for other implementations in `docs/PROTOCOL.md`; keep both in step.
use anyhow::{Context, Result, bail, ensure};
use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize};

pub const ALPN: &[u8] = b"aether-share/1";
pub const VERSION: u32 = 1;
/// Largest piece of a file sent, and accepted, at once. Bounds memory together with the number of streams.
pub const MAX_CHUNK: usize = 1 << 20;
/// An offer lists every file, so it may be large; everything else is short.
const MAX_OFFER: usize = 64 << 20;
const MAX_SHORT: usize = 64 << 10;
pub const MAX_ITEMS: usize = 200_000;
pub const MAX_TEXT: usize = 1 << 20;

pub type Hash = [u8; 32];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Hello {
    pub version: u32,
    pub name: String,
    pub platform: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Dir,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Item {
    /// Relative path as separate names, never as one string with separators
    pub path: Vec<String>,
    pub kind: Kind,
    pub size: u64,
    /// Milliseconds since 1970
    pub modified: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Offer {
    /// 32 hex digits, the same for the same files between the same two devices: that is how a transfer resumes
    pub id: String,
    pub items: Vec<Item>,
    pub text: Option<String>,
}

/// How much of a file the receiver has: hashes of its first `offset` bytes, in rising order
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Have {
    pub index: u32,
    pub marks: Vec<(u64, Hash)>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Msg {
    Hello(Hello),
    /// Only measures the connection
    Ping,
    Pong,
    /// Comparing codes: the commitment comes before the other side's nonce, so nobody can search for a matching code
    PairCommit {
        hash: Hash,
    },
    PairNonce {
        nonce: Hash,
    },
    PairReveal {
        nonce: Hash,
    },
    PairConfirm {
        ok: bool,
    },
    /// Pairing with a one-time secret from a QR code or link
    PairToken {
        token: [u8; 16],
    },
    Offer(Offer),
    Accept {
        have: Vec<Have>,
        done: Vec<u32>,
    },
    Decline {
        reason: String,
    },
    /// Verified and in its final place
    FileDone {
        index: u32,
    },
    /// Did not pass verification; send it again from the start
    FileRetry {
        index: u32,
    },
    Pause,
    Resume,
    Cancel,
    /// The receiver cannot go on, for example because the disk is full
    Fail {
        reason: String,
    },
    Complete,
}

pub async fn send(s: &mut SendStream, m: &Msg) -> Result<()> {
    let body = serde_json::to_vec(m)?;
    ensure!(body.len() <= MAX_OFFER, "too many files for one transfer");
    s.write_all(&(body.len() as u32).to_be_bytes()).await?;
    s.write_all(&body).await?;
    Ok(())
}

/// `large` allows the size of an offer
pub async fn recv(r: &mut RecvStream, large: bool) -> Result<Msg> {
    let mut head = [0; 4];
    r.read_exact(&mut head).await?;
    let len = u32::from_be_bytes(head) as usize;
    if len > if large { MAX_OFFER } else { MAX_SHORT } {
        bail!("message of {len} bytes is too long");
    }
    // Grows with what really arrives, so a false length reserves nothing
    let mut body = Vec::with_capacity(len.min(MAX_SHORT));
    while body.len() < len {
        let at = body.len();
        body.resize((at + MAX_SHORT).min(len), 0);
        r.read_exact(&mut body[at..]).await?;
    }
    serde_json::from_slice(&body).context("message not understood")
}

impl Offer {
    pub fn total(&self) -> u64 {
        self.items.iter().fold(0, |a, i| a.saturating_add(i.size))
    }

    pub fn check(&self) -> Result<()> {
        ensure!(self.id.len() == 32 && self.id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()), "bad transfer id");
        ensure!(self.items.len() <= MAX_ITEMS, "too many files");
        ensure!(self.text.as_ref().is_none_or(|t| t.len() <= MAX_TEXT), "text is too long");
        ensure!(self.text.is_some() != !self.items.is_empty(), "either text or files are needed");
        for i in &self.items {
            ensure!((1..=64).contains(&i.path.len()), "bad path");
            ensure!(i.kind == Kind::File || i.size == 0, "a folder has no size");
        }
        ensure!(self.items.iter().try_fold(0u64, |a, i| a.checked_add(i.size)).is_some(), "bad size");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn offer(path: &[&str]) -> Offer {
        Offer { id: "0".repeat(32), text: None, items: vec![Item { path: path.iter().map(|s| s.to_string()).collect(), kind: Kind::File, size: 1, modified: None }] }
    }
    #[test]
    fn offers_are_checked() {
        assert!(offer(&["a"]).check().is_ok());
        assert!(offer(&[]).check().is_err());
        assert!(offer(&["a"; 65]).check().is_err());
        for id in ["", "../../../../../../../../../../aa", &"A".repeat(32), &"0".repeat(33)] {
            assert!(Offer { id: id.into(), ..offer(&["a"]) }.check().is_err(), "{id}");
        }
        let mut o = offer(&["a"]);
        o.items.push(Item { size: u64::MAX, ..o.items[0].clone() });
        assert!(o.check().is_err());
        assert!(Offer { text: Some("x".into()), ..offer(&["a"]) }.check().is_err());
    }
}
