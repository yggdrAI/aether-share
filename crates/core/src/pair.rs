//! Two ways to make sure the device is the right one: comparing six digits on both screens, or a secret from a QR code.
//! The digits follow the known "numeric comparison" scheme: the starter commits to its nonce before it sees the other one,
//! so neither side, nor anyone between them, can try values until the digits match.
use crate::engine::{Engine, Event, open};
use crate::proto::{self, Hash, Msg};
use anyhow::{Result, bail};
use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{EndpointAddr, EndpointId};
use std::time::Duration;
use tokio::time::timeout;

const PATIENCE: Duration = Duration::from_secs(120);
const STEP: Duration = Duration::from_secs(15);

fn commit(a: EndpointId, b: EndpointId, nonce: &Hash) -> Hash {
    digest("aether-share/1 pairing commitment", &[a.as_bytes(), b.as_bytes(), nonce])
}
fn code(a: EndpointId, b: EndpointId, na: &Hash, nb: &Hash) -> String {
    let h = digest("aether-share/1 pairing code", &[a.as_bytes(), b.as_bytes(), na, nb]);
    let n = h[..8].iter().fold(0u64, |n, b| n << 8 | u64::from(*b)) % 1_000_000;
    format!("{n:06}")
}
fn digest(context: &str, parts: &[&[u8; 32]]) -> Hash {
    let mut h = blake3::Hasher::new_derive_key(context);
    parts.iter().for_each(|p| {
        h.update(*p);
    });
    *h.finalize().as_bytes()
}

pub async fn start(e: &Engine, peer: EndpointId) -> Result<()> {
    let (conn, mut s, mut r, hello) = open(e, EndpointAddr::new(peer)).await?;
    let mine: Hash = rand::random();
    proto::send(&mut s, &Msg::PairCommit { hash: commit(e.id(), peer, &mine) }).await?;
    let Msg::PairNonce { nonce } = timeout(PATIENCE, proto::recv(&mut r, false)).await?? else { bail!("the other device did not want to pair") };
    proto::send(&mut s, &Msg::PairReveal { nonce: mine }).await?;
    finish(e, conn, s, r, peer, &hello.name, &hello.platform, code(e.id(), peer, &mine, &nonce)).await
}

pub async fn answer(e: &Engine, conn: Connection, mut s: SendStream, mut r: RecvStream, hello: proto::Hello, hash: Hash) -> Result<()> {
    let peer = conn.remote_id();
    let Ok(_one) = e.inner.pairing.try_lock() else { bail!("already pairing") }; // no pile of questions on the screen
    let mine: Hash = rand::random();
    proto::send(&mut s, &Msg::PairNonce { nonce: mine }).await?;
    let Msg::PairReveal { nonce } = timeout(STEP, proto::recv(&mut r, false)).await?? else { bail!("unexpected answer") };
    if commit(peer, e.id(), &nonce) != hash {
        bail!("pairing was tampered with");
    }
    finish(e, conn, s, r, peer, &hello.name, &hello.platform, code(peer, e.id(), &nonce, &mine)).await
}

#[allow(clippy::too_many_arguments)]
async fn finish(e: &Engine, conn: Connection, mut s: SendStream, mut r: RecvStream, peer: EndpointId, name: &str, platform: &str, code: String) -> Result<()> {
    let answer = e.ask_pair(peer, name, code);
    let ok = async {
        let mine = tokio::select! { a = timeout(PATIENCE, answer) => matches!(a, Ok(Ok(true))), _ = conn.closed() => false };
        proto::send(&mut s, &Msg::PairConfirm { ok: mine }).await?;
        let theirs = matches!(timeout(PATIENCE, proto::recv(&mut r, false)).await??, Msg::PairConfirm { ok: true });
        anyhow::Ok(mine && theirs)
    }
    .await
    .unwrap_or(false);
    e.pair_over(peer);
    if ok {
        e.trust(peer, name, platform);
    }
    // The other side ends its stream after it has read our answer. Only then may anybody here hang up, or end the program
    let _ = s.finish();
    let _ = timeout(Duration::from_secs(2), r.read_to_end(1024)).await;
    conn.close(0u32.into(), b"done");
    e.emit(Event::Paired { peer, name: name.into(), ok });
    Ok(())
}

/// With a scanned code: its address proves who the other device is, its secret proves that we saw its screen
pub async fn join(e: &Engine, addr: EndpointAddr, token: [u8; 16]) -> Result<()> {
    let peer = addr.id;
    let (conn, mut s, mut r, hello) = open(e, addr).await?;
    proto::send(&mut s, &Msg::PairToken { token }).await?;
    let ok = matches!(timeout(STEP, proto::recv(&mut r, false)).await??, Msg::PairConfirm { ok: true });
    conn.close(0u32.into(), b"done");
    if !ok {
        bail!("this code was used already or is too old");
    }
    e.trust(peer, &hello.name, &hello.platform);
    e.emit(Event::Paired { peer, name: hello.name, ok });
    Ok(())
}

pub async fn token(e: &Engine, conn: Connection, mut s: SendStream, hello: proto::Hello, token: [u8; 16]) -> Result<()> {
    let ok = e.use_token(&token);
    if ok {
        e.trust(conn.remote_id(), &hello.name, &hello.platform);
    }
    let sent = proto::send(&mut s, &Msg::PairConfirm { ok }).await;
    let _ = s.finish();
    let _ = timeout(Duration::from_secs(5), conn.closed()).await; // the other side hangs up once it has the answer
    if ok {
        e.emit(Event::Paired { peer: conn.remote_id(), name: hello.name, ok });
    }
    sent
}
