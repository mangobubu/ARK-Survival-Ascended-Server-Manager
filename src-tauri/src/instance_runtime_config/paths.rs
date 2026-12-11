use std::path::{Component, Path, PathBuf};

use crate::{
    ark_config,
    instance_config_import_ini::IniFile,
    instance_config_import_paths::path_text,
    models::ServerInstance,
    path_security::{ensure_instance_entry_inside, resolve_destination},
};

pub(crate) fn ensure_install_path_available(
    instances: &[ServerInstance],
    path: &str,
    current_id: Option<&str>,
    separate_tree: bool,
) -> Result<(), String> {
    let target = PathBuf::from(install_path_key(path));
    if let Some(other) = instances.iter().find(|item| {
        let existing = PathBuf::from(install_path_key(&item.install_path));
        Some(item.id.as_str()) != current_id
            && (target == existing
                || (separate_tree
                    && (target.starts_with(&existing) || existing.starts_with(&target))))
    }) {
        return Err(format!("实例目录已由 {} 使用", other.name));
    }
    Ok(())
}

pub(crate) fn resolve_install_directory(raw: &str) -> Result<PathBuf, String> {
    let path = normalize_path_text(raw);
    if !path.is_absolute()
        || path.file_name().is_none()
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err("请输入实例文件夹的绝对路径".into());
    }
    let resolved = resolve_destination(&path)?;
    if resolved.exists() && !resolved.is_dir() {
        return Err(format!("路径不是文件夹：{raw}"));
    }
    Ok(resolved)
}

pub(crate) fn check_asa_install_directory(root: &Path) -> Result<(), String> {
    let server = ark_config::asa_server_executable(root);
    ensure_instance_entry_inside(root, &server)?;
    if !server.is_file() && server.with_file_name("ShooterGameServer.exe").is_file() {
        return Err("此目录是 ARK: Survival Evolved 服务端，请选择 ASA 安装目录".into());
    }
    let config = ark_config::install_config_dir(root);
    for file in IniFile::ALL {
        ensure_instance_entry_inside(root, &config.join(file.name()))?;
    }
    Ok(())
}

pub(crate) fn install_path_key(path: &str) -> String {
    let path = normalize_path_text(path);
    let path = path.canonicalize().unwrap_or(path);
    let text = path_text(&path);
    if cfg!(windows) {
        text.replace('/', "\\").to_lowercase()
    } else {
        text
    }
}

pub(crate) fn normalize_path_text(path: &str) -> PathBuf {
    PathBuf::from(clean_windows_path_text(path.trim().trim_matches('"')))
}

fn clean_windows_path_text(value: &str) -> String {
    if let Some(rest) = value.strip_prefix("\\\\?\\UNC\\") {
        return format!("\\\\{rest}");
    }
    if let Some(rest) = value.strip_prefix("\\\\?\\") {
        return rest.to_string();
    }
    value.to_string()
}
