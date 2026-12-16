//! Shared validation for public CA attachments. No local file names or raw
//! certificate data are serialized into status reports or error messages.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use x509_parser::prelude::*;

pub const MAX_FILE: usize = 128 * 1024;
pub const MAX_WIRE: usize = MAX_FILE.div_ceil(3) * 4;
pub const MAX_CERTS: usize = 4;
const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Invalid {
    Format,
    Size,
    Private,
    NotCa,
    Expired,
    Future,
    Count,
    Duplicate,
}

#[derive(Clone)]
pub struct Identity {
    pub name: String,
    pub expires: String,
    pub pin: [u8; 32],
}

#[derive(Clone)]
pub struct Bundle {
    pem: String,
    identities: Vec<Identity>,
}
impl std::fmt::Debug for Bundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bundle")
            .field("count", &self.identities.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub review: [u8; 32],
    pub pins: Vec<[u8; 32]>,
}
impl State {
    pub fn valid(&self) -> bool {
        self.pins.len() <= MAX_CERTS
            && self
                .pins
                .iter()
                .enumerate()
                .all(|(n, p)| !self.pins[..n].contains(p))
    }
    pub fn approval(&self, proxy: Option<&str>, ca: &Bundle) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"hub-apply-ca-v1\0");
        hash.update(self.review);
        hash.update(proxy.unwrap_or_default().as_bytes());
        hash.update([0]);
        hash.update(ca.pem.as_bytes());
        hash.finalize().into()
    }
}

impl Bundle {
    pub fn parse(data: &[u8]) -> Result<Self, Invalid> {
        Self::parse_inner(data, true)
    }

    /// Expired managed anchors still need to be removable. Only accept the
    /// exact encoding originally produced by this module for existing files.
    pub fn stored(data: &[u8]) -> Result<Self, Invalid> {
        let bundle = Self::parse_inner(data, false)?;
        if bundle.pem.as_bytes() != data {
            return Err(Invalid::Format);
        }
        Ok(bundle)
    }
    fn parse_inner(data: &[u8], check_time: bool) -> Result<Self, Invalid> {
        if data.len() > MAX_FILE {
            return Err(Invalid::Size);
        }
        let mut bundle = Self {
            pem: String::new(),
            identities: Vec::new(),
        };
        if data.first() == Some(&0x30) {
            bundle.push(data, check_time)?;
        } else {
            let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
            let mut text = std::str::from_utf8(data)
                .map_err(|_| Invalid::Format)?
                .trim_ascii();
            if text.contains("PRIVATE KEY") {
                return Err(Invalid::Private);
            }
            while !text.is_empty() {
                let body = text.strip_prefix(BEGIN).ok_or(Invalid::Format)?;
                let (block, rest) = body.split_once(END).ok_or(Invalid::Format)?;
                let encoded: Vec<_> = block.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
                let der = STANDARD.decode(encoded).map_err(|_| Invalid::Format)?;
                bundle.push(&der, check_time)?;
                text = rest.trim_ascii_start();
            }
        }
        if bundle.identities.is_empty() {
            return Err(Invalid::Format);
        }
        if bundle.pem.len() > MAX_FILE {
            return Err(Invalid::Size);
        }
        Ok(bundle)
    }
    fn push(&mut self, der: &[u8], check_time: bool) -> Result<(), Invalid> {
        if self.identities.len() >= MAX_CERTS {
            return Err(Invalid::Count);
        }
        let (rest, cert) = parse_x509_certificate(der).map_err(|_| Invalid::Format)?;
        if !rest.is_empty()
            || cert.as_raw() != der
            || cert.signature_algorithm != cert.tbs_certificate.signature
            || cert.extensions_map().is_err()
            || cert
                .extensions()
                .iter()
                .any(|ext| ext.parsed_extension().error().is_some())
        {
            return Err(Invalid::Format);
        }
        if !cert
            .basic_constraints()
            .map_err(|_| Invalid::Format)?
            .is_some_and(|v| v.value.ca)
            || cert
                .key_usage()
                .map_err(|_| Invalid::Format)?
                .is_some_and(|v| !v.value.key_cert_sign())
        {
            return Err(Invalid::NotCa);
        }
        let valid = cert.validity();
        if check_time {
            let now = ASN1Time::now();
            if valid.not_before > now {
                return Err(Invalid::Future);
            }
            if valid.not_after <= now {
                return Err(Invalid::Expired);
            }
        }
        let pin: [u8; 32] = Sha256::digest(der).into();
        if self.identities.iter().any(|v| v.pin == pin) {
            return Err(Invalid::Duplicate);
        }
        let date = valid.not_after.to_datetime();
        let name = cert
            .subject()
            .iter_common_name()
            .next()
            .and_then(|v| v.as_str().ok())
            .unwrap_or("CA")
            .chars()
            .filter(|c| c.is_alphanumeric() || " ._-()".contains(*c))
            .take(64)
            .collect::<String>();
        self.identities.push(Identity {
            pin,
            name: if name.trim().is_empty() {
                "CA".to_string()
            } else {
                name
            },
            expires: format!(
                "{:04}-{:02}-{:02}",
                date.year(),
                date.month() as u8,
                date.day()
            ),
        });
        self.pem.push_str(BEGIN);
        self.pem.push('\n');
        for row in STANDARD.encode(der).as_bytes().chunks(64) {
            self.pem
                .push_str(std::str::from_utf8(row).map_err(|_| Invalid::Format)?);
            self.pem.push('\n');
        }
        self.pem.push_str(END);
        self.pem.push('\n');
        Ok(())
    }
    pub fn identities(&self) -> &[Identity] {
        &self.identities
    }
    pub fn pins(&self) -> Vec<[u8; 32]> {
        self.identities.iter().map(|v| v.pin).collect()
    }
    pub fn pem(&self) -> &str {
        &self.pem
    }
    pub fn wire(&self) -> String {
        STANDARD.encode(&self.pem)
    }
    pub fn from_wire(data: &[u8]) -> Result<Self, Invalid> {
        if data.len() > MAX_WIRE {
            return Err(Invalid::Size);
        }
        let decoded = STANDARD.decode(data).map_err(|_| Invalid::Format)?;
        let bundle = Self::parse(&decoded)?;
        if bundle.pem.as_bytes() != decoded {
            return Err(Invalid::Format);
        }
        Ok(bundle)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_partial_acceptance_of_files_or_encoded_input() {
        for data in [
            b"".as_slice(),
            b"not a certificate",
            b"-----BEGIN CERTIFICATE-----\nABCD\n-----END CERTIFICATE-----",
            b"0\x03\x01\x01\xFF",
        ] {
            assert!(Bundle::parse(data).is_err());
        }
        assert_eq!(
            Bundle::parse(b"-----BEGIN PRIVATE KEY-----").unwrap_err(),
            Invalid::Private
        );
        assert_eq!(
            Bundle::parse(&vec![0; MAX_FILE + 1]).unwrap_err(),
            Invalid::Size
        );
        assert_eq!(
            Bundle::from_wire(&vec![0; MAX_WIRE + 1]).unwrap_err(),
            Invalid::Size
        );
    }
}
