use super::super::archive::checked_path;
use super::{
    catalog::MAX_ZIP,
    installed::{self, INFO, RECORD, Record},
};
use crate::instance_file_manager::validate_entry_name;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use tempfile::TempDir;
use zip::ZipArchive;

pub(super) fn check_cancel(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err("插件操作已取消".into())
    } else {
        Ok(())
    }
}

struct Entry {
    path: PathBuf,
    directory: bool,
}

fn entries<R: Read + Seek>(zip: &mut ZipArchive<R>) -> Result<Vec<Entry>, String> {
    if zip.len() > 8192 {
        return Err("插件包文件数超过限制".into());
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    let mut entries = Vec::new();
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.replace('\\', "/");
        let directory = name.ends_with('/');
        let name = name.strip_suffix('/').unwrap_or(&name);
        let mut path = PathBuf::new();
        for part in name.split('/') {
            if validate_entry_name(part)? != part || part.eq_ignore_ascii_case(RECORD) {
                return Err(format!("插件包路径无效：{name}"));
            }
            path.push(part);
        }
        if file.is_symlink()
            || !matches!(
                file.unix_mode().unwrap_or(0) & 0o170000,
                0 | 0o040000 | 0o100000
            )
            || !names.insert(name.to_lowercase())
        {
            return Err("插件包包含链接、特殊文件或重复路径".into());
        }
        total = total.saturating_add(file.size());
        if total > 512 * 1024 * 1024 {
            return Err("插件解压大小超过 512 MiB".into());
        }
        entries.push(Entry { path, directory });
    }
    Ok(entries)
}

fn main_dll(files: &[Entry]) -> Result<&Path, String> {
    let dlls: Vec<_> = files
        .iter()
        .filter(|entry| {
            !entry.directory
                && entry
                    .path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
        })
        .map(|entry| entry.path.as_path())
        .collect();
    if dlls.len() == 1 {
        return Ok(dlls[0]);
    }
    let manifests: HashSet<_> = files
        .iter()
        .filter(|entry| {
            !entry.directory
                && entry
                    .path
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case(INFO))
        })
        .filter_map(|entry| entry.path.parent())
        .collect();
    let mut counts = HashMap::new();
    for dll in &dlls {
        *counts.entry(dll.parent().unwrap()).or_insert(0usize) += 1;
    }
    let mut candidates = Vec::new();
    for &dll in &dlls {
        let parent = dll.parent().unwrap();
        let named_folder = parent
            .file_name()
            .zip(dll.file_stem())
            .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
        if named_folder || (manifests.contains(parent) && counts[&parent] == 1) {
            candidates.push(dll);
        }
    }
    if let [dll] = candidates.as_slice() {
        return Ok(dll);
    }
    Err("无法确定唯一插件主 DLL，请按资源说明选择单个 ASA 插件的 ZIP 安装包".into())
}

fn file_key(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/").to_lowercase()
}

fn same_asa_plugin_name(left: &str, right: &str) -> bool {
    fn base(lower: &str) -> &str {
        lower
            .strip_suffix("asa")
            .map(|name| name.trim_end_matches([' ', '-', '_']))
            .filter(|name| !name.is_empty())
            .unwrap_or(lower)
    }
    base(&left.to_ascii_lowercase()) == base(&right.to_ascii_lowercase())
}

fn user_data(path: &Path) -> bool {
    if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(INFO))
    {
        return false;
    }
    let key = file_key(path);
    let ext = key.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    matches!(
        ext,
        "json"
            | "ini"
            | "cfg"
            | "toml"
            | "yaml"
            | "yml"
            | "db"
            | "sqlite"
            | "sqlite3"
            | "lic"
            | "key"
            | "pem"
    ) || key
        .split('/')
        .any(|p| matches!(p, "config" | "configs" | "data" | "database" | "licenses"))
        || key
            .split('/')
            .next_back()
            .is_some_and(|name| name.starts_with("license"))
}

fn preserve_local(
    old: &Path,
    staged: &Path,
    relative: &Path,
    previous: &Record,
    cancel: &AtomicBool,
) -> Result<(), String> {
    for entry in fs::read_dir(old.join(relative)).map_err(|e| e.to_string())? {
        check_cancel(cancel)?;
        let entry = entry.map_err(|e| e.to_string())?;
        let path = relative.join(entry.file_name());
        if relative.as_os_str().is_empty()
            && [RECORD, INFO]
                .iter()
                .any(|name| entry.file_name().eq_ignore_ascii_case(name))
        {
            continue;
        }
        let source = checked_path(old, &path)?;
        let target = staged.join(&path);
        if source.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            preserve_local(old, staged, &path, previous, cancel)?;
        } else if source.is_file() {
            let key = file_key(&path);
            // 排队中的热更新 DLL 会在启动时覆盖刚安装的新 DLL。
            if key.ends_with(".dll.arkapi") && staged.join(path.with_extension("")).is_file() {
                continue;
            }
            if user_data(&path) || (!target.exists() && !previous.files.contains(&key)) {
                fs::copy(&source, &target)
                    .map_err(|e| format!("无法保留 {}：{e}", path.display()))?;
            }
        }
    }
    Ok(())
}

trait ZipReader: Read + Seek {}
impl<T: Read + Seek> ZipReader for T {}

pub(super) struct Package {
    zip: ZipArchive<Box<dyn ZipReader>>,
    files: Vec<Entry>,
    dll: PathBuf,
}

// 批量分发只打开一个文件句柄、校验一次目录。各实例仍在自己的卷上暂存与提交。
pub(super) fn prepare(reader: impl Read + Seek + 'static) -> Result<Package, String> {
    let reader: Box<dyn ZipReader> = Box::new(reader);
    let mut zip = ZipArchive::new(reader)
        .map_err(|_| "无法读取 ZIP。请在资源官网获取单个 ASA 插件的 ZIP 安装包。")?;
    let files = entries(&mut zip)?;
    let dll = main_dll(&files)?.to_owned();
    Ok(Package { zip, files, dll })
}

#[cfg(test)]
pub(super) fn install<R: Read + Seek + 'static>(
    reader: R,
    plugins: &Path,
    expected: Option<&str>,
    resource_id: Option<u64>,
    published_version: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String, String> {
    install_prepared(
        &mut prepare(reader)?,
        plugins,
        expected,
        resource_id,
        published_version,
        false,
        cancel,
    )
}

pub(super) fn install_prepared(
    package: &mut Package,
    plugins: &Path,
    expected: Option<&str>,
    resource_id: Option<u64>,
    published_version: Option<&str>,
    update_matching: bool,
    cancel: &AtomicBool,
) -> Result<String, String> {
    check_cancel(cancel)?;
    let Package { zip, files, dll } = package;
    let dll = dll.as_path();
    let prefix = dll.parent().unwrap();
    let name = dll
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or("插件 DLL 名称无效")?;
    let target = installed::folder_path(plugins, name)?;
    // 仅直接批量导入允许自动更新同名插件。existing 仍会核对同名 DLL 和路径。
    let expected = if update_matching && expected.is_none() && target.is_dir() {
        Some(name)
    } else {
        expected
    };
    let renamed_from = expected.filter(|old| !old.eq_ignore_ascii_case(name));
    if let Some(old) = renamed_from
        && !same_asa_plugin_name(old, name)
    {
        return Err(format!("安装包中的 {name} 与所选插件目录 {old} 不匹配"));
    }
    let original = expected
        .map(|folder| installed::existing(plugins, folder))
        .transpose()?;
    if (original.is_none() || renamed_from.is_some())
        && target.try_exists().map_err(|e| e.to_string())?
    {
        if let Some(old) = renamed_from {
            return Err(format!(
                "新版插件目录 {name} 已存在，无法迁移 {old}。请核对这两个目录。"
            ));
        }
        return Err(format!(
            "目录 {name} 已存在。请从对应的已安装插件执行更新。"
        ));
    }
    let mut previous = if let Some(old) = &original {
        installed::read_json(old, RECORD)?.unwrap_or_default()
    } else {
        Record::default()
    };
    if resource_id
        .zip(previous.resource_id)
        .is_some_and(|(new, old)| new != old)
    {
        return Err("所选插件目录已关联其他资源".into());
    }
    let resource_id = resource_id.or(previous.resource_id);
    if let Some(id) = resource_id {
        installed::check_association(plugins, id, expected.unwrap_or(name))?;
    }
    if let Some(old) = renamed_from {
        // 手动安装也有这些旧版程序文件。保留配置时跳过它们，避免带入旧 DLL 或排队中的热更新。
        for extension in ["dll", "dll.arkapi", "pdb"] {
            previous
                .files
                .insert(format!("{old}.{extension}").to_lowercase());
        }
    }
    fs::create_dir_all(plugins).map_err(|e| format!("无法创建插件目录：{e}"))?;
    let stage = TempDir::new_in(plugins.parent().unwrap()).map_err(|e| e.to_string())?;
    let staged = stage.path().join("new");
    fs::create_dir(&staged).map_err(|e| e.to_string())?;
    let mut managed = BTreeSet::new();
    let mut release = None;
    for (index, entry) in files.iter().enumerate() {
        check_cancel(cancel)?;
        let Ok(relative) = entry.path.strip_prefix(prefix) else {
            if !entry.directory
                && entry.path.extension().is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("dll") || ext.eq_ignore_ascii_case("exe")
                })
            {
                return Err("此包需要在插件目录外部署其他程序，请按资源官网的安装说明操作".into());
            }
            continue;
        };
        let target = staged.join(relative);
        if entry.directory {
            fs::create_dir_all(target).map_err(|e| e.to_string())?;
        } else {
            fs::create_dir_all(target.parent().unwrap()).map_err(|e| e.to_string())?;
            let mut file = zip.by_index(index).map_err(|e| e.to_string())?;
            let size = file.size();
            let mut output = File::create_new(&target).map_err(|e| e.to_string())?;
            let actual = io::copy(&mut (&mut file).take(size + 1), &mut output)
                .map_err(|e| format!("插件 ZIP 校验失败：{e}"))?;
            if actual != size || (entry.path == dll && actual == 0) {
                return Err("插件包文件不完整".into());
            }
            if entry.path == dll
                && let Some(version) = published_version.filter(|v| !v.is_empty())
            {
                release = Some(installed::PublishedVersion {
                    version: version.to_owned(),
                    size,
                    crc32: file.crc32(),
                });
            }
            managed.insert(file_key(relative));
        }
    }
    if let Some(old) = &original {
        preserve_local(old, &staged, Path::new(""), &previous, cancel)?;
    }
    installed::write_record(
        &staged,
        &Record {
            resource_id,
            release,
            files: managed,
        },
    )?;
    check_cancel(cancel)?;
    commit(stage, original.as_deref(), &target)?;
    let action = match (expected, renamed_from) {
        (_, Some(old)) => format!("已更新 {name}（原目录 {old}）"),
        (Some(_), None) => format!("已更新 {name}"),
        (None, None) => format!("已安装 {name}"),
    };
    Ok(format!("{action}，下次启动实例时生效"))
}

fn commit(stage: TempDir, original: Option<&Path>, target: &Path) -> Result<(), String> {
    let backup = stage.path().join("old");
    if let Some(old) = original {
        fs::rename(old, &backup).map_err(|e| {
            format!(
                "无法替换已安装的插件 {}，请确认实例已停止：{e}",
                old.display()
            )
        })?;
    }
    let publish = || {
        if target.try_exists()? {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "目标目录已存在",
            ));
        }
        fs::rename(stage.path().join("new"), target)
    };
    if let Err(error) = publish() {
        if let Some(old) = original
            && let Err(restore) = fs::rename(&backup, old)
        {
            let saved = stage.keep();
            return Err(format!(
                "安装失败：{error}。恢复失败：{restore}，原插件保存在 {}",
                saved.join("old").display()
            ));
        }
        return Err(format!("安装插件到 {} 失败：{error}", target.display()));
    }
    Ok(())
}

pub(super) fn open_package(path: &Path) -> Result<File, String> {
    let file = File::open(path).map_err(|e| format!("无法打开插件 ZIP：{e}"))?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > MAX_ZIP {
        return Err("请选择不超过 128 MiB 的 ZIP 文件".into());
    }
    Ok(file)
}

pub(super) fn uninstall(plugins: &Path, folder: &str) -> Result<String, String> {
    let dir = installed::existing(plugins, folder)?;
    let stage = TempDir::new_in(plugins.parent().unwrap()).map_err(|e| e.to_string())?;
    fs::rename(dir, stage.path().join("removed"))
        .map_err(|e| format!("无法移除插件 {folder}：{e}"))?;
    let saved = stage.path().to_owned();
    match stage.close() {
        Ok(()) => Ok(format!("已卸载 {folder}")),
        Err(e) => Ok(format!(
            "已卸载 {folder}，暂存目录 {} 未能清理：{e}",
            saved.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_original_folder_when_renamed_destination_becomes_occupied() {
        let temp = TempDir::new().unwrap();
        let original = temp.path().join("DemoASA");
        let target = temp.path().join("Demo");
        let stage = TempDir::new_in(temp.path()).unwrap();
        fs::create_dir(stage.path().join("new")).unwrap();
        fs::create_dir(&original).unwrap();
        fs::write(original.join("DemoASA.dll"), b"old").unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(target.join("keep.txt"), b"other").unwrap();
        assert!(commit(stage, Some(&original), &target).is_err());
        assert_eq!(fs::read(original.join("DemoASA.dll")).unwrap(), b"old");
        assert_eq!(fs::read(target.join("keep.txt")).unwrap(), b"other");
    }
}
