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
}

impl Default for SshConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 22,
            user: String::new(),
            identity_file: None,
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
