use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    ark_config::{asa_server_executable, server_binary_dir},
    file_cache::{FileCache, FileStamp},
    models::{ASA_DEDICATED_SERVER_APP_ID, ServerInstance},
    server_log::read_recent_file_text,
};

use super::{
    SERVER_VERSION_SCAN_BYTES,
    parser::{normalize_server_version_value, parse_asa_server_version},
};

pub(crate) fn is_server_log_candidate(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| {
            extension.eq_ignore_ascii_case("log") || extension.eq_ignore_ascii_case("txt")
        })
        .unwrap_or(false)
}

pub(crate) fn server_appmanifest_path(install_path: &Path) -> PathBuf {
    install_path
        .join("steamapps")
        .join(format!("appmanifest_{ASA_DEDICATED_SERVER_APP_ID}.acf"))
}

pub(crate) fn read_installed_server_version(install_path: &Path) -> Option<String> {
    // 安装完成、启动校验时直接读盘，列表展示才复用版本缓存。
    installed_version(install_path, None)
}

fn read_version_file(
    path: &Path,
    cache: Option<&FileCache<String>>,
    read: impl FnOnce() -> Option<String>,
) -> Option<String> {
    match cache {
        Some(cache) => cache.get_or_read(path, FileStamp::read(path)?, read),
        None => read(),
    }
}

fn installed_version(install_path: &Path, cache: Option<&FileCache<String>>) -> Option<String> {
    let executable = asa_server_executable(install_path);
    #[cfg(windows)]
    if let Some(version) = read_version_file(&executable, cache, || {
        super::executable::read_ark_version(&executable)
    }) {
        return Some(version);
    }
    read_known_server_version_file(install_path, cache).or_else(|| {
        let installed_at = executable
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok());
        read_latest_saved_log_server_version(install_path, installed_at)
    })
}

pub(crate) fn with_current_server_version(
    mut instance: ServerInstance,
    cache: &FileCache<String>,
) -> ServerInstance {
    instance.server_version = installed_version(Path::new(&instance.install_path), Some(cache))
        .or_else(|| normalize_server_version_value(&instance.server_version))
        .unwrap_or_default();
    instance
}

fn read_known_server_version_file(
    install_path: &Path,
    cache: Option<&FileCache<String>>,
) -> Option<String> {
    let binary_dir = server_binary_dir(install_path);
    [
        binary_dir.join("ArkAscendedServer.version"),
        binary_dir.join("Build.version"),
        install_path.join("ShooterGame").join("Build.version"),
        install_path.join("version.txt"),
    ]
    .into_iter()
    .find_map(|path| {
        read_version_file(&path, cache, || {
            read_recent_file_text(&path, SERVER_VERSION_SCAN_BYTES)
                .ok()
                .and_then(|content| {
                    let text = content.trim();
                    if text.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                        normalize_server_version_value(text)
                    } else {
                        parse_asa_server_version(text)
                    }
                })
        })
    })
}

fn read_latest_saved_log_server_version(
    install_path: &Path,
    installed_at: Option<SystemTime>,
) -> Option<String> {
    let log_dir = install_path.join("ShooterGame").join("Saved").join("Logs");
    let entries = std::fs::read_dir(log_dir).ok()?;
    let latest = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            if !is_server_log_candidate(&path) {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            if !metadata.is_file() {
                return None;
            }
            Some((metadata.modified().unwrap_or(UNIX_EPOCH), path))
        })
        .max_by_key(|(modified, _)| *modified)
        .filter(|(modified, _)| installed_at.is_none_or(|installed| *modified >= installed))
        .map(|(_, path)| path)?;

    read_recent_file_text(&latest, SERVER_VERSION_SCAN_BYTES)
        .ok()
        .and_then(|content| parse_asa_server_version(&content))
}
