//! Finding a hub on the local network by Bonjour (`_lskills._tcp`), for
//! clients that don't use the system's own browser (Neovim; iOS uses
//! NWBrowser). Needs only the `browse` feature, not the server.

use crate::SERVICE_TYPE;
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// A hub that answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// The Mac's name, as advertised.
    pub name: String,
    pub hub_id: String,
    /// `host:port` to reach it (IPv4 when it has one).
    pub addr: String,
}

/// The hubs that answer within `wait`, one per hub.
pub fn browse(wait: Duration) -> Result<Vec<Found>, String> {
    let d = mdns_sd::ServiceDaemon::new().map_err(|e| format!("Bonjour: {e}"))?;
    let rx = d.browse(SERVICE_TYPE).map_err(|e| format!("Bonjour: {e}"))?;
    let end = Instant::now() + wait;
    let mut found: BTreeMap<String, Found> = BTreeMap::new();
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let Ok(event) = rx.recv_timeout(left) else { break };
        let mdns_sd::ServiceEvent::ServiceResolved(info) = event else { continue };
        let mut addrs: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
        // IPv4 first (no zone to write), then the rest; loopback last.
        addrs.sort_by_key(|a| (a.is_loopback(), !a.is_ipv4()));
        let Some(ip) = addrs.first() else { continue };
        let host = match ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        let hub_id = info.get_property_val_str("hub").unwrap_or_default().to_string();
        let name = info.get_fullname().trim_end_matches(SERVICE_TYPE).trim_end_matches('.').to_string();
        let key = if hub_id.is_empty() { name.clone() } else { hub_id.clone() };
        found.insert(key, Found { name, hub_id, addr: format!("{host}:{}", info.get_port()) });
    }
    let _ = d.stop_browse(SERVICE_TYPE);
    let _ = d.shutdown();
    Ok(found.into_values().collect())
}
