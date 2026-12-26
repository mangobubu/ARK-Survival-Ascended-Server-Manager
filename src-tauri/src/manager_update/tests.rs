use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
};
use zip::{ZipWriter, write::SimpleFileOptions};

#[test]
fn 只提示版本号更高的正式版() {
    let current = Version::new(0, 7, 9);
    for tag in ["v0.7.8", "v0.7.9"] {
        assert_eq!(
            newer_version(&format!("{RELEASES}/tag/{tag}"), &current),
            Ok(None)
        );
    }
    assert_eq!(
        newer_version(&format!("{RELEASES}/tag/v0.7.10"), &current),
        Ok(Some(Version::new(0, 7, 10)))
    );
}

#[test]
fn 无效发布信息不能误报当前已是最新版() {
    let current = Version::new(0, 7, 9);
    for tag in ["v0.8.0-beta", "v1.0.0+test", "v1.0", "../v1.0.0"] {
        assert!(newer_version(&format!("{RELEASES}/tag/{tag}"), &current).is_err());
    }
    assert!(newer_version("https://example.org/releases/tag/v1.0.0", &current).is_err());
    assert!(newer_version(&format!("{RELEASES}/latest"), &current).is_err());
}

#[test]
fn 手动检查跳过自动检查的五分钟缓存() {
    let mut state = UpdateState::default();
    assert!(state.needs_check(false));
    state.checked_at = Some(Instant::now());
    assert!(!state.needs_check(false));
    assert!(state.needs_check(true));
    state.checked_at = Some(Instant::now() - CHECK_CACHE);
    assert!(state.needs_check(false));
}

#[test]
fn 拒绝错误的附件和缺失的校验值() {
    let name = archive_name("v1.0.0");
    let hash = "ab".repeat(32);
    let sums = format!("{hash}  asa-server-manager.exe\r\n{hash}  {name}\r\n");
    assert_eq!(checksum(&sums, &name).unwrap(), hash);
    assert!(checksum(&sums, &archive_name("v1.0.1")).is_err());
    assert!(checksum(&format!("{}  {name}", "xy".repeat(32)), &name).is_err());
    assert!(checksum(&format!("abc  {name}"), &name).is_err());
}

fn archive(name: &str) -> (File, Update) {
    let mut zip = ZipWriter::new(tempfile::tempfile().unwrap());
    zip.start_file("asa-server-manager.exe", SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"portable").unwrap();
    zip.start_file(name, SimpleFileOptions::default()).unwrap();
    zip.write_all(b"installer").unwrap();
    let mut file = zip.finish().unwrap();
    file.rewind().unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    (
        file,
        Update {
            tag: "v1.0.0".into(),
            total_bytes: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(&bytes)),
            installer_name: "测试_1.0.0_x64-setup.exe".into(),
            installer_sha256: format!("{:x}", Sha256::digest(b"installer")),
        },
    )
}

#[tokio::test]
async fn 分段下载上报实时速度与大小并拒绝截断和超量数据() {
    use futures_util::{StreamExt, stream};
    use std::{cell::RefCell, io};

    let (_, mut update) = archive("测试_1.0.0_x64-setup.exe");
    update.total_bytes = 4096;
    let chunks = stream::iter([0, 650]).then(|delay| async move {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        Ok::<_, io::Error>(vec![0u8; 2048])
    });
    let response = tauri::http::Response::new(reqwest::Body::wrap_stream(chunks));
    let events = RefCell::new(Vec::new());
    let file = package::receive(response.into(), &update, |p| {
        events.borrow_mut().push(serde_json::to_value(p).unwrap());
    })
    .await
    .unwrap();
    assert_eq!(file.metadata().unwrap().len(), 4096);
    let events = events.into_inner();
    assert_eq!(events[0]["downloadedBytes"], 0);
    assert!(
        events
            .iter()
            .any(|p| p["downloadedBytes"] == 2048 && p["bytesPerSecond"].as_u64().unwrap() > 0)
    );
    assert_eq!(
        events.last().unwrap(),
        &serde_json::json!({
            "tag": "v1.0.0", "downloadedBytes": 4096, "totalBytes": 4096, "bytesPerSecond": 0
        })
    );

    for length in [4095, 4097] {
        let stream = stream::iter([Ok::<_, io::Error>(vec![0u8; length])]);
        let response = tauri::http::Response::new(reqwest::Body::wrap_stream(stream));
        assert!(
            package::receive(response.into(), &update, |_| {})
                .await
                .is_err()
        );
    }
}

#[test]
fn 只提取对应版本的安装程序且打开前再次校验() {
    let (file, update) = archive("测试_1.0.0_x64-setup.exe");
    let installer = Installer::prepare(file, &update).unwrap();
    assert_eq!(fs::read(installer.path()).unwrap(), b"installer");
    assert!(installer.verified_file().is_ok());
    fs::write(installer.path(), b"modified").unwrap();
    assert!(installer.verified_file().is_err());
    let state = UpdateState {
        update: Some(update),
        ..Default::default()
    };
    assert!(state.require_version("v1.0.0").is_ok());
    assert!(state.require_version("v0.7.9").is_err());
}

#[test]
fn 拒绝损坏或缺少目标安装程序的压缩包() {
    let (file, mut update) = archive("测试_1.0.0_x64-setup.exe");
    update.sha256 = "00".repeat(32);
    assert!(Installer::prepare(file, &update).is_err());
    let (file, mut update) = archive("测试_1.0.0_x64-setup.exe");
    update.installer_sha256 = "00".repeat(32);
    assert!(Installer::prepare(file, &update).is_err());
    let (file, mut update) = archive("测试_1.0.0_x64-setup.exe");
    update.total_bytes += 1;
    assert!(Installer::prepare(file, &update).is_err());
    for name in ["测试_1.0.1_x64-setup.exe", "../测试_1.0.0_x64-setup.exe"] {
        let (file, update) = archive(name);
        assert!(Installer::prepare(file, &update).is_err());
    }
}

#[tokio::test]
#[ignore = "访问 GitHub 并下载实际发布包，仅验证安装文件，不启动安装程序"]
async fn 核对仓库正式版安装包() {
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let update = latest(
        &Version::new(0, 0, 0),
        config["productName"].as_str().unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    let installer = package::download(&update, |p| {
        println!("{}", serde_json::to_string(&p).unwrap());
    })
    .await
    .unwrap();
    installer.verified_file().unwrap();
    let mut magic = [0u8; 2];
    File::open(installer.path())
        .unwrap()
        .read_exact(&mut magic)
        .unwrap();
    assert_eq!(&magic, b"MZ");
}
