use std::{
    collections::HashMap,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use hmac::{Hmac, Mac};
use sha2::Sha256;
use uuid::Uuid;

type HmacSha256 = Hmac<Sha256>;

pub const AUTH_WINDOW_SECS: u64 = 30;
const REPLAY_TTL_SECS: i64 = 24 * 60 * 60;

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn generate_nonce() -> String {
    Uuid::new_v4().simple().to_string()
}

pub fn timestamp_fresh(timestamp: i64, now: i64) -> bool {
    now.abs_diff(timestamp) <= AUTH_WINDOW_SECS
}

pub fn compute_hmac(
    psk: &[u8],
    device_id: &str,
    server_nonce: &str,
    client_nonce: &str,
    timestamp: i64,
) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(psk).expect("HMAC accepts keys of any length");
    let material = format!("{device_id}{server_nonce}{client_nonce}{timestamp}");
    mac.update(material.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

pub fn verify_hmac(
    psk: &[u8],
    device_id: &str,
    server_nonce: &str,
    client_nonce: &str,
    timestamp: i64,
    provided_hex: &str,
) -> bool {
    let Ok(provided) = hex::decode(provided_hex) else {
        return false;
    };
    let mut mac = HmacSha256::new_from_slice(psk).expect("HMAC accepts keys of any length");
    let material = format!("{device_id}{server_nonce}{client_nonce}{timestamp}");
    mac.update(material.as_bytes());
    mac.verify_slice(&provided).is_ok()
}

#[derive(Debug, Default)]
pub struct ReplayCache {
    entries: Mutex<HashMap<(String, String), i64>>,
}

impl ReplayCache {
    /// Returns false if this `(device_id, server_nonce)` was already used.
    pub fn check_and_insert(&self, device_id: &str, server_nonce: &str, now: i64) -> bool {
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        entries.retain(|_, seen| now.saturating_sub(*seen) <= REPLAY_TTL_SECS);
        let key = (device_id.to_owned(), server_nonce.to_owned());
        if entries.contains_key(&key) {
            return false;
        }
        entries.insert(key, now);
        true
    }

    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_roundtrip() {
        let psk = b"correct horse battery staple";
        let mac = compute_hmac(psk, "dev", "server", "client", 1_700_000_000);
        assert!(verify_hmac(
            psk,
            "dev",
            "server",
            "client",
            1_700_000_000,
            &hex::encode(mac)
        ));
    }

    #[test]
    fn hmac_rejects_wrong_device() {
        let psk = b"secret";
        let mac = compute_hmac(psk, "dev", "server", "client", 1);
        assert!(!verify_hmac(
            psk,
            "other",
            "server",
            "client",
            1,
            &hex::encode(mac)
        ));
    }

    #[test]
    fn timestamp_window() {
        assert!(timestamp_fresh(1_000, 1_030));
        assert!(timestamp_fresh(1_000, 970));
        assert!(!timestamp_fresh(1_000, 1_031));
    }

    #[test]
    fn replay_is_rejected() {
        let cache = ReplayCache::default();
        assert!(cache.check_and_insert("dev", "nonce", 1_000));
        assert!(!cache.check_and_insert("dev", "nonce", 1_000));
        assert!(cache.check_and_insert("other", "nonce", 1_000));
    }

    #[test]
    fn nonce_is_unique_and_hexish() {
        let a = generate_nonce();
        let b = generate_nonce();
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
