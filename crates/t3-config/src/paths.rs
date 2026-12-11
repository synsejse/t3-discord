use std::path::PathBuf;

use directories::ProjectDirs;

use crate::ConfigError;

/// Filesystem locations used by the app. All overridable through env vars
/// (`T3_DISCORD_CONFIG`, `T3_DISCORD_DATA_DIR`, `T3_DISCORD_RUNTIME_DIR`), which
/// keeps NixOS/home-manager modules and tests simple.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub database_file: PathBuf,
    pub runtime_dir: PathBuf,
    pub ipc_socket: PathBuf,
}

impl Paths {
    pub fn resolve() -> Result<Self, ConfigError> {
        let dirs = ProjectDirs::from("dev", "t3-discord", "t3-discord").ok_or(ConfigError::NoHome)?;

        let config_file = std::env::var_os("T3_DISCORD_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs.config_dir().join("config.toml"));
        let data_dir = std::env::var_os("T3_DISCORD_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs.data_dir().to_path_buf());
        let runtime_dir = std::env::var_os("T3_DISCORD_RUNTIME_DIR")
            .map(PathBuf::from)
            .or_else(|| dirs.runtime_dir().map(|p| p.to_path_buf()))
            .unwrap_or_else(|| std::env::temp_dir().join("t3-discord"));

        Ok(Self {
            database_file: data_dir.join("t3-discord.sqlite"),
            ipc_socket: runtime_dir.join("t3-discord.sock"),
            config_file,
            data_dir,
            runtime_dir,
        })
    }
}
