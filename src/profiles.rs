use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[cfg(windows)]
mod windows_password;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsMode {
    VerifyIdentity,
    VerifyCa,
    Required,
    Disabled,
}

impl TlsMode {
    pub const ALL: [Self; 4] = [
        Self::VerifyIdentity,
        Self::VerifyCa,
        Self::Required,
        Self::Disabled,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::VerifyIdentity => "TLS · Verify identity",
            Self::VerifyCa => "TLS · Verify CA",
            Self::Required => "TLS · Required",
            Self::Disabled => "Disabled",
        }
    }

    pub fn verifies_certificate(self) -> bool {
        matches!(self, Self::VerifyIdentity | Self::VerifyCa)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Environment {
    #[default]
    Default,
    Development,
    Staging,
    Production,
}

impl Environment {
    pub const ALL: [Self; 4] = [
        Self::Default,
        Self::Development,
        Self::Staging,
        Self::Production,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Development => "Development",
            Self::Staging => "Staging",
            Self::Production => "Production",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SshConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub identity_file: Option<PathBuf>,
    #[serde(default)]
    pub proxy_jump: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_credential_id: Option<String>,
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 22,
            user: String::new(),
            identity_file: None,
            proxy_jump: String::new(),
            ssh_credential_id: None,
        }
    }
}

fn default_keepalive_secs() -> u16 {
    30
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub database: String,
    // Keep the legacy flag readable by older installations sharing this configuration.
    pub tls: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_mode: Option<TlsMode>,
    pub ca_file: Option<PathBuf>,
    pub credential_id: Option<String>,
    #[serde(default)]
    pub environment: Environment,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<SshConfig>,
    /// Per-connection query timeout override in seconds (None = inherit global preference, Some(0) = no limit).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_timeout_secs: Option<u16>,
    /// Background idle keepalive ping interval in seconds (0 disables keepalive ping).
    #[serde(default = "default_keepalive_secs")]
    pub keepalive_secs: u16,
    /// Automatically reconnect when an idle connection drops.
    #[serde(default = "default_true")]
    pub auto_reconnect: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            id: new_id(),
            name: String::new(),
            host: "127.0.0.1".into(),
            port: 3306,
            user: "root".into(),
            database: String::new(),
            tls: true,
            tls_mode: None,
            ca_file: None,
            credential_id: None,
            environment: Environment::Default,
            read_only: false,
            group: String::new(),
            note: String::new(),
            pinned: false,
            ssh: None,
            query_timeout_secs: None,
            keepalive_secs: default_keepalive_secs(),
            auto_reconnect: true,
        }
    }
}

impl Profile {
    pub fn tls_mode(&self) -> TlsMode {
        self.tls_mode.unwrap_or(if self.tls {
            TlsMode::VerifyIdentity
        } else {
            TlsMode::Disabled
        })
    }

    pub fn set_tls_mode(&mut self, mode: TlsMode) {
        self.tls = mode != TlsMode::Disabled;
        self.tls_mode = Some(mode);
    }
}

pub fn new_id() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

pub fn path() -> PathBuf {
    if let Some(path) = std::env::var_os("DOCKLINE_CONFIG_DIR") {
        return PathBuf::from(path).join("connections.json");
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::home_dir().map(|home| home.join(".config")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("DocklineSQL")
        .join("connections.json")
}

pub fn load() -> Result<Vec<Profile>, String> {
    match fs::read(path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error.to_string()),
    }
}

pub fn save(profiles: &[Profile]) -> Result<(), String> {
    let path = path();
    let bytes = serde_json::to_vec_pretty(profiles).map_err(|error| error.to_string())?;
    write_atomic(&path, &bytes).map_err(|error| error.to_string())
}

pub(super) fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension(format!("{}.{}.tmp", std::process::id(), new_id()));
    fs::create_dir_all(path.parent().expect("configuration path has a directory"))?;
    let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(windows)]
fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new("DocklineSQL", id).map_err(|error| error.to_string())
}

pub fn password(id: &str) -> Result<String, String> {
    #[cfg(windows)]
    return if let Some(path) = windows_password::path(id) {
        match fs::read(path) {
            Ok(bytes) => windows_password::decrypt(&bytes),
            Err(error) => Err(error.to_string()),
        }
    } else {
        entry(id)?.get_password().map_err(|error| error.to_string())
    };

    #[cfg(not(windows))]
    {
        let _ = id;
        Err("Password storage is available on Windows.".into())
    }
}

pub fn store_password(id: &str, password: &str) -> Result<String, String> {
    #[cfg(windows)]
    return match entry(id).and_then(|entry| {
        entry
            .set_password(password)
            .map_err(|err| err.to_string())?;
        let result = match entry.get_password() {
            Ok(stored) if stored == password => Ok(()),
            Ok(_) => Err("Could not verify saved password".into()),
            Err(error) => Err(error.to_string()),
        };
        if result.is_err() {
            let _ = entry.delete_credential();
        }
        result
    }) {
        Ok(()) => Ok(id.into()),
        Err(credential_error) => windows_password::save(id, password).map_err(|local_error| {
            format!(
                "Credential Manager: {credential_error}. Windows encrypted storage: {local_error}"
            )
        }),
    };

    #[cfg(not(windows))]
    {
        let _ = (id, password);
        Err("Password storage is available on Windows.".into())
    }
}

pub fn forget_password(id: &str) -> Result<(), String> {
    #[cfg(windows)]
    return if let Some(path) = windows_password::path(id) {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    } else {
        match entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    };

    #[cfg(not(windows))]
    {
        let _ = id;
        Ok(())
    }
}

pub fn export_profiles_redacted(profiles: &[Profile]) -> Result<String, String> {
    let sanitized: Vec<Profile> = profiles
        .iter()
        .cloned()
        .map(|mut p| {
            p.credential_id = None;
            if let Some(ssh) = &mut p.ssh {
                ssh.ssh_credential_id = None;
            }
            p
        })
        .collect();
    serde_json::to_string_pretty(&sanitized).map_err(|e| e.to_string())
}

pub fn import_profiles_from_file(path: &Path) -> Result<Vec<Profile>, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Could not read file: {e}"))?;
    import_profiles_from_str(&raw)
}

pub fn import_profiles_from_str(raw: &str) -> Result<Vec<Profile>, String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        let mut list: Vec<Profile> =
            serde_json::from_str(trimmed).map_err(|e| format!("Invalid Dockline JSON: {e}"))?;
        for p in &mut list {
            p.id = new_id();
            p.credential_id = None;
            if let Some(ssh) = &mut p.ssh {
                ssh.ssh_credential_id = None;
            }
        }
        return Ok(list);
    }
    if trimmed.starts_with('{') {
        return parse_dbeaver_json(trimmed);
    }
    if trimmed.contains("db.mgmt.Connection") || trimmed.contains("<data grt_format") {
        return parse_workbench_xml(trimmed);
    }
    if trimmed.contains("<Connections") && trimmed.contains("ConnectionName=") {
        return parse_navicat_ncx(trimmed);
    }
    Err("Unrecognized connection export format. Supports Dockline JSON, DBeaver data-sources.json, MySQL Workbench connections.xml, and Navicat .ncx.".into())
}

fn parse_dbeaver_json(raw: &str) -> Result<Vec<Profile>, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("Invalid DBeaver JSON: {e}"))?;
    let Some(conns) = val.get("connections").and_then(|v| v.as_object()) else {
        return Err("DBeaver file missing 'connections' object.".into());
    };
    let mut out = Vec::new();
    for (_key, entry) in conns {
        let provider = entry
            .get("provider")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let driver = entry
            .get("driver")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !provider.contains("mysql")
            && !provider.contains("maria")
            && !driver.contains("mysql")
            && !driver.contains("maria")
        {
            continue;
        }
        let cfg = entry.get("configuration");
        let host = cfg
            .and_then(|c| c.get("host"))
            .and_then(|v| v.as_str())
            .unwrap_or("127.0.0.1")
            .to_owned();
        let port = cfg
            .and_then(|c| c.get("port"))
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
            })
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(3306);
        let user = cfg
            .and_then(|c| c.get("user"))
            .and_then(|v| v.as_str())
            .unwrap_or("root")
            .to_owned();
        let database = cfg
            .and_then(|c| c.get("database"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let name = entry
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{user} @ {host}"));
        let folder = entry
            .get("folder")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let mut profile = Profile {
            id: new_id(),
            name,
            host,
            port,
            user,
            database,
            group: folder,
            ..Profile::default()
        };
        if entry
            .get("read-only")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            profile.read_only = true;
        }
        out.push(profile);
    }
    if out.is_empty() {
        return Err("No MySQL / MariaDB connections found in DBeaver JSON.".into());
    }
    Ok(out)
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn xml_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')?;
    Some(xml_unescape(&tag[start..start + end]))
}

fn parse_workbench_xml(raw: &str) -> Result<Vec<Profile>, String> {
    let mut out = Vec::new();
    let mut search = raw;
    let marker = "struct-name=\"db.mgmt.Connection\"";
    while let Some(pos) = search.find(marker) {
        search = &search[pos + marker.len()..];
        let end = search.find(marker).unwrap_or(search.len());
        let block = &search[..end];
        let extract_key = |k: &str| -> Option<String> {
            let needle = format!("key=\"{k}\">");
            let s = block.find(&needle)? + needle.len();
            let e = block[s..].find("</value>")?;
            Some(xml_unescape(block[s..s + e].trim()))
        };
        let host = extract_key("hostName").unwrap_or_default();
        if host.is_empty() {
            continue;
        }
        let port = extract_key("port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(3306);
        let user = extract_key("userName").unwrap_or_else(|| "root".into());
        let database = extract_key("schema").unwrap_or_default();
        let name = extract_key("name")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{user} @ {host}"));
        let ssh_host_raw = extract_key("sshHost").unwrap_or_default();
        let ssh = if !ssh_host_raw.trim().is_empty() {
            let (shost, sport) = match ssh_host_raw.rsplit_once(':') {
                Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_owned(), p.parse().unwrap()),
                _ => (ssh_host_raw, 22),
            };
            Some(SshConfig {
                enabled: true,
                host: shost,
                port: sport,
                user: extract_key("sshUserName").unwrap_or_else(|| "root".into()),
                identity_file: extract_key("sshKeyFile")
                    .filter(|s| !s.is_empty())
                    .map(PathBuf::from),
                proxy_jump: String::new(),
                ssh_credential_id: None,
            })
        } else {
            None
        };
        out.push(Profile {
            id: new_id(),
            name,
            host,
            port,
            user,
            database,
            ssh,
            ..Profile::default()
        });
    }
    if out.is_empty() {
        return Err("No MySQL Workbench connections found in XML.".into());
    }
    Ok(out)
}

fn parse_navicat_ncx(raw: &str) -> Result<Vec<Profile>, String> {
    let mut out = Vec::new();
    let mut search = raw;
    while let Some(pos) = search.find("<Connection ") {
        search = &search[pos..];
        let Some(end) = search.find('>') else {
            break;
        };
        let tag = &search[..=end];
        search = &search[end + 1..];
        let conn_type = xml_attr(tag, "ConnType").unwrap_or_default();
        if !conn_type.is_empty()
            && !conn_type.eq_ignore_ascii_case("MYSQL")
            && !conn_type.eq_ignore_ascii_case("MARIADB")
        {
            continue;
        }
        let host = xml_attr(tag, "Host").unwrap_or_default();
        if host.is_empty() {
            continue;
        }
        let port = xml_attr(tag, "Port")
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(3306);
        let user = xml_attr(tag, "UserName").unwrap_or_else(|| "root".into());
        let name = xml_attr(tag, "ConnectionName")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{user} @ {host}"));
        let ssh = if xml_attr(tag, "SSH").is_some_and(|v| v.eq_ignore_ascii_case("true")) {
            let shost = xml_attr(tag, "SSH_Host").unwrap_or_default();
            (!shost.is_empty()).then(|| SshConfig {
                enabled: true,
                host: shost,
                port: xml_attr(tag, "SSH_Port")
                    .and_then(|s| s.parse::<u16>().ok())
                    .unwrap_or(22),
                user: xml_attr(tag, "SSH_UserName").unwrap_or_else(|| "root".into()),
                identity_file: None,
                proxy_jump: String::new(),
                ssh_credential_id: None,
            })
        } else {
            None
        };
        out.push(Profile {
            id: new_id(),
            name,
            host,
            port,
            user,
            ssh,
            ..Profile::default()
        });
    }
    if out.is_empty() {
        return Err("No MySQL connections found in Navicat .ncx file.".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_workbench_dbeaver_navicat_and_exports_redacted_json() {
        let p = Profile {
            name: "Prod".into(),
            credential_id: Some("secret-id".into()),
            ..Profile::default()
        };
        let exported = export_profiles_redacted(&[p]).unwrap();
        assert!(!exported.contains("secret-id"));
        let reimported = import_profiles_from_str(&exported).unwrap();
        assert_eq!(reimported.len(), 1);
        assert_eq!(reimported[0].name, "Prod");
        assert!(reimported[0].credential_id.is_none());

        let dbeaver = r#"{"connections":{"mysql-1":{"provider":"mysql","driver":"mysql8","name":"Shop DB","folder":"Work","read-only":true,"configuration":{"host":"10.0.0.5","port":"3307","database":"shop","user":"readonly"}}}}"#;
        let db_list = import_profiles_from_str(dbeaver).unwrap();
        assert_eq!(db_list.len(), 1);
        assert_eq!(db_list[0].host, "10.0.0.5");
        assert_eq!(db_list[0].port, 3307);
        assert!(db_list[0].read_only);
        assert_eq!(db_list[0].group, "Work");

        let wb = r#"<data grt_format="2.0"><value type="object" struct-name="db.mgmt.Connection"><value type="string" key="name">WB Local</value><value type="string" key="hostName">127.0.0.1</value><value type="int" key="port">3306</value><value type="string" key="userName">dev</value><value type="string" key="schema">app</value></value></data>"#;
        let wb_list = import_profiles_from_str(wb).unwrap();
        assert_eq!(wb_list.len(), 1);
        assert_eq!(wb_list[0].name, "WB Local");
        assert_eq!(wb_list[0].database, "app");

        let ncx = r#"<Connections Ver="1.1"><Connection ConnectionName="Nav Prod" ConnType="MYSQL" Host="db.internal" Port="3306" UserName="ops" SSH="true" SSH_Host="bastion" SSH_Port="2222" SSH_UserName="jump" /></Connections>"#;
        let ncx_list = import_profiles_from_str(ncx).unwrap();
        assert_eq!(ncx_list.len(), 1);
        assert_eq!(ncx_list[0].name, "Nav Prod");
        assert_eq!(ncx_list[0].ssh.as_ref().unwrap().port, 2222);
    }

    #[test]
    fn tls_modes_round_trip_with_legacy_profiles() {
        let mut legacy = serde_json::to_value(Profile::default()).unwrap();
        assert!(legacy.get("tls_mode").is_none());
        let profile: Profile = serde_json::from_value(legacy.clone()).unwrap();
        assert_eq!(profile.tls_mode(), TlsMode::VerifyIdentity);
        legacy["tls"] = false.into();
        let profile: Profile = serde_json::from_value(legacy).unwrap();
        assert_eq!(profile.tls_mode(), TlsMode::Disabled);

        for mode in TlsMode::ALL {
            let mut profile = Profile::default();
            profile.set_tls_mode(mode);
            let persisted = serde_json::to_value(&profile).unwrap();
            assert_eq!(persisted["tls"], mode != TlsMode::Disabled);
            let reloaded: Profile = serde_json::from_value(persisted).unwrap();
            assert_eq!(reloaded.tls_mode(), mode);
        }
    }
}
