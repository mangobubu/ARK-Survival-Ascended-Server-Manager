use super::WORKERS_DIRECTORY;
use crate::server_version::server_appmanifest_path;
use regex::Regex;
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::Path,
    sync::LazyLock,
};

// Steam 的 ACF 在各个数字 depot 节下记录 manifest GID。文件名只由这两个数字组成。
static DEPOT_MANIFEST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)"([0-9]{1,10})"\s*\{[^{}]*?"manifest"\s*"([0-9]{1,20})""#)
        .expect("Steam depot 清单匹配式有效")
});

fn complete_manifest(path: &Path) -> Option<Vec<u8>> {
    // SteamKit DepotManifest 的 protobuf 起止标记。另一个客户端可能正在写入源缓存。
    let bytes = fs::read(path).ok()?;
    (bytes.starts_with(&0x71F617D0_u32.to_le_bytes())
        && bytes.ends_with(&0x32C415AB_u32.to_le_bytes()))
    .then_some(bytes)
}

pub(super) fn sync_installed_manifests(
    root: &Path,
    worker: &Path,
    install: &Path,
) -> io::Result<usize> {
    let acf = match fs::read(server_appmanifest_path(install)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error),
    };
    let cache = worker.join("depotcache");
    let required: BTreeSet<_> = DEPOT_MANIFEST
        .captures_iter(&String::from_utf8_lossy(&acf))
        .map(|entry| format!("{}_{}.manifest", &entry[1], &entry[2]))
        .collect();
    if required.is_empty() {
        return Ok(0);
    }

    let workers = root.join(WORKERS_DIRECTORY);
    // SteamCMD 完成更新后会清理旧 depot 清单，其他实例可能仍处于旧构建。
    let retained = workers.join("manifests");
    let mut sources = vec![root.join("depotcache")];
    if let Ok(entries) = fs::read_dir(workers) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().parse::<u16>().is_ok()
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
            {
                sources.push(entry.path().join("depotcache"));
            }
        }
    }
    sources.retain(|source| source != &cache);
    let mut copied = 0;
    for name in required {
        let local = complete_manifest(&cache.join(&name));
        let saved = complete_manifest(&retained.join(&name));
        let restore = local.is_none();
        let preserve = saved.is_none();
        if !restore && !preserve {
            continue;
        }
        let bytes = local.or(saved).or_else(|| {
            sources
                .iter()
                .find_map(|dir| complete_manifest(&dir.join(&name)))
        });
        let Some(bytes) = bytes else { continue };
        if preserve {
            publish_manifest(&retained, &name, &bytes)?;
        }
        if restore {
            publish_manifest(&cache, &name, &bytes)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn publish_manifest(directory: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(directory)?;
    let target = directory.join(name);
    let mut temp = tempfile::NamedTempFile::new_in(directory)?;
    temp.write_all(bytes)?;
    // 同名清单内容不可变。另一槽位可能已经先发布了同一份。
    match temp.persist(&target) {
        Ok(_) => Ok(()),
        Err(_) if complete_manifest(&target).as_deref() == Some(bytes) => Ok(()),
        Err(error) => Err(error.error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const OLD: &str = "2430931_8001107087881347183.manifest";
    const SHARED: &str = "1004_7604377918839582995.manifest";
    const ACF: &str = r#""AppState" { "appid" "2430930" "StateFlags" "6"
        "InstalledDepots" { "1004" { "manifest" "7604377918839582995" }
        "2430931" { "size" "12248946731" "manifest" "8001107087881347183" } } }"#;

    fn cache(client: &Path, name: &str, data: &[u8]) -> PathBuf {
        let directory = client.join("depotcache");
        fs::create_dir_all(&directory).unwrap();
        let file = directory.join(name);
        fs::write(&file, data).unwrap();
        file
    }

    fn manifest(content: &[u8]) -> Vec<u8> {
        [
            0x71F617D0_u32.to_le_bytes().as_slice(),
            content,
            &0x32C415AB_u32.to_le_bytes(),
        ]
        .concat()
    }

    fn old_install(root: &Path) -> PathBuf {
        let install = root.join("server");
        let file = server_appmanifest_path(&install);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, ACF).unwrap();
        install
    }

    #[test]
    fn 两个已初始化的工作目录都能取用旧清单且安装记录不变() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let install = old_install(root);
        let original = manifest(b"old");
        cache(root, OLD, &original);
        cache(root, SHARED, &manifest(b"shared"));
        cache(root, "999_123.manifest", &manifest(b"unrelated"));
        std::thread::scope(|scope| {
            for slot in ["2", "3"] {
                let worker = root.join(WORKERS_DIRECTORY).join(slot);
                cache(&worker, OLD, b"incomplete");
                let install = &install;
                let original = &original;
                scope.spawn(move || {
                    assert_eq!(sync_installed_manifests(root, &worker, install).unwrap(), 2);
                    assert_eq!(
                        fs::read(worker.join("depotcache").join(OLD)).unwrap(),
                        *original
                    );
                    assert!(!worker.join("depotcache/999_123.manifest").exists());
                    assert_eq!(sync_installed_manifests(root, &worker, install).unwrap(), 0);
                });
            }
        });
        assert_eq!(
            fs::read_to_string(server_appmanifest_path(&install)).unwrap(),
            ACF
        );
    }

    #[test]
    fn 主客户端和后续槽位能复用其他槽位缓存且忽略未写完的清单() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let install = old_install(root);
        let source = root.join(WORKERS_DIRECTORY).join("2");
        let next = root.join(WORKERS_DIRECTORY).join("3");
        cache(&source, OLD, &manifest(b"old"));
        cache(&source, SHARED, &0x71F617D0_u32.to_le_bytes());
        assert_eq!(sync_installed_manifests(root, &next, &install).unwrap(), 1);
        assert_eq!(sync_installed_manifests(root, root, &install).unwrap(), 1);
        assert!(!root.join("depotcache").join(SHARED).exists());
        assert_eq!(
            sync_installed_manifests(root, &next, &root.join("fresh")).unwrap(),
            0
        );
    }

    #[test]
    fn steam清理所有客户端的旧清单后仍能为下一个实例补回() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let install = old_install(root);
        let bytes = manifest(b"previous build");
        let old = cache(root, OLD, &bytes);
        assert_eq!(sync_installed_manifests(root, root, &install).unwrap(), 0);
        fs::remove_file(old).unwrap();
        let worker = root.join(WORKERS_DIRECTORY).join("2");
        assert_eq!(
            sync_installed_manifests(root, &worker, &install).unwrap(),
            1
        );
        assert_eq!(
            fs::read(worker.join("depotcache").join(OLD)).unwrap(),
            bytes
        );
    }
}
