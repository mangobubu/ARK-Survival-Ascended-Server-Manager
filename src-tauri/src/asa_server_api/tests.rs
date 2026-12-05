use super::*;
use std::{
    io::{Cursor, Write},
    sync::atomic::AtomicUsize,
};
use tempfile::tempdir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
};
use zip::{ZipWriter, write::SimpleFileOptions};

const PLUGIN_CONFIG: &str = "ArkApi/Plugins/Permissions/config.json";

fn package(core: &[u8], extra: Option<&str>) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut files = vec![
        (CORE, core),
        (LOADER, &b"loader"[..]),
        ("config.json", b"{}"),
        (PLUGIN_CONFIG, b"{}"),
        ("msdia140.dll", b"runtime"),
    ];
    if let Some(name) = extra {
        files.push((name, b"extra"));
    }
    for (name, contents) in files {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(contents).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn install_dir(root: &Path) -> PathBuf {
    let dir = server_binary_dir(root);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ArkAscendedServer.exe"), b"test server").unwrap();
    installed_server_dir(root).unwrap()
}

struct Publisher {
    url: String,
    heads: Arc<AtomicUsize>,
    downloads: Arc<AtomicUsize>,
}

async fn publisher(version: &'static str, body: Vec<u8>) -> Publisher {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/download", listener.local_addr().unwrap());
    let heads = Arc::new(AtomicUsize::new(0));
    let downloads = Arc::new(AtomicUsize::new(0));
    let counts = (heads.clone(), downloads.clone());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut line = String::new();
            let mut reader = BufReader::new(&mut stream);
            reader.read_line(&mut line).await.unwrap();
            let head = line.starts_with("HEAD ");
            loop {
                line.clear();
                if reader.read_line(&mut line).await.unwrap() == 0 || line == "\r\n" {
                    break;
                }
            }
            let headers = format!(
                "HTTP/1.1 200 OK\r\nContent-Disposition: attachment; filename=\"AsaApi_{version}.zip\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            if head {
                counts.0.fetch_add(1, Ordering::SeqCst);
            } else {
                counts.1.fetch_add(1, Ordering::SeqCst);
            }
            stream.write_all(headers.as_bytes()).await.unwrap();
            if !head {
                stream.write_all(&body).await.unwrap();
            }
        }
    });
    Publisher {
        url,
        heads,
        downloads,
    }
}

async fn run(dir: &Path, cache: &Path, publisher: &Publisher) -> Result<String, String> {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    deploy(
        dir.into(),
        cache,
        &client,
        &publisher.url,
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .await
}

#[test]
fn requires_installed_ascended_server() {
    let root = tempdir().unwrap();
    let dir = server_binary_dir(root.path());
    fs::create_dir_all(&dir).unwrap();
    for file in ["ShooterGameServer.exe", LOADER] {
        fs::write(dir.join(file), b"").unwrap();
    }
    assert!(
        installed_server_dir(root.path())
            .unwrap_err()
            .contains("请先通过")
    );
    let server = install_dir(root.path()).join("ArkAscendedServer.exe");
    assert_eq!(ApiInstallation::detect(&server).executable(&server), server);
}

#[test]
fn manual_loaders_are_detected_before_deployment_and_on_list_refresh() {
    use crate::{
        app_state::tests::{test_instance, test_runtime},
        instance_query_commands::list_instances_for_runtime,
    };
    let work = tempdir().unwrap();
    let root = work.path().join("ASA");
    let dir = install_dir(&root);
    let server = dir.join("ArkAscendedServer.exe");
    let runtime = test_runtime(work.path());
    let mut instance = test_instance("test", ServerStatus::Error);
    instance.install_path = root.to_string_lossy().into_owned();
    instance.pid = None;
    runtime.upsert_instance(instance).unwrap();
    let listed = || {
        let item = list_instances_for_runtime(&runtime).unwrap().remove(0);
        (item.server_api_installed, item.server_api_version)
    };
    assert_eq!(listed(), (Some(false), None));
    fs::create_dir(dir.join("ArkApi")).unwrap();
    fs::write(dir.join(LOADER), b"loader").unwrap();
    assert_eq!(
        ApiInstallation::detect(&server),
        ApiInstallation::Incomplete
    );
    assert_eq!(listed(), (Some(true), None));
    fs::write(dir.join(CORE), b"manual core").unwrap();
    assert!(!dir.join(RECEIPT).exists());
    assert_eq!(listed(), (Some(true), None));
    assert_eq!(
        ApiInstallation::detect(&server).executable(&server),
        dir.join(LOADER)
    );

    fs::write(dir.join("version.dll"), b"direct loader").unwrap();
    fs::remove_file(dir.join(LOADER)).unwrap();
    let logs = dir.join("logs");
    fs::create_dir(&logs).unwrap();
    fs::write(
        logs.join("ArkApi_123_start.log"),
        "12/05/26 16:38 [API][info] ARK:SA Api V2.03\nLoaded plugin V9.99",
    )
    .unwrap();
    let api = ApiInstallation::detect(&server);
    assert_eq!(api, ApiInstallation::VersionDll);
    assert_eq!(api.executable(&server), server);
    assert_eq!(listed(), (Some(true), Some("2.03".into())));
    fs::remove_file(dir.join(CORE)).unwrap();
    assert_eq!(listed(), (Some(false), None));
    assert_eq!(
        ApiInstallation::detect(&dir.join("ShooterGameServer.exe")),
        ApiInstallation::Missing
    );
}

#[test]
fn refresh_matches_installed_core_to_its_receipt_or_cached_package() {
    use crate::app_state::tests::{test_instance, test_runtime};
    let work = tempdir().unwrap();
    let root = work.path().join("ASA");
    let dir = install_dir(&root);
    let runtime = test_runtime(work.path());
    let mut instance = test_instance("test", ServerStatus::Stopped);
    instance.install_path = root.to_string_lossy().into_owned();
    let version = || {
        runtime
            .with_instance_details(instance.clone())
            .server_api_version
    };
    let cache = runtime.api_package_cache_dir();
    fs::create_dir_all(&cache).unwrap();
    let old = work.path().join("AsaApi_2.03.zip");
    fs::write(&old, package(b"old core", None)).unwrap();
    archive::install(&old, &dir, "2.03", &AtomicBool::new(false)).unwrap();
    // 新版安装包即使已下载，也不能替代本实例的已安装版本。
    let new = cache.join("AsaApi_2.11.zip");
    fs::write(&new, package(b"new core", None)).unwrap();
    assert_eq!(version().as_deref(), Some("2.03"));

    // 手动替换相同大小的 DLL，旧部署记录随即失效。
    let core = dir.join(CORE);
    let previous = core.metadata().unwrap().modified().unwrap();
    fs::write(&core, b"new core").unwrap();
    fs::File::options()
        .write(true)
        .open(&core)
        .unwrap()
        .set_modified(previous + Duration::from_secs(2))
        .unwrap();
    assert_eq!(version().as_deref(), Some("2.11"));
    fs::remove_file(dir.join(RECEIPT)).unwrap();
    assert_eq!(version().as_deref(), Some("2.11"));
    let other = cache.join("AsaApi_2.12.zip");
    fs::copy(&new, &other).unwrap();
    assert_eq!(version(), None);
    fs::write(&other, package(b"a different core", None)).unwrap();
    assert_eq!(version().as_deref(), Some("2.11"));
}

#[test]
fn manual_api_version_uses_the_header_of_a_current_api_log() {
    let work = tempdir().unwrap();
    let dir = install_dir(work.path());
    fs::create_dir(dir.join("ArkApi")).unwrap();
    fs::write(dir.join(CORE), b"manual").unwrap();
    fs::write(dir.join(LOADER), b"loader").unwrap();
    fs::write(dir.join(RECEIPT), b"invalid receipt").unwrap();
    let logs = dir.join("logs");
    fs::create_dir(&logs).unwrap();
    let api_log = logs.join("ArkApi.log");
    fs::write(&api_log, "[API][info] ARK:SA Api V1.16").unwrap();
    fs::File::options()
        .write(true)
        .open(&api_log)
        .unwrap()
        .set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000))
        .unwrap();
    fs::write(logs.join("plugin.log"), "ARK:SA Api V9.01").unwrap();
    let versions = InstalledApiVersions::default();
    let version = || {
        versions.read(
            &dir.join("ArkAscendedServer.exe"),
            &work.path().join("empty-cache"),
        )
    };
    assert_eq!(version(), None);
    let current = logs.join("ArkApi_123_current.log");
    fs::write(&current, "[API][info] Loaded plugin V8.88").unwrap();
    assert_eq!(version(), None);
    let banner = "12/05/26 16:38 [API][info] ARK:SA Api V2.03";
    fs::write(
        &current,
        format!("{banner}\n{}", "loaded plugin V8.88\n".repeat(10_000)),
    )
    .unwrap();
    assert_eq!(version().as_deref(), Some("2.03"));
    assert_eq!(
        crate::server_version::parse_asa_server_version(banner),
        None
    );
    #[cfg(windows)]
    {
        let replaced = std::time::SystemTime::now() + Duration::from_secs(2);
        let set_modified = |path: &Path, time| {
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(time)
                .unwrap();
        };
        set_modified(&dir.join(CORE), replaced);
        set_modified(&current, replaced + Duration::from_secs(2));
        assert_eq!(version(), None, "旧进程继续写日志不能改变已安装版本");
    }
}

#[test]
#[ignore = "需要用 ASA_TEST_INSTALL_DIRS 指定 ASA 实例，用 ASA_TEST_MANAGER_DIR 指定管理器数据目录"]
fn reads_api_versions_from_existing_installations() {
    use crate::app_state::tests::{test_instance, test_runtime};
    let data = std::env::var_os("ASA_TEST_MANAGER_DIR").expect("需要管理器数据目录");
    let runtime = test_runtime(Path::new(&data));
    let roots = std::env::var_os("ASA_TEST_INSTALL_DIRS").expect("需要真实 ASA 实例目录");
    for root in std::env::split_paths(&roots) {
        let mut instance = test_instance("local", ServerStatus::Stopped);
        instance.install_path = root.to_string_lossy().into_owned();
        let details = runtime.with_instance_details(instance);
        let version = details.server_api_version.expect("应能识别本地 API 版本");
        println!(
            "{}  游戏 {}  API v{version}",
            root.display(),
            details.server_version
        );
    }
}

#[test]
fn api_update_admits_exited_error_instances_and_excludes_live_or_busy_instances() {
    use crate::app_state::tests::{test_instance, test_runtime};
    let work = tempdir().unwrap();
    let runtime = test_runtime(work.path());
    let mut instance = test_instance("test", ServerStatus::Error);
    instance.pid = None;
    runtime.upsert_instance(instance.clone()).unwrap();
    let (_, guard) = runtime.begin_instance_update("test").unwrap();
    assert!(runtime.begin_instance_update("test").is_err());
    drop(guard);
    assert!(runtime.begin_instance_update("test").is_ok());
    #[cfg(windows)]
    {
        instance.pid = Some(std::process::id());
        runtime.upsert_instance(instance.clone()).unwrap();
        assert!(runtime.begin_instance_update("test").is_err());
    }
    instance.pid = None;
    for status in [
        ServerStatus::Starting,
        ServerStatus::Running,
        ServerStatus::Stopping,
        ServerStatus::Updating,
        ServerStatus::BackingUp,
    ] {
        instance.status = status;
        runtime.upsert_instance(instance.clone()).unwrap();
        assert!(runtime.begin_instance_update("test").is_err());
    }
}

#[tokio::test]
async fn checks_latest_each_click_and_downloads_once_per_version_across_instances() {
    let work = tempdir().unwrap();
    let first = install_dir(&work.path().join("a"));
    let second = install_dir(&work.path().join("b"));
    let cache = work.path().join("cache");
    let v1 = publisher("2.11", package(b"original", None)).await;
    let (a, b) = tokio::join!(run(&first, &cache, &v1), run(&second, &cache, &v1));
    let results = [a.unwrap(), b.unwrap()];
    assert!(results.iter().any(|s| s.contains("共享缓存")));
    assert!(results.iter().any(|s| s.contains("官方下载")));
    assert_eq!(v1.downloads.load(Ordering::SeqCst), 1);
    assert_eq!(
        ApiInstallation::detect(&first.join("ArkAscendedServer.exe"))
            .executable(&first.join("ArkAscendedServer.exe")),
        first.join(LOADER)
    );
    fs::write(first.join("config.json"), b"user settings").unwrap();
    fs::write(first.join(PLUGIN_CONFIG), b"user plugin settings").unwrap();
    fs::write(first.join("ArkApi/Plugins/mine.dll"), b"user plugin").unwrap();
    assert!(
        run(&first, &cache, &v1)
            .await
            .unwrap()
            .contains("已是最新版本")
    );
    assert_eq!(v1.heads.load(Ordering::SeqCst), 3);
    assert_eq!(v1.downloads.load(Ordering::SeqCst), 1);

    let v2 = publisher("2.12", package(b"updated", Some("new.dll"))).await;
    assert!(
        run(&first, &cache, &v2)
            .await
            .unwrap()
            .contains("2.12 已更新")
    );
    assert_eq!(fs::read(first.join(CORE)).unwrap(), b"updated");
    assert_eq!(fs::read(second.join(CORE)).unwrap(), b"original");
    assert_eq!(
        fs::read(first.join("config.json")).unwrap(),
        b"user settings"
    );
    assert_eq!(
        fs::read(first.join(PLUGIN_CONFIG)).unwrap(),
        b"user plugin settings"
    );
    assert_eq!(
        fs::read(first.join("ArkApi/Plugins/mine.dll")).unwrap(),
        b"user plugin"
    );
    assert!(cache.join("AsaApi_2.11.zip").is_file() && cache.join("AsaApi_2.12.zip").is_file());
    fs::remove_file(first.join("new.dll")).unwrap();
    assert!(run(&first, &cache, &v2).await.unwrap().contains("共享缓存"));
    assert!(first.join("new.dll").is_file());
    assert_eq!(v2.downloads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn recognizes_manual_install_and_replaces_corrupt_cache() {
    let work = tempdir().unwrap();
    let dir = install_dir(work.path());
    let cache = work.path().join("cache");
    fs::create_dir_all(&cache).unwrap();
    let bytes = package(b"manual", None);
    fs::write(cache.join("AsaApi_2.11.zip"), vec![0; bytes.len()]).unwrap();
    zip::ZipArchive::new(Cursor::new(&bytes))
        .unwrap()
        .extract(&dir)
        .unwrap();
    let before = fs::metadata(dir.join(CORE)).unwrap().modified().unwrap();
    let version = publisher("2.11", bytes).await;
    assert!(
        run(&dir, &cache, &version)
            .await
            .unwrap()
            .contains("已是最新版本")
    );
    assert_eq!(
        before,
        fs::metadata(dir.join(CORE)).unwrap().modified().unwrap()
    );
    assert_eq!(version.downloads.load(Ordering::SeqCst), 1);
    fs::remove_file(cache.join("AsaApi_2.11.zip")).unwrap();
    assert!(
        run(&dir, &cache, &version)
            .await
            .unwrap()
            .contains("已是最新版本")
    );
    assert_eq!(version.downloads.load(Ordering::SeqCst), 1);
    fs::write(dir.join(CORE), b"broken").unwrap();
    assert!(
        run(&dir, &cache, &version)
            .await
            .unwrap()
            .contains("已更新")
    );
    assert_eq!(fs::read(dir.join(CORE)).unwrap(), b"manual");
    let server = dir.join("ArkAscendedServer.exe");
    fs::write(dir.join("version.dll"), b"direct loader").unwrap();
    assert_eq!(ApiInstallation::detect(&server).executable(&server), server);
}

#[tokio::test]
async fn invalid_release_leaves_instance_and_cache_intact() {
    let work = tempdir().unwrap();
    let dir = install_dir(work.path());
    let cache = work.path().join("cache");
    let previous = publisher("2.11", package(b"working", None)).await;
    run(&dir, &cache, &previous).await.unwrap();
    for (version, bytes) in [
        ("2.12", b"<!doctype html>".to_vec()),
        ("2.13", package(b"bad", Some("../outside"))),
        ("2.14", package(b"bad", Some("ArkAscendedServer.exe"))),
    ] {
        let bad = publisher(version, bytes).await;
        assert!(run(&dir, &cache, &bad).await.is_err());
        assert!(!cache.join(format!("AsaApi_{version}.zip")).exists());
    }
    assert_eq!(fs::read(dir.join(CORE)).unwrap(), b"working");
    assert!(archive::already_current(&dir, "2.11").unwrap());
    assert!(cache.join("AsaApi_2.11.zip").is_file());
}

#[test]
fn failed_commit_restores_existing_files_and_removes_new_files() {
    let work = tempdir().unwrap();
    let dir = install_dir(work.path());
    fs::create_dir_all(dir.join("ArkApi")).unwrap();
    fs::write(dir.join(CORE), b"old").unwrap();
    fs::create_dir(dir.join("msdia140.dll")).unwrap();
    let zip = work.path().join("package.zip");
    fs::write(&zip, package(b"new", None)).unwrap();
    assert!(archive::install(&zip, &dir, "2.11", &AtomicBool::new(false)).is_err());
    assert_eq!(fs::read(dir.join(CORE)).unwrap(), b"old");
    assert!(!dir.join(LOADER).exists());
    assert!(!dir.join(RECEIPT).exists());
    assert!(!dir.join("ArkApi/Plugins").exists());
}

#[tokio::test]
async fn cancelling_a_stalled_version_check_does_not_touch_the_instance_or_cache() {
    let work = tempdir().unwrap();
    let dir = install_dir(work.path());
    let cache = work.path().join("cache");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/download", listener.local_addr().unwrap());
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let job = deploy(dir.clone(), &cache, &client, &url, cancel.clone(), |_| {});
    let stop = async {
        let (_socket, _) = listener.accept().await.unwrap();
        cancel.store(true, Ordering::Relaxed);
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    let (result, ()) = tokio::join!(job, stop);
    assert_eq!(result.unwrap_err(), CANCELLED);
    assert!(!dir.join(RECEIPT).exists());
    assert!(!cache.exists());
}
