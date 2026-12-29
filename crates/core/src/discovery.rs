//! Finding devices on the local network: mDNS/DNS-SD, and a small UDP broadcast for networks that drop multicast.
//! Both only give hints about where a device might be. Who it really is, is proven by its key when connecting.
use anyhow::Result;
use iroh::EndpointId;
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use serde::{Deserialize, Serialize};
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;
use tokio::sync::mpsc;
use tokio_util::task::AbortOnDropHandle;

const SERVICE: &str = "_aethershare._udp.local.";
pub const BEACON_PORT: u16 = 45711;
/// Rare on purpose: a question at the start finds everybody, this only refreshes
const BEACON_EVERY: Duration = Duration::from_secs(60);
pub const BEACON_LOST: Duration = Duration::from_secs(150);

#[derive(Clone, Debug)]
pub enum Found {
    Here { id: EndpointId, name: String, platform: String, addrs: Vec<SocketAddr>, via: Via },
    Gone { id: EndpointId, via: Via },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    Mdns,
    Broadcast,
}

#[derive(Serialize, Deserialize, Clone)]
struct Beacon {
    aether: u8,
    id: EndpointId,
    name: String,
    platform: String,
    port: u16,
    /// "Who is there?": the answer goes to the asker alone
    ask: bool,
}

pub struct Me {
    pub id: EndpointId,
    pub name: String,
    pub platform: String,
    pub port: u16,
    pub port6: u16,
}

pub struct Discovery {
    mdns: Option<ServiceDaemon>,
    beacon: Option<Arc<UdpSocket>>,
    me: Beacon,
    _tasks: Vec<AbortOnDropHandle<()>>,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        if let Some(d) = &self.mdns {
            let _ = d.shutdown(); // says goodbye, so others see it at once
        }
    }
}

/// Addresses that only exist inside this computer would mislead others
fn useful(ip: &IpAddr) -> bool {
    !ip.is_loopback() && !ip.is_unspecified() && !ip.is_multicast()
}

impl Discovery {
    /// Either way may fail on its own, for example without a network; the other still works
    pub fn start(me: Me, tx: mpsc::Sender<Found>) -> Self {
        let mut tasks = vec![];
        let name: String = me.name.chars().take(60).collect();
        let ask = Beacon { aether: 1, id: me.id, name, platform: me.platform.clone(), port: me.port, ask: true };
        let mdns = match start_mdns(&me, tx.clone()) {
            Ok((d, t)) => {
                tasks.push(t);
                Some(d)
            }
            Err(e) => {
                tracing::warn!("mDNS is not available: {e:#}");
                None
            }
        };
        let beacon = match start_beacon(ask.clone(), tx) {
            Ok((s, t)) => {
                tasks.extend(t);
                Some(s)
            }
            Err(e) => {
                tracing::warn!("broadcast discovery is not available: {e:#}");
                None
            }
        };
        Self { mdns, beacon, me: ask, _tasks: tasks }
    }

    /// Asks everybody again now
    pub async fn refresh(&self) {
        if let Some(s) = &self.beacon {
            shout(s, &self.me).await;
        }
    }

    /// Asks one address, for networks that pass on neither multicast nor broadcast
    pub async fn ask(&self, ip: IpAddr) -> Result<()> {
        let s = self.beacon.as_ref().ok_or_else(|| anyhow::anyhow!("discovery is switched off"))?;
        s.send_to(&serde_json::to_vec(&self.me)?, (ip, BEACON_PORT)).await?;
        Ok(())
    }
}

fn start_mdns(me: &Me, tx: mpsc::Sender<Found>) -> Result<(ServiceDaemon, AbortOnDropHandle<()>)> {
    let d = ServiceDaemon::new()?;
    let id = me.id.to_string();
    let short = &id[..20];
    let name: String = me.name.chars().take(60).collect();
    let port6 = me.port6.to_string();
    let txt = [("v", "1"), ("id", id.as_str()), ("n", name.as_str()), ("p", me.platform.as_str()), ("p6", port6.as_str())];
    let info = ServiceInfo::new(SERVICE, short, &format!("aether-{short}.local."), "", me.port, &txt[..])?.enable_addr_auto();
    let events = d.browse(SERVICE)?;
    d.register(info)?;
    let own = me.id;
    let task = tokio::spawn(async move {
        let mut names: HashMap<String, EndpointId> = HashMap::new();
        while let Ok(e) = events.recv_async().await {
            let found = match e {
                ServiceEvent::ServiceResolved(s) => {
                    let get = |k| s.get_property_val_str(k);
                    let Some(id) = get("id").and_then(|i| i.parse::<EndpointId>().ok()).filter(|i| *i != own) else { continue };
                    if names.len() < 512 {
                        names.insert(s.get_fullname().to_string(), id);
                    }
                    let port6 = get("p6").and_then(|p| p.parse().ok()).unwrap_or(s.get_port());
                    let addrs = s.get_addresses().iter().map(|a| a.to_ip_addr()).filter(useful).filter(|a| !link_local(a)).map(|a| SocketAddr::new(a, if a.is_ipv4() { s.get_port() } else { port6 }));
                    Found::Here { id, name: short_text(get("n").unwrap_or("?")), platform: short_text(get("p").unwrap_or("")), addrs: addrs.take(16).collect(), via: Via::Mdns }
                }
                ServiceEvent::ServiceRemoved(_, full) => match names.remove(&full) {
                    Some(id) => Found::Gone { id, via: Via::Mdns },
                    None => continue,
                },
                _ => continue,
            };
            if tx.send(found).await.is_err() {
                return;
            }
        }
    });
    Ok((d, AbortOnDropHandle::new(task)))
}

/// fe80:: needs the interface it belongs to, which another device cannot tell us
fn link_local(ip: &IpAddr) -> bool {
    matches!(ip, IpAddr::V6(a) if a.is_unicast_link_local())
}

pub(crate) fn short_text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(60).collect()
}

fn start_beacon(ask: Beacon, tx: mpsc::Sender<Found>) -> Result<(Arc<UdpSocket>, Vec<AbortOnDropHandle<()>>)> {
    let s = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    s.set_reuse_address(true)?;
    #[cfg(unix)]
    s.set_reuse_port(true)?;
    s.set_broadcast(true)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::from((Ipv4Addr::UNSPECIFIED, BEACON_PORT)).into())?;
    let s = Arc::new(UdpSocket::from_std(s.into())?);
    let (talk, listen, tell) = (s.clone(), s.clone(), Beacon { ask: false, ..ask.clone() });
    let speaker = tokio::spawn(async move {
        shout(&talk, &ask).await;
        tokio::time::sleep(Duration::from_millis(700)).await;
        shout(&talk, &ask).await; // Wi-Fi loses broadcasts easily
        loop {
            tokio::time::sleep(BEACON_EVERY).await;
            shout(&talk, &ask).await;
        }
    });
    let hearer = tokio::spawn(async move {
        let mut buf = [0; 1024];
        let mut answered: HashMap<IpAddr, Instant> = HashMap::new();
        loop {
            let Ok((n, from)) = listen.recv_from(&mut buf).await else {
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            };
            let Ok(b) = serde_json::from_slice::<Beacon>(&buf[..n]) else { continue };
            if b.aether != 1 || b.id == tell.id || b.port == 0 {
                continue;
            }
            if b.ask {
                // One answer a second for each address, so that nobody can use this to flood somebody else
                answered.retain(|_, t| t.elapsed() < Duration::from_secs(1));
                if answered.len() < 256
                    && answered.insert(from.ip(), Instant::now()).is_none()
                    && let Ok(m) = serde_json::to_vec(&tell)
                {
                    let _ = listen.send_to(&m, from).await;
                }
            }
            let f = Found::Here { id: b.id, name: short_text(&b.name), platform: short_text(&b.platform), addrs: vec![SocketAddr::new(from.ip(), b.port)], via: Via::Broadcast };
            if tx.send(f).await.is_err() {
                return;
            }
        }
    });
    Ok((s, vec![AbortOnDropHandle::new(speaker), AbortOnDropHandle::new(hearer)]))
}

async fn shout(s: &UdpSocket, b: &Beacon) {
    let Ok(m) = serde_json::to_vec(b) else { return };
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = &i.addr
            && let (false, Some(to)) = (a.ip.is_loopback(), a.broadcast)
        {
            let _ = s.send_to(&m, (to, BEACON_PORT)).await;
        }
    }
}
