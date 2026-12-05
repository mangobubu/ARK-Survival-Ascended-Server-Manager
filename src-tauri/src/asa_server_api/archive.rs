use super::{CORE, LOADER, RECEIPT, check_cancel, release};
use crate::instance_file_manager::validate_entry_name;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::AtomicBool,
};
use tempfile::{NamedTempFile, TempDir};
use zip::ZipArchive;

#[derive(Serialize, Deserialize)]
struct RuntimeFile {
    name: String,
    size: u64,
    crc32: u32,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    version: String,
    files: Vec<RuntimeFile>,
}

fn runtime_file(name: &str) -> bool {
    name == CORE
        || name == LOADER
        || name == "config.json"
        || (!name.contains('/') && name.to_ascii_lowercase().ends_with(".dll"))
}

fn package_path(name: &str) -> Result<PathBuf, String> {
    let mut relative = PathBuf::new();
    for part in name.trim_end_matches('/').split('/') {
        if validate_entry_name(part)? != part {
            return Err(format!("API 压缩包包含无效路径：{name}"));
        }
        relative.push(part);
    }
    if [RECEIPT, "ArkAscendedServer.exe", "ShooterGameServer.exe"]
        .iter()
        .any(|reserved| name.eq_ignore_ascii_case(reserved))
    {
        return Err(format!("API 压缩包试图覆盖受保护的文件：{name}"));
    }
    Ok(relative)
}

pub(super) fn checked_path(root: &Path, relative: &Path) -> Result<PathBuf, String> {
    let mut path = root.to_owned();
    for component in relative.components() {
        let Component::Normal(part) = component else {
            return Err("API 文件路径无效".into());
        };
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                #[cfg(windows)]
                let link = std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x400 != 0;
                #[cfg(not(windows))]
                let link = meta.is_symlink();
                if link {
                    return Err(format!("部署路径包含链接：{}", path.display()));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("无法检查 {}：{e}", path.display())),
        }
    }
    Ok(path)
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| format!("无法打开 API 压缩包：{e}"))?;
    ZipArchive::new(file).map_err(|e| format!("ASA Server API 下载内容不是有效 ZIP：{e}"))
}

pub(super) fn verify(path: &Path, length: Option<u64>) -> Result<(), String> {
    let mut zip = open_zip(path)?;
    if let Some(expected) = length
        && fs::metadata(path).map_err(|e| e.to_string())?.len() != expected
    {
        return Err("ASA Server API 压缩包大小与官方下载信息不符".into());
    }
    if zip.len() > 16_384
        || [CORE, LOADER]
            .iter()
            .any(|name| zip.index_for_name(name).is_none())
    {
        return Err("压缩包缺少 ASA Server API 核心文件或目录结构异常".into());
    }
    let mut names = HashSet::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        package_path(&name)?;
        if entry.enclosed_name().is_none()
            || entry.is_symlink()
            || !names.insert(name.trim_end_matches('/').to_ascii_lowercase())
        {
            return Err("API 压缩包包含重复路径或不安全的目录项".into());
        }
        let size = entry.size();
        total = total.saturating_add(size);
        if total > 1024 * 1024 * 1024 {
            return Err("API 解压大小超出限制".into());
        }
        if entry.is_dir() {
            continue;
        }
        if (name == CORE || name == LOADER) && size == 0 {
            return Err("API 压缩包中的核心文件为空".into());
        }
        let written = io::copy(&mut entry.take(size + 1), &mut io::sink())
            .map_err(|e| format!("API 压缩包校验失败：{e}"))?;
        if written != size {
            return Err("API 压缩包中的文件不完整".into());
        }
    }
    Ok(())
}

impl Receipt {
    fn matches(&self, dir: &Path) -> Result<bool, String> {
        if ![CORE, LOADER]
            .iter()
            .all(|required| self.files.iter().any(|f| f.name == *required))
        {
            return Ok(false);
        }
        for item in &self.files {
            if !runtime_file(&item.name) {
                return Ok(false);
            }
            let path = checked_path(dir, &package_path(&item.name)?)?;
            if !path.is_file() {
                return Ok(false);
            }
            // 配置由服主管理，仅核对其存在性。
            if item.name == "config.json" {
                continue;
            }
            let mut file =
                File::open(&path).map_err(|e| format!("无法读取 {}：{e}", path.display()))?;
            if file.metadata().map_err(|e| e.to_string())?.len() != item.size {
                return Ok(false);
            }
            if file_crc32(&mut file).map_err(|e| e.to_string())? != item.crc32 {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

pub(super) fn file_crc32(file: &mut File) -> io::Result<u32> {
    let mut buffer = [0u8; 64 * 1024];
    let mut crc = crc32fast::Hasher::new();
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            return Ok(crc.finalize());
        }
        crc.update(&buffer[..count]);
    }
}

fn read_receipt(dir: &Path) -> Result<Option<Receipt>, String> {
    let path = checked_path(dir, Path::new(RECEIPT))?;
    match File::open(path) {
        Ok(file) => Ok(serde_json::from_reader(file.take(64 * 1024)).ok()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("无法读取实例的 API 部署记录：{e}")),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct CoreFingerprint {
    pub(super) size: u64,
    pub(super) crc32: u32,
}

pub(super) fn recorded_core_version(dir: &Path, core: CoreFingerprint) -> Option<String> {
    let receipt = read_receipt(dir).ok()??;
    (release::valid_version(&receipt.version)
        && receipt
            .files
            .iter()
            .any(|file| file.name == CORE && file.size == core.size && file.crc32 == core.crc32))
    .then_some(receipt.version)
}

pub(super) fn package_core_fingerprint(path: &Path) -> Option<CoreFingerprint> {
    // ZIP 目录已含文件大小和 CRC，无需解压安装包。
    let mut zip = open_zip(path).ok()?;
    let core = zip.by_name(CORE).ok()?;
    Some(CoreFingerprint {
        size: core.size(),
        crc32: core.crc32(),
    })
}

pub(super) fn already_current(dir: &Path, version: &str) -> Result<bool, String> {
    match read_receipt(dir)? {
        Some(receipt) if receipt.version == version => receipt.matches(dir),
        _ => Ok(false),
    }
}

pub(super) fn install(
    package: &Path,
    dir: &Path,
    version: &str,
    cancel: &AtomicBool,
) -> Result<bool, String> {
    let mut zip = open_zip(package)?;
    let mut receipt = Receipt {
        version: version.into(),
        files: Vec::new(),
    };
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        if runtime_file(&name) {
            receipt.files.push(RuntimeFile {
                name: name.into_owned(),
                size: entry.size(),
                crc32: entry.crc32(),
            });
        }
    }
    // 手动安装的 API 没有管理器记录，同样按官方包中的二进制指纹识别。
    let version_changed = read_receipt(dir)?.is_some_and(|previous| previous.version != version);
    let current = !version_changed && receipt.matches(dir)?;
    let staging = TempDir::new_in(dir).map_err(|e| format!("无法暂存部署文件：{e}"))?;
    let mut files = Vec::new();
    let mut directories = Vec::new();
    if !current {
        for index in 0..zip.len() {
            check_cancel(cancel)?;
            let mut entry = zip.by_index(index).map_err(|e| e.to_string())?;
            let name = entry.name().map_err(|e| e.to_string())?;
            let relative = package_path(&name)?;
            let target = checked_path(dir, &relative)?;
            if entry.is_dir() {
                directories.push(relative);
                continue;
            }
            if target.is_file()
                && relative
                    .file_name()
                    .is_some_and(|name| name.eq_ignore_ascii_case("config.json"))
            {
                continue;
            }
            let mut staged = NamedTempFile::new_in(staging.path()).map_err(|e| e.to_string())?;
            io::copy(&mut entry, &mut staged)
                .map_err(|e| format!("解压 {} 失败：{e}", relative.display()))?;
            files.push((relative, staged));
        }
    }
    let mut record = NamedTempFile::new_in(staging.path()).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut record, &receipt)
        .map_err(|e| format!("无法写入 API 部署记录：{e}"))?;
    record.flush().map_err(|e| e.to_string())?;
    files.push((PathBuf::from(RECEIPT), record));
    commit(dir, staging, directories, files, cancel)?;
    Ok(!current)
}

fn ensure_dir(root: &Path, path: &Path, created: &mut Vec<PathBuf>) -> io::Result<()> {
    if path == root || path.is_dir() {
        return Ok(());
    }
    ensure_dir(root, path.parent().expect("部署目录在实例内"), created)?;
    fs::create_dir(path)?;
    created.push(path.to_owned());
    Ok(())
}

fn commit(
    root: &Path,
    staging: TempDir,
    directories: Vec<PathBuf>,
    files: Vec<(PathBuf, NamedTempFile)>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    let mut created = Vec::new();
    let mut replaced: Vec<(PathBuf, Option<PathBuf>)> = Vec::new();
    let result = (|| -> Result<(), String> {
        for dir in directories {
            ensure_dir(root, &checked_path(root, &dir)?, &mut created)
                .map_err(|e| e.to_string())?;
        }
        for (relative, file) in files {
            check_cancel(cancel)?;
            let target = checked_path(root, &relative)?;
            ensure_dir(
                root,
                target.parent().expect("API 文件在实例内"),
                &mut created,
            )
            .map_err(|e| e.to_string())?;
            let backup = if target.try_exists().map_err(|e| e.to_string())? {
                let backup = staging.path().join(format!("old-{}", replaced.len()));
                fs::copy(&target, &backup)
                    .map_err(|e| format!("无法备份 {}：{e}", target.display()))?;
                Some(backup)
            } else {
                None
            };
            file.persist(&target)
                .map_err(|e| format!("无法替换 {}：{e}", target.display()))?;
            replaced.push((target, backup));
        }
        Ok(())
    })();
    if let Err(mut error) = result {
        let mut restore_failed = false;
        for (path, backup) in replaced.into_iter().rev() {
            let restore = match backup {
                Some(old) => fs::rename(old, &path),
                None => fs::remove_file(&path),
            };
            if let Err(e) = restore {
                restore_failed = true;
                error.push_str(&format!("；无法恢复 {}：{e}", path.display()));
            }
        }
        for dir in created.into_iter().rev() {
            let _ = fs::remove_dir(dir);
        }
        if restore_failed {
            error.push_str(&format!("；原文件已保留在 {}", staging.keep().display()));
        }
        return Err(error);
    }
    Ok(())
}
