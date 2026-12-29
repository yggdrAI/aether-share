//! An invitation as a link or QR code: who this device is, where it is, and optionally a secret for pairing once.
use anyhow::{Context, Result, ensure};
use data_encoding::BASE32_NOPAD;
use iroh::EndpointAddr;
use serde::{Deserialize, Serialize};

// Upper case only, so that QR codes can use their compact mode
const PREFIX: &str = "AETHERSHARE:";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Ticket {
    pub version: u8,
    pub addr: EndpointAddr,
    pub name: String,
    pub token: Option<[u8; 16]>,
}

impl Ticket {
    pub fn encode(&self) -> Result<String> {
        Ok(format!("{PREFIX}{}", BASE32_NOPAD.encode(&postcard::to_stdvec(self)?)))
    }
    pub fn decode(s: &str) -> Result<Self> {
        let s = s.trim().to_ascii_uppercase();
        let body = s.strip_prefix(PREFIX).context("this is not an Aether Share code")?;
        ensure!(body.len() < 4096, "code is too long");
        let t: Self = postcard::from_bytes(&BASE32_NOPAD.decode(body.as_bytes()).context("code is damaged")?).context("code is damaged")?;
        ensure!(t.version == 1, "this code needs a newer version of Aether Share");
        Ok(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn there_and_back() {
        let addr = EndpointAddr::new(iroh::SecretKey::generate().public()).with_ip_addr("192.168.1.4:45710".parse().unwrap());
        let t = Ticket { version: 1, addr, name: "Büro".into(), token: Some([7; 16]) };
        let s = t.encode().unwrap();
        assert_eq!(Ticket::decode(&format!(" {} ", s.to_lowercase())).unwrap(), t);
        for bad in ["", "AETHERSHARE:", "AETHERSHARE:!!", "http://x", &s[..s.len() - 9]] {
            assert!(Ticket::decode(bad).is_err(), "{bad}");
        }
    }
}
