use super::{
    CORE,
    archive::{self, CoreFingerprint},
    release,
};
use crate::file_cache::{FileCache, FileStamp};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    time::SystemTime,
};

#[derive(Default)]
pub(crate) struct InstalledApiVersions {
    fingerprints: FileCache<CoreFingerprint>,
}

impl InstalledApiVersions {
    pub(crate) fn invalidate_directory(&self, directory: &Path) {
        self.fingerprints.invalidate_directory(directory);
    }

    pub(crate) fn read(&self, server: &Path, packages: &Path) -> Option<String> {
        let dir = server.parent()?;
        let core = archive::checked_path(dir, Path::new(CORE)).ok()?;
        let stamp = FileStamp::read(&core)?;
        let fingerprint = self.fingerprints.get_or_read(&core, stamp, || {
            Some(CoreFingerprint {
                size: stamp.size,
                crc32: archive::file_crc32(&mut File::open(&core).ok()?).ok()?,
            })
        });
        fingerprint
            .and_then(|core| {
                archive::recorded_core_version(dir, core)
                    .or_else(|| self.version_from_packages(packages, core))
            })
            .or_else(|| {
                read_startup_version(
                    dir,
                    stamp.created.unwrap_or(stamp.modified).max(stamp.modified),
                )
            })
    }

    fn version_from_packages(&self, packages: &Path, core: CoreFingerprint) -> Option<String> {
        let mut matched = None;
        for entry in fs::read_dir(packages).ok()?.flatten() {
            let Some(version) = entry
                .file_name()
                .to_str()
                .and_then(release::version_from_filename)
            else {
                continue;
            };
            let path = entry.path();
            let fingerprint = FileStamp::read(&path).and_then(|stamp| {
                self.fingerprints
                    .get_or_read(&path, stamp, || archive::package_core_fingerprint(&path))
            });
            if fingerprint == Some(core) {
                if matched
                    .as_ref()
                    .is_some_and(|previous| previous != &version)
                {
                    return None;
                }
                matched = Some(version);
            }
        }
        matched
    }
}

pub(crate) fn is_api_log(name: &str) -> bool {
    name == "ArkApi.log" || (name.starts_with("ArkApi_") && name.ends_with(".log"))
}

pub(crate) fn version_from_log_line(line: &str) -> Option<&str> {
    let (_, version) = line.split_once("ARK:SA Api V")?;
    let version = version.trim();
    release::valid_version(version).then_some(version)
}

fn read_startup_version(dir: &Path, installed: SystemTime) -> Option<String> {
    let logs = archive::checked_path(dir, Path::new("logs")).ok()?;
    let (_, path) = fs::read_dir(logs)
        .ok()?
        .flatten()
        .filter_map(|entry| {
            if !is_api_log(entry.file_name().to_str()?) || !entry.file_type().ok()?.is_file() {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            let modified = metadata.modified().ok()?;
            // 换过 DLL 后，旧进程仍可能继续写日志，其启动标头属于旧版本。
            let started = metadata.created().unwrap_or(modified).min(modified);
            (started >= installed).then(|| (started, entry.path()))
        })
        .max()?;
    // ASA 在日志开头输出 API 版本，即使随后写入大量插件日志也能读到。
    let mut header = Vec::new();
    File::open(path)
        .ok()?
        .take(16 * 1024)
        .read_to_end(&mut header)
        .ok()?;
    String::from_utf8_lossy(&header)
        .lines()
        .find_map(version_from_log_line)
        .map(str::to_owned)
}
