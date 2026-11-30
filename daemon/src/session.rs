use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use uuid::Uuid;

use crate::error::ProtocolError;

#[derive(Debug, Default)]
struct RegistryInner {
    by_device: HashMap<String, String>,
    by_id: HashMap<String, String>,
}

/// Enforces one active session per device and a global maximum.
#[derive(Debug)]
pub struct SessionRegistry {
    max_sessions: usize,
    inner: Mutex<RegistryInner>,
}

impl SessionRegistry {
    pub fn new(max_sessions: usize) -> Self {
        Self {
            max_sessions: max_sessions.max(1),
            inner: Mutex::new(RegistryInner::default()),
        }
    }

    pub fn begin(self: &Arc<Self>, device_id: &str) -> Result<SessionLease, ProtocolError> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if inner.by_device.contains_key(device_id) {
            return Err(ProtocolError::new(
                "session_exists",
                "device already has an active session",
                true,
            ));
        }
        Self::insert_locked(self, &mut inner, device_id)
    }

    /// Claim a device that still has a lease from a connection that has not
    /// been reaped yet. The new TCP connection wins; the old handler's lease
    /// drop will not disturb the replacement (see SessionLease::drop).
    pub fn begin_replacing(
        self: &Arc<Self>,
        device_id: &str,
    ) -> Result<SessionLease, ProtocolError> {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        if let Some(old) = inner.by_device.remove(device_id) {
            inner.by_id.remove(&old);
        }
        Self::insert_locked(self, &mut inner, device_id)
    }

    fn insert_locked(
        self: &Arc<Self>,
        inner: &mut RegistryInner,
        device_id: &str,
    ) -> Result<SessionLease, ProtocolError> {
        if inner.by_id.len() >= self.max_sessions {
            return Err(ProtocolError::new(
                "too_many_sessions",
                "maximum active sessions reached",
                true,
            ));
        }

        let session_id = Uuid::new_v4().simple().to_string();
        inner
            .by_device
            .insert(device_id.to_owned(), session_id.clone());
        inner.by_id.insert(session_id.clone(), device_id.to_owned());

        Ok(SessionLease {
            registry: Arc::clone(self),
            device_id: device_id.to_owned(),
            session_id,
        })
    }

    pub fn active_count(&self) -> usize {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .by_id
            .len()
    }
}

#[derive(Debug)]
pub struct SessionLease {
    registry: Arc<SessionRegistry>,
    device_id: String,
    session_id: String,
}

impl SessionLease {
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }
}

impl Drop for SessionLease {
    fn drop(&mut self) {
        let mut inner = self
            .registry
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A replacement lease may have taken over this device. Only remove the
        // device mapping if it still points at this lease.
        if inner.by_device.get(&self.device_id).map(String::as_str)
            == Some(self.session_id.as_str())
        {
            inner.by_device.remove(&self.device_id);
        }
        inner.by_id.remove(&self.session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_session_per_device() {
        let registry = Arc::new(SessionRegistry::new(4));
        let lease = registry.begin("dev").unwrap();
        assert!(registry.begin("dev").is_err());
        drop(lease);
        assert!(registry.begin("dev").is_ok());
    }

    #[test]
    fn enforces_global_limit() {
        let registry = Arc::new(SessionRegistry::new(1));
        let _a = registry.begin("a").unwrap();
        assert!(registry.begin("b").is_err());
    }

    #[test]
    fn lease_drop_releases_slot() {
        let registry = Arc::new(SessionRegistry::new(1));
        {
            let _lease = registry.begin("a").unwrap();
            assert_eq!(registry.active_count(), 1);
        }
        assert_eq!(registry.active_count(), 0);
    }
}
