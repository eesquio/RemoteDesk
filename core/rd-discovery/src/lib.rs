//! Descoberta de computadores RemoteDesk na rede local (mDNS / DNS-SD).
//!
//! A descoberta **não concede acesso**: apenas mostra quais computadores estão
//! com o acesso remoto ativado. Pareamento e aprovação continuam obrigatórios.
//!
//! Anúncio: serviço `_remotedesk._udp.local.` com TXT `id` (ID curto), `fp`
//! (impressão digital SHA-256), `name` (nome do computador) e `v` (versão do
//! protocolo). O anúncio é feito apenas em interfaces de rede privada (nunca
//! em placas com IP público, como algumas VPNs).

use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tracing::debug;

pub const SERVICE_TYPE: &str = "_remotedesk._udp.local.";

#[derive(Debug, thiserror::Error)]
pub enum DiscoveryError {
    #[error("descoberta na rede local indisponível: {0}")]
    Mdns(String),
}

impl From<mdns_sd::Error> for DiscoveryError {
    fn from(e: mdns_sd::Error) -> Self {
        DiscoveryError::Mdns(e.to_string())
    }
}

/// Desativa no daemon as interfaces cujo IP não é de rede privada.
fn restrict_to_private(daemon: &ServiceDaemon) {
    let _ = daemon.disable_interface(IfKind::IPv6);
    for ip in local_ipv4_addresses() {
        if !rd_protocol::is_private_address(ip) || ip.is_loopback() {
            let _ = daemon.disable_interface(IfKind::Addr(ip));
        }
    }
}

/// Endereços IPv4 das interfaces locais.
fn local_ipv4_addresses() -> Vec<IpAddr> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .map(|i| i.ip())
        .filter(|ip| ip.is_ipv4())
        .collect()
}

/// Anuncia este computador na rede local enquanto existir.
pub struct Advertiser {
    daemon: ServiceDaemon,
    fullname: String,
}

impl Advertiser {
    pub fn start(name: &str, short_id: &str, fingerprint_hex: &str, port: u16) -> Result<Self, DiscoveryError> {
        let daemon = ServiceDaemon::new()?;
        restrict_to_private(&daemon);
        let compact: String = short_id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
        let instance = format!("{} ({})", name, &short_id[..short_id.len().min(9)]);
        let host = format!("rd-{}.local.", compact.to_ascii_lowercase());
        let version = rd_protocol::PROTOCOL_VERSION.to_string();
        let props = [
            ("id", short_id),
            ("fp", fingerprint_hex),
            ("name", name),
            ("v", version.as_str()),
        ];
        let info = ServiceInfo::new(SERVICE_TYPE, &instance, &host, "", port, &props[..])?.enable_addr_auto();
        let fullname = info.get_fullname().to_string();
        daemon.register(info)?;
        debug!(%fullname, "anúncio mDNS iniciado");
        Ok(Self { daemon, fullname })
    }
}

impl Drop for Advertiser {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}

/// Computador encontrado na rede local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredHost {
    pub name: String,
    pub short_id: String,
    pub fingerprint_hex: String,
    pub protocol_version: u16,
    /// Somente endereços de rede privada, IPv4 primeiro.
    pub addresses: Vec<SocketAddr>,
}

struct Entry {
    host: DiscoveredHost,
    seen: Instant,
}

/// Procura computadores RemoteDesk na rede local em segundo plano.
pub struct Browser {
    daemon: ServiceDaemon,
    found: Arc<Mutex<HashMap<String, Entry>>>,
}

impl Browser {
    pub fn start() -> Result<Self, DiscoveryError> {
        let daemon = ServiceDaemon::new()?;
        restrict_to_private(&daemon);
        let rx = daemon.browse(SERVICE_TYPE)?;
        let found: Arc<Mutex<HashMap<String, Entry>>> = Arc::new(Mutex::new(HashMap::new()));
        let map = found.clone();
        std::thread::Builder::new()
            .name("rd-mdns-browse".into())
            .spawn(move || {
                while let Ok(ev) = rx.recv() {
                    match ev {
                        ServiceEvent::ServiceResolved(info) => {
                            let prop = |k: &str| info.txt_properties.get_property_val_str(k).map(str::to_string);
                            let (Some(fp), Some(id)) = (prop("fp"), prop("id")) else { continue };
                            let mut addresses: Vec<SocketAddr> = info
                                .get_addresses()
                                .iter()
                                .map(|a| a.to_ip_addr())
                                .filter(|ip| rd_protocol::is_private_address(*ip) && !ip.is_loopback())
                                .map(|ip| SocketAddr::new(ip, info.port))
                                .collect();
                            if addresses.is_empty() {
                                continue;
                            }
                            addresses.sort_by_key(|a| (a.is_ipv6(), a.ip()));
                            let host = DiscoveredHost {
                                name: prop("name").unwrap_or_else(|| "Computador".into()),
                                short_id: id,
                                fingerprint_hex: fp,
                                protocol_version: prop("v").and_then(|v| v.parse().ok()).unwrap_or(0),
                                addresses,
                            };
                            let mut m = map.lock().unwrap_or_else(|e| e.into_inner());
                            m.insert(info.fullname.clone(), Entry { host, seen: Instant::now() });
                        }
                        ServiceEvent::ServiceRemoved(_, fullname) => {
                            map.lock().unwrap_or_else(|e| e.into_inner()).remove(&fullname);
                        }
                        _ => {}
                    }
                }
            })
            .map_err(|e| DiscoveryError::Mdns(e.to_string()))?;
        Ok(Self { daemon, found })
    }

    /// Computadores encontrados até agora (ordenados por nome).
    pub fn hosts(&self) -> Vec<DiscoveredHost> {
        let m = self.found.lock().unwrap_or_else(|e| e.into_inner());
        let mut v: Vec<DiscoveredHost> = m.values().map(|e| e.host.clone()).collect();
        v.sort_by_key(|h| h.name.to_lowercase());
        v
    }

    /// Há quanto tempo cada computador foi visto (diagnóstico).
    pub fn ages(&self) -> Vec<(String, std::time::Duration)> {
        let m = self.found.lock().unwrap_or_else(|e| e.into_inner());
        m.values().map(|e| (e.host.short_id.clone(), e.seen.elapsed())).collect()
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Anuncia e encontra na rede real desta máquina (multicast local).
    #[test]
    fn advertise_and_discover_on_this_machine() {
        if local_ipv4_addresses()
            .iter()
            .all(|ip| !rd_protocol::is_private_address(*ip) || ip.is_loopback())
        {
            eprintln!("sem interface de rede privada; teste ignorado");
            return;
        }
        let fp = "ab".repeat(32);
        let _ad = Advertiser::start("PC de Teste", "TEST-ABCD-EFGH-IJKL", &fp, 47999).unwrap();
        let browser = Browser::start().unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut found = None;
        while Instant::now() < deadline {
            if let Some(h) = browser.hosts().into_iter().find(|h| h.fingerprint_hex == fp) {
                found = Some(h);
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let h = found.expect("serviço anunciado não foi encontrado");
        assert_eq!(h.name, "PC de Teste");
        assert_eq!(h.short_id, "TEST-ABCD-EFGH-IJKL");
        assert_eq!(h.protocol_version, rd_protocol::PROTOCOL_VERSION);
        assert!(h.addresses.iter().all(|a| a.port() == 47999 && rd_protocol::is_private_address(a.ip())));
        eprintln!("{h:?}");
    }
}
