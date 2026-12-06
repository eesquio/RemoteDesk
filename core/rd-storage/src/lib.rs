//! Banco de dados local do RemoteDesk (SQLite).
//!
//! - `authorized_devices`: quem pode acessar ESTE computador (lado Host).
//! - `known_hosts` / `host_addresses`: computadores que ESTE dispositivo
//!   pode acessar (lado Client), com endereços conhecidos.
//! - `event_log`: registro local de conexões e erros. Nunca contém segredos.
//! - `settings`: configurações chave/valor.

use rd_identity::Fingerprint;
use rd_protocol::{Permissions, Platform};
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("erro no banco de dados: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("erro de E/S: {0}")]
    Io(#[from] std::io::Error),
    #[error("dado inválido no banco: {0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, StorageError>;

const SCHEMA_VERSION: i32 = 1;
const MAX_EVENTS: i64 = 5000;

/// Dispositivo autorizado a acessar este computador.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedDevice {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub platform: Platform,
    pub permissions: Permissions,
    /// Acesso sem aprovação manual. Desativado por padrão.
    pub unattended: bool,
    pub paired_at: i64,
    pub last_connected_at: Option<i64>,
}

/// Computador que este dispositivo pode acessar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownHost {
    pub fingerprint: Fingerprint,
    pub name: String,
    pub platform: Platform,
    /// Endereços conhecidos, do mais recente para o mais antigo.
    pub addresses: Vec<String>,
    pub paired_at: i64,
    pub last_connected_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRecord {
    pub ts: i64,
    pub kind: String,
    pub fingerprint: Option<Fingerprint>,
    pub detail: String,
}

pub fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StorageError::Invalid(
                "banco criado por uma versão mais nova do RemoteDesk",
            ));
        }
        if version < 1 {
            conn.execute_batch(
                r#"
                CREATE TABLE IF NOT EXISTS authorized_devices (
                    fingerprint        BLOB PRIMARY KEY,
                    name               TEXT NOT NULL,
                    platform           TEXT NOT NULL,
                    perm_view          INTEGER NOT NULL,
                    perm_control       INTEGER NOT NULL,
                    perm_send_files    INTEGER NOT NULL,
                    perm_receive_files INTEGER NOT NULL,
                    unattended         INTEGER NOT NULL DEFAULT 0,
                    paired_at          INTEGER NOT NULL,
                    last_connected_at  INTEGER
                );
                CREATE TABLE IF NOT EXISTS known_hosts (
                    fingerprint       BLOB PRIMARY KEY,
                    name              TEXT NOT NULL,
                    platform          TEXT NOT NULL,
                    paired_at         INTEGER NOT NULL,
                    last_connected_at INTEGER
                );
                CREATE TABLE IF NOT EXISTS host_addresses (
                    fingerprint  BLOB NOT NULL REFERENCES known_hosts(fingerprint) ON DELETE CASCADE,
                    address      TEXT NOT NULL,
                    last_used_at INTEGER NOT NULL,
                    PRIMARY KEY (fingerprint, address)
                );
                CREATE TABLE IF NOT EXISTS event_log (
                    id          INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts          INTEGER NOT NULL,
                    kind        TEXT NOT NULL,
                    fingerprint BLOB,
                    detail      TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS settings (
                    key   TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                PRAGMA user_version = 1;
                "#,
            )?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------------------------------------------------------------
    // Dispositivos autorizados (lado Host)
    // ---------------------------------------------------------------

    /// Insere ou atualiza (novo pareamento do mesmo dispositivo).
    pub fn upsert_authorized_device(&self, d: &AuthorizedDevice) -> Result<()> {
        self.conn().execute(
            r#"INSERT INTO authorized_devices
               (fingerprint, name, platform, perm_view, perm_control, perm_send_files,
                perm_receive_files, unattended, paired_at, last_connected_at)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
               ON CONFLICT(fingerprint) DO UPDATE SET
                 name = excluded.name, platform = excluded.platform,
                 perm_view = excluded.perm_view, perm_control = excluded.perm_control,
                 perm_send_files = excluded.perm_send_files,
                 perm_receive_files = excluded.perm_receive_files,
                 unattended = excluded.unattended, paired_at = excluded.paired_at"#,
            params![
                &d.fingerprint.as_bytes()[..],
                d.name,
                d.platform.as_str(),
                d.permissions.view_screen,
                d.permissions.control_input,
                d.permissions.send_files,
                d.permissions.receive_files,
                d.unattended,
                d.paired_at,
                d.last_connected_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_authorized_device(&self, fp: &Fingerprint) -> Result<Option<AuthorizedDevice>> {
        self.conn()
            .query_row(
                "SELECT * FROM authorized_devices WHERE fingerprint = ?1",
                params![&fp.as_bytes()[..]],
                row_to_device,
            )
            .optional()?
            .transpose()
    }

    pub fn list_authorized_devices(&self) -> Result<Vec<AuthorizedDevice>> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT * FROM authorized_devices ORDER BY name COLLATE NOCASE")?;
        let rows = stmt.query_map([], row_to_device)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r??);
        }
        Ok(out)
    }

    pub fn set_device_permissions(&self, fp: &Fingerprint, p: Permissions) -> Result<bool> {
        let n = self.conn().execute(
            r#"UPDATE authorized_devices SET perm_view = ?2, perm_control = ?3,
               perm_send_files = ?4, perm_receive_files = ?5 WHERE fingerprint = ?1"#,
            params![
                &fp.as_bytes()[..],
                p.view_screen,
                p.control_input,
                p.send_files,
                p.receive_files
            ],
        )?;
        Ok(n > 0)
    }

    pub fn set_device_unattended(&self, fp: &Fingerprint, enabled: bool) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE authorized_devices SET unattended = ?2 WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..], enabled],
        )?;
        Ok(n > 0)
    }

    pub fn rename_authorized_device(&self, fp: &Fingerprint, name: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE authorized_devices SET name = ?2 WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..], name],
        )?;
        Ok(n > 0)
    }

    /// Remove a autorização. O dispositivo precisará parear novamente.
    pub fn revoke_device(&self, fp: &Fingerprint) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM authorized_devices WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..]],
        )?;
        Ok(n > 0)
    }

    pub fn touch_device_connected(&self, fp: &Fingerprint) -> Result<()> {
        self.conn().execute(
            "UPDATE authorized_devices SET last_connected_at = ?2 WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..], now_unix()],
        )?;
        Ok(())
    }

    // ---------------------------------------------------------------
    // Computadores conhecidos (lado Client)
    // ---------------------------------------------------------------

    pub fn upsert_known_host(
        &self,
        fp: &Fingerprint,
        name: &str,
        platform: Platform,
        address: Option<&str>,
    ) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            r#"INSERT INTO known_hosts (fingerprint, name, platform, paired_at)
               VALUES (?1, ?2, ?3, ?4)
               ON CONFLICT(fingerprint) DO UPDATE SET
                 name = excluded.name, platform = excluded.platform, paired_at = excluded.paired_at"#,
            params![&fp.as_bytes()[..], name, platform.as_str(), now_unix()],
        )?;
        if let Some(addr) = address {
            upsert_address(&tx, fp, addr)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn record_host_address(&self, fp: &Fingerprint, address: &str) -> Result<()> {
        let conn = self.conn();
        upsert_address(&conn, fp, address)
    }

    pub fn touch_host_connected(&self, fp: &Fingerprint) -> Result<()> {
        self.conn().execute(
            "UPDATE known_hosts SET last_connected_at = ?2 WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..], now_unix()],
        )?;
        Ok(())
    }

    pub fn get_known_host(&self, fp: &Fingerprint) -> Result<Option<KnownHost>> {
        let conn = self.conn();
        let base = conn
            .query_row(
                "SELECT fingerprint, name, platform, paired_at, last_connected_at FROM known_hosts WHERE fingerprint = ?1",
                params![&fp.as_bytes()[..]],
                row_to_host,
            )
            .optional()?;
        match base {
            None => Ok(None),
            Some(h) => {
                let mut h = h?;
                h.addresses = load_addresses(&conn, &h.fingerprint)?;
                Ok(Some(h))
            }
        }
    }

    pub fn list_known_hosts(&self) -> Result<Vec<KnownHost>> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT fingerprint, name, platform, paired_at, last_connected_at FROM known_hosts ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], row_to_host)?;
        let mut out = Vec::new();
        for r in rows {
            let mut h = r??;
            h.addresses = load_addresses(&conn, &h.fingerprint)?;
            out.push(h);
        }
        Ok(out)
    }

    pub fn rename_known_host(&self, fp: &Fingerprint, name: &str) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE known_hosts SET name = ?2 WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..], name],
        )?;
        Ok(n > 0)
    }

    pub fn remove_known_host(&self, fp: &Fingerprint) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM known_hosts WHERE fingerprint = ?1",
            params![&fp.as_bytes()[..]],
        )?;
        Ok(n > 0)
    }

    // ---------------------------------------------------------------
    // Registro de eventos
    // ---------------------------------------------------------------

    pub fn log_event(&self, kind: &str, fp: Option<&Fingerprint>, detail: &str) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO event_log (ts, kind, fingerprint, detail) VALUES (?1, ?2, ?3, ?4)",
            params![now_unix(), kind, fp.map(|f| f.as_bytes().to_vec()), detail],
        )?;
        let id = conn.last_insert_rowid();
        if id % 100 == 0 {
            conn.execute("DELETE FROM event_log WHERE id <= ?1", params![id - MAX_EVENTS])?;
        }
        Ok(())
    }

    pub fn recent_events(&self, limit: u32) -> Result<Vec<EventRecord>> {
        let conn = self.conn();
        let mut stmt =
            conn.prepare("SELECT ts, kind, fingerprint, detail FROM event_log ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit], |r| {
            let fp: Option<Vec<u8>> = r.get(2)?;
            Ok(EventRecord {
                ts: r.get(0)?,
                kind: r.get(1)?,
                fingerprint: fp.and_then(|b| Fingerprint::from_slice(&b)),
                detail: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    // ---------------------------------------------------------------
    // Configurações
    // ---------------------------------------------------------------

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

fn upsert_address(conn: &Connection, fp: &Fingerprint, address: &str) -> Result<()> {
    conn.execute(
        r#"INSERT INTO host_addresses (fingerprint, address, last_used_at) VALUES (?1, ?2, ?3)
           ON CONFLICT(fingerprint, address) DO UPDATE SET last_used_at = excluded.last_used_at"#,
        params![&fp.as_bytes()[..], address, now_unix()],
    )?;
    Ok(())
}

fn load_addresses(conn: &Connection, fp: &Fingerprint) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT address FROM host_addresses WHERE fingerprint = ?1 ORDER BY last_used_at DESC, rowid DESC",
    )?;
    let rows = stmt.query_map(params![&fp.as_bytes()[..]], |r| r.get(0))?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn parse_fp(b: Vec<u8>) -> Result<Fingerprint> {
    Fingerprint::from_slice(&b).ok_or(StorageError::Invalid("impressão digital"))
}

fn parse_platform(s: String) -> Result<Platform> {
    Platform::parse(&s).ok_or(StorageError::Invalid("plataforma"))
}

fn row_to_device(r: &Row<'_>) -> rusqlite::Result<Result<AuthorizedDevice>> {
    let fp: Vec<u8> = r.get("fingerprint")?;
    let platform: String = r.get("platform")?;
    let permissions = Permissions {
        view_screen: r.get("perm_view")?,
        control_input: r.get("perm_control")?,
        send_files: r.get("perm_send_files")?,
        receive_files: r.get("perm_receive_files")?,
    };
    let name: String = r.get("name")?;
    let unattended: bool = r.get("unattended")?;
    let paired_at: i64 = r.get("paired_at")?;
    let last_connected_at: Option<i64> = r.get("last_connected_at")?;
    Ok((|| {
        Ok(AuthorizedDevice {
            fingerprint: parse_fp(fp)?,
            name,
            platform: parse_platform(platform)?,
            permissions,
            unattended,
            paired_at,
            last_connected_at,
        })
    })())
}

fn row_to_host(r: &Row<'_>) -> rusqlite::Result<Result<KnownHost>> {
    let fp: Vec<u8> = r.get(0)?;
    let name: String = r.get(1)?;
    let platform: String = r.get(2)?;
    let paired_at: i64 = r.get(3)?;
    let last_connected_at: Option<i64> = r.get(4)?;
    Ok((|| {
        Ok(KnownHost {
            fingerprint: parse_fp(fp)?,
            name,
            platform: parse_platform(platform)?,
            addresses: Vec::new(),
            paired_at,
            last_connected_at,
        })
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(b: u8) -> AuthorizedDevice {
        AuthorizedDevice {
            fingerprint: Fingerprint([b; 32]),
            name: format!("Dispositivo {b}"),
            platform: Platform::Android,
            permissions: Permissions {
                view_screen: true,
                control_input: true,
                ..Permissions::NONE
            },
            unattended: false,
            paired_at: 100,
            last_connected_at: None,
        }
    }

    #[test]
    fn authorized_device_crud_and_revoke() {
        let db = Database::open_in_memory().unwrap();
        let d = device(1);
        db.upsert_authorized_device(&d).unwrap();
        assert_eq!(db.get_authorized_device(&d.fingerprint).unwrap(), Some(d.clone()));
        assert!(db.set_device_unattended(&d.fingerprint, true).unwrap());
        assert!(db.set_device_permissions(&d.fingerprint, Permissions::ALL).unwrap());
        let got = db.get_authorized_device(&d.fingerprint).unwrap().unwrap();
        assert!(got.unattended);
        assert_eq!(got.permissions, Permissions::ALL);
        db.touch_device_connected(&d.fingerprint).unwrap();
        assert!(db.get_authorized_device(&d.fingerprint).unwrap().unwrap().last_connected_at.is_some());
        assert!(db.revoke_device(&d.fingerprint).unwrap());
        assert_eq!(db.get_authorized_device(&d.fingerprint).unwrap(), None);
        assert!(!db.revoke_device(&d.fingerprint).unwrap());
    }

    #[test]
    fn known_hosts_keep_address_history() {
        let db = Database::open_in_memory().unwrap();
        let fp = Fingerprint([7; 32]);
        db.upsert_known_host(&fp, "PC do Pai", Platform::Windows, Some("192.168.0.10:47820"))
            .unwrap();
        db.record_host_address(&fp, "100.64.0.5:47820").unwrap();
        let h = db.get_known_host(&fp).unwrap().unwrap();
        assert_eq!(h.name, "PC do Pai");
        assert_eq!(h.addresses.len(), 2);
        assert_eq!(db.list_known_hosts().unwrap().len(), 1);
        assert!(db.remove_known_host(&fp).unwrap());
        assert!(db.get_known_host(&fp).unwrap().is_none());
    }

    #[test]
    fn persists_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("remotedesk.db");
        {
            let db = Database::open(&path).unwrap();
            db.upsert_authorized_device(&device(3)).unwrap();
            db.set_setting("host.enabled", "true").unwrap();
            db.log_event("pareamento", Some(&Fingerprint([3; 32])), "ok").unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.list_authorized_devices().unwrap().len(), 1);
        assert_eq!(db.get_setting("host.enabled").unwrap().as_deref(), Some("true"));
        assert_eq!(db.recent_events(10).unwrap().len(), 1);
    }
}
