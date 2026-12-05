use std::path::PathBuf;

pub(crate) fn install_path_key(path: &str) -> String {
    let path = normalize_path_text(path);
    let path = path.canonicalize().unwrap_or(path);
    let text = crate::instance_config_import_paths::path_text(&path);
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
