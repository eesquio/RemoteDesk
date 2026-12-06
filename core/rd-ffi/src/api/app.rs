//! Funções chamadas pela interface Flutter.
//!
//! Identidade do dispositivo, computadores cadastrados e dispositivos
//! autorizados. Host: `host.rs`. Cliente e visualizador: `client.rs`.
//!

use anyhow::{anyhow, Context, Result};
use rd_identity::{DeviceIdentity, Fingerprint};
use rd_storage::Database;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub(crate) struct AppState {
    pub(crate) identity: Arc<DeviceIdentity>,
    pub(crate) db: Arc<Database>,
    pub(crate) device_name: String,
    data_dir: PathBuf,
}

static STATE: OnceLock<AppState> = OnceLock::new();

pub(crate) fn state() -> Result<&'static AppState> {
    STATE
        .get()
        .ok_or_else(|| anyhow!("núcleo não inicializado"))
}

#[flutter_rust_bridge::frb(init)]
pub fn init_frb() {
    flutter_rust_bridge::setup_default_user_utils();
}

/// Dados do dispositivo local exibidos em "Meu Computador".
pub struct DeviceInfo {
    pub name: String,
    pub device_id: String,
    pub platform: String,
    pub data_dir: String,
    pub version: String,
}

/// Computador que este dispositivo pode acessar.
pub struct KnownHostView {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub addresses: Vec<String>,
    pub last_connected_at: Option<i64>,
    /// Encontrado agora na rede local (anúncio mDNS com a mesma identidade).
    pub online: bool,
}

/// Dispositivo autorizado a acessar este computador.
pub struct AuthorizedDeviceView {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub view_screen: bool,
    pub control_input: bool,
    pub send_files: bool,
    pub receive_files: bool,
    pub unattended: bool,
    pub last_connected_at: Option<i64>,
}

pub fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// Inicializa identidade e banco de dados na pasta `data_dir`.
/// Pode ser chamada mais de uma vez; as chamadas seguintes reutilizam o estado.
pub fn init_core(data_dir: String) -> Result<DeviceInfo> {
    if STATE.get().is_none() {
        let dir = PathBuf::from(&data_dir);
        std::fs::create_dir_all(&dir).with_context(|| format!("não foi possível criar {data_dir}"))?;
        let identity = load_identity(&dir)?;
        let db = Database::open(&dir.join("remotedesk.db")).context("abrindo banco de dados")?;
        let device_name = db
            .get_setting("device.name")?
            .unwrap_or_else(rd_session::local_device_name);
        let _ = STATE.set(AppState {
            identity: Arc::new(identity),
            db: Arc::new(db),
            device_name,
            data_dir: dir,
        });
    }
    device_info()
}

#[cfg(windows)]
fn load_identity(dir: &std::path::Path) -> Result<DeviceIdentity> {
    DeviceIdentity::load_or_create(&dir.join("device.rdid"), &rd_identity::DpapiProtector)
        .context("carregando identidade do dispositivo")
}

#[cfg(not(windows))]
fn load_identity(_dir: &std::path::Path) -> Result<DeviceIdentity> {
    // A proteção da chave pelo Android Keystore será implementada na Etapa 4.
    // Não há alternativa insegura: sem proteção oficial, nenhuma chave é criada.
    Err(anyhow!(
        "A proteção de chaves no Android ainda não foi implementada (prevista para a versão 0.4.0)."
    ))
}

pub fn device_info() -> Result<DeviceInfo> {
    let s = state()?;
    Ok(DeviceInfo {
        name: s.device_name.clone(),
        device_id: s.identity.fingerprint().short_id(),
        platform: rd_protocol::Platform::current().label().to_string(),
        data_dir: s.data_dir.display().to_string(),
        version: app_version(),
    })
}

pub fn list_known_hosts() -> Result<Vec<KnownHostView>> {
    Ok(state()?
        .db
        .list_known_hosts()?
        .into_iter()
        .map(|h| KnownHostView {
            id: h.fingerprint.short_id(),
            name: h.name,
            platform: h.platform.label().to_string(),
            online: crate::api::client::is_online(&h.fingerprint),
            addresses: h.addresses,
            last_connected_at: h.last_connected_at,
        })
        .collect())
}

pub fn list_authorized_devices() -> Result<Vec<AuthorizedDeviceView>> {
    Ok(state()?
        .db
        .list_authorized_devices()?
        .into_iter()
        .map(|d| AuthorizedDeviceView {
            id: d.fingerprint.short_id(),
            name: d.name,
            platform: d.platform.label().to_string(),
            view_screen: d.permissions.view_screen,
            control_input: d.permissions.control_input,
            send_files: d.permissions.send_files,
            receive_files: d.permissions.receive_files,
            unattended: d.unattended,
            last_connected_at: d.last_connected_at,
        })
        .collect())
}

fn find_device(id: &str) -> Result<Fingerprint> {
    let s = state()?;
    let hits: Vec<Fingerprint> = s
        .db
        .list_authorized_devices()?
        .into_iter()
        .map(|d| d.fingerprint)
        .filter(|fp| fp.short_id() == id)
        .collect();
    match hits.as_slice() {
        [fp] => Ok(*fp),
        _ => Err(anyhow!("dispositivo não encontrado")),
    }
}

/// Revoga a autorização de um dispositivo. Se o acesso remoto estiver ativo,
/// as sessões desse dispositivo são encerradas imediatamente.
pub fn revoke_device(id: String) -> Result<bool> {
    let fp = find_device(&id)?;
    let s = state()?;
    let removed = match crate::api::host::revoke_with_running_host(&fp) {
        Some(r) => r?,
        None => s.db.revoke_device(&fp)?,
    };
    if removed {
        s.db.log_event("dispositivo_revogado", Some(&fp), "via aplicativo")?;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_workspace() {
        assert_eq!(app_version(), "0.3.0");
    }
}
