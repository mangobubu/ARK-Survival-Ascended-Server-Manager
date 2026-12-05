use super::super::archive::{checked_path, file_crc32};
use crate::instance_file_manager::validate_entry_name;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::value::RawValue;
use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) const RECORD: &str = ".asa-manager-plugin.json";
pub(super) const INFO: &str = "PluginInfo.json";

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PluginInfo {
    full_name: Option<String>,
    version: Option<Box<RawValue>>,
}

impl PluginInfo {
    fn version_text(&self) -> Option<String> {
        // JSON 数字经过浮点转换会把插件作者填写的 1.10 改成 1.1。
        let raw = self.version.as_ref()?.get();
        if raw.starts_with(|c: char| c.is_ascii_digit()) {
            Some(raw.to_owned())
        } else {
            serde_json::from_str::<String>(raw)
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Record {
    pub(super) resource_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) release: Option<PublishedVersion>,
    #[serde(default)]
    pub(super) files: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct PublishedVersion {
    pub(super) version: String,
    pub(super) size: u64,
    pub(super) crc32: u32,
}

impl PublishedVersion {
    fn matches_dll(&self, dir: &Path, folder: &str) -> bool {
        let Ok(path) = checked_path(dir, Path::new(&format!("{folder}.dll"))) else {
            return false;
        };
        let Ok(mut dll) = File::open(path) else {
            return false;
        };
        dll.metadata().is_ok_and(|m| m.len() == self.size)
            && file_crc32(&mut dll).is_ok_and(|crc| crc == self.crc32)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Installed {
    pub(super) folder: String,
    name: String,
    pub(super) version: Option<String>,
    pub(super) resource_id: Option<u64>,
}

pub(super) fn read_json<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<Option<T>, String> {
    let path = checked_path(dir, Path::new(name))?;
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("无法读取 {}：{e}", path.display())),
    };
    let mut text = String::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 2 * 1024 * 1024 {
        return Err(format!("插件元数据 {name} 过大"));
    }
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map(Some)
        .map_err(|e| format!("插件元数据 {name} 格式无效：{e}"))
}

pub(super) fn write_record(dir: &Path, record: &Record) -> Result<(), String> {
    let path = checked_path(dir, Path::new(RECORD))?;
    let mut temp = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut temp, record).map_err(|e| e.to_string())?;
    temp.flush().map_err(|e| e.to_string())?;
    temp.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}

pub(super) fn folder_path(plugins: &Path, folder: &str) -> Result<PathBuf, String> {
    if validate_entry_name(folder)? != folder {
        return Err("插件目录名称无效".into());
    }
    checked_path(plugins, Path::new(folder))
}

pub(super) fn existing(plugins: &Path, folder: &str) -> Result<PathBuf, String> {
    let dir = folder_path(plugins, folder)?;
    let dll = checked_path(&dir, Path::new(&format!("{folder}.dll")))?;
    if !dll.is_file() {
        return Err(format!("未找到已安装插件 {folder} 的同名 DLL，请刷新列表"));
    }
    Ok(dir)
}

pub(super) fn list(plugins: &Path) -> Result<Vec<Installed>, String> {
    let entries = match fs::read_dir(plugins) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("无法扫描实例插件目录：{e}")),
    };
    let mut result = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let Some(folder) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
            continue;
        }
        let Ok(dir) = existing(plugins, &folder) else {
            continue;
        };
        let info = read_json::<PluginInfo>(&dir, INFO)
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut version = info.version_text();
        let name = info
            .full_name
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .unwrap_or(&folder)
            .to_owned();
        let record = read_json::<Record>(&dir, RECORD)
            .ok()
            .flatten()
            .unwrap_or_default();
        // 发布版本可能比 PluginInfo 的数字版本更精确，手动替换 DLL 后不能沿用旧记录。
        if let Some(release) = record.release
            && version.as_deref() != Some(&release.version)
            && release.matches_dll(&dir, &folder)
        {
            version = Some(release.version);
        }
        result.push(Installed {
            folder,
            name,
            version,
            resource_id: record.resource_id,
        });
    }
    result.sort_by_cached_key(|item| item.folder.to_lowercase());
    Ok(result)
}

pub(super) fn check_association(plugins: &Path, id: u64, folder: &str) -> Result<(), String> {
    if let Some(other) = list(plugins)?
        .into_iter()
        .find(|p| p.resource_id == Some(id) && !p.folder.eq_ignore_ascii_case(folder))
    {
        return Err(format!(
            "该资源已关联实例中的插件 {}，请刷新列表",
            other.folder
        ));
    }
    Ok(())
}
