use super::*;
use std::{
    fs,
    io::{Cursor, Write},
    sync::atomic::AtomicBool,
};
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn zip(files: &[(&str, &[u8])]) -> Cursor<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (path, bytes) in files {
        zip.start_file(*path, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap()
}

#[tokio::test]
async fn 批量导入按实例分发并在更新时保留各自的数据() {
    use crate::{
        app_state::tests::{test_instance, test_runtime},
        ark_config::server_binary_dir,
        models::ServerStatus,
    };
    let temp = tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let root = |id: &str| server_binary_dir(&temp.path().join(id)).join("ArkApi/Plugins");
    for id in ["a", "b", "running", "missing", "other"] {
        let status = if id == "running" {
            ServerStatus::Running
        } else {
            ServerStatus::Stopped
        };
        let mut instance = test_instance(id, status);
        instance.pid = None;
        instance.install_path = temp.path().join(id).to_string_lossy().into_owned();
        let dir = server_binary_dir(Path::new(&instance.install_path));
        fs::create_dir_all(dir.join("ArkApi")).unwrap();
        fs::write(dir.join("ArkAscendedServer.exe"), b"test").unwrap();
        if id != "missing" {
            fs::write(dir.join(CORE), b"test").unwrap();
            fs::write(dir.join("AsaApiLoader.exe"), b"test").unwrap();
        }
        runtime.upsert_instance(instance).unwrap();
    }
    let targets = |ids: &[&str], folder: Option<&str>| {
        ids.iter()
            .map(|id| Target {
                instance_id: id.to_string(),
                folder: folder.map(str::to_string),
            })
            .collect::<Vec<_>>()
    };
    let import = |source| Operation::Import {
        resource_id: None,
        source,
    };
    let package = zip(&[
        ("Demo/Demo.dll", b"first"),
        ("Demo/config.json", b"default"),
    ]);
    let path = temp.path().join("plugin.zip");
    fs::write(&path, package.get_ref()).unwrap();
    let desktop = || import(ImportSource::DesktopPath(path.clone()));
    let selection = || targets(&["a", "running", "missing", "b"], None);
    assert!(
        distribute(&runtime, selection(), desktop(), false, true)
            .await
            .is_err()
    );
    assert!(
        distribute(&runtime, targets(&["a", "a"], None), desktop(), true, true)
            .await
            .is_err()
    );
    assert!(!root("a").exists());
    let first = distribute(&runtime, selection(), desktop(), true, true)
        .await
        .unwrap();
    assert_eq!(first.len(), 4);
    for result in first {
        assert_eq!(
            result.ok,
            matches!(result.instance_id.as_str(), "a" | "b"),
            "{result:?}"
        );
    }
    for id in ["running", "missing", "other"] {
        assert!(!root(id).exists());
    }
    for id in ["a", "b"] {
        assert_eq!(fs::read(root(id).join("Demo/Demo.dll")).unwrap(), b"first");
        fs::write(root(id).join("Demo/config.json"), id).unwrap();
    }
    let new = zip(&[("Demo.dll", b"second"), ("config.json", b"overwrite")]);
    let web = import(ImportSource::ZipBase64(Base64::encode_string(
        new.get_ref(),
    )));
    let second = distribute(&runtime, targets(&["a", "b"], None), web, false, true)
        .await
        .unwrap();
    assert!(second.iter().all(|r| r.ok), "{second:?}");
    for id in ["a", "b"] {
        assert_eq!(fs::read(root(id).join("Demo/Demo.dll")).unwrap(), b"second");
        assert_eq!(
            fs::read_to_string(root(id).join("Demo/config.json")).unwrap(),
            id
        );
    }
    let mut remove = targets(&["a", "b"], Some("Demo"));
    remove[0].folder = Some("..".into());
    let results = distribute(&runtime, remove, Operation::Uninstall {}, false, true)
        .await
        .unwrap();
    assert!(!results[0].ok && results[1].ok);
    assert!(root("a").join("Demo/Demo.dll").is_file());
    assert!(!root("b").join("Demo").exists());
}

#[test]
fn 保持单实例插件请求兼容并拒绝批量目标携带路径() {
    use serde_json::json;
    for value in [
        json!({"kind":"download","resourceId":1}),
        json!({"kind":"import","source":{"zipBase64":"AA=="},"folder":"Demo"}),
        json!({"kind":"uninstall","folder":"Demo"}),
        json!({"kind":"associate","resourceId":2,"folder":"Demo"}),
    ] {
        assert!(
            serde_json::from_value::<Action>(value.clone()).is_ok(),
            "{value}"
        );
    }
    assert!(
        serde_json::from_value::<Target>(json!({"instanceId":"a","installPath":"other"})).is_err()
    );
}

#[test]
fn update_preserves_configuration_and_data_and_uninstalls_only_selected_plugin() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("ArkApi/Plugins");
    fs::create_dir_all(root.join("Other")).unwrap();
    fs::write(root.join("Other/Other.dll"), "other").unwrap();
    let cancel = AtomicBool::new(false);
    let v1 = zip(&[
        ("ArkApi/Plugins/Shop/Shop.dll", b"first"),
        (
            "ArkApi/Plugins/Shop/PluginInfo.json",
            br#"{"Version":1.10}"#,
        ),
        ("ArkApi/Plugins/Shop/config.json", b"default"),
        ("ArkApi/Plugins/Shop/Old.pdb", b"old"),
    ]);
    package::install(v1, &root, None, Some(34), None, &cancel).unwrap();
    assert_eq!(
        installed::list(&root)
            .unwrap()
            .iter()
            .find(|p| p.folder == "Shop")
            .unwrap()
            .version
            .as_deref(),
        Some("1.10")
    );
    fs::write(root.join("Shop/config.json"), "custom").unwrap();
    fs::write(root.join("Shop/points.db"), "points").unwrap();
    let v2 = zip(&[
        ("Shop.dll", b"second"),
        ("PluginInfo.json", br#"{"Version":"2.10.3"}"#),
        ("config.json", b"new default"),
    ]);
    package::install(v2, &root, Some("Shop"), Some(34), None, &cancel).unwrap();
    let installed = installed::list(&root).unwrap();
    let shop = installed.iter().find(|p| p.folder == "Shop").unwrap();
    assert_eq!(shop.version.as_deref(), Some("2.10.3"));
    assert_eq!(shop.resource_id, Some(34));
    assert_eq!(fs::read(root.join("Shop/config.json")).unwrap(), b"custom");
    assert_eq!(fs::read(root.join("Shop/points.db")).unwrap(), b"points");
    assert_eq!(fs::read(root.join("Shop/Shop.dll")).unwrap(), b"second");
    assert!(!root.join("Shop/Old.pdb").exists());
    package::uninstall(&root, "Shop").unwrap();
    assert_eq!(installed::list(&root).unwrap().len(), 1);
    assert!(root.join("Other/Other.dll").is_file());
}

#[test]
fn rejects_conflicting_targets_and_invalid_packages_before_changing_live_files() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("Plugins");
    fs::create_dir_all(root.join("Shop")).unwrap();
    fs::write(root.join("Shop/Shop.dll"), "old").unwrap();
    let cancel = AtomicBool::new(false);
    for files in [
        vec![("Shop/Shop.dll", &b"new"[..]), ("../other.dll", b"bad")],
        vec![
            ("Shop/Shop.dll", b"new"),
            ("Shop/.asa-manager-plugin.json", b"bad"),
        ],
        vec![("Shop/Shop.dll", b"new"), ("Shop/SHOP.dll", b"duplicated")],
        vec![("Shop/Shop.dll", b"new"), ("Other/Other.dll", b"other")],
        vec![("Other.dll", b"other")],
        vec![("Shop.dll", b"")],
    ] {
        assert!(package::install(zip(&files), &root, Some("Shop"), None, None, &cancel).is_err());
        assert_eq!(fs::read(root.join("Shop/Shop.dll")).unwrap(), b"old");
    }
    assert!(
        package::install(
            zip(&[("Shop.dll", b"new")]),
            &root,
            None,
            None,
            None,
            &cancel
        )
        .is_err()
    );
    assert!(package::uninstall(&root, "..").is_err());
    assert!(installed::list(&root).unwrap()[0].version.is_none());
}

#[test]
fn zip_update_migrates_an_asa_folder_alias_and_keeps_instance_data() {
    let cancel = AtomicBool::new(false);
    for recorded_id in [None, Some(96)] {
        let temp = tempdir().unwrap();
        let root = temp.path().join("Plugins");
        let old = root.join("UnicodeRCONASA");
        fs::create_dir_all(old.join("data")).unwrap();
        fs::write(old.join("UnicodeRCONASA.dll"), b"old").unwrap();
        fs::write(old.join("UnicodeRCONASA.dll.ArkApi"), b"queued").unwrap();
        fs::write(
            old.join("PluginInfo.json"),
            br#"{"FullName":"UnicodeRCON ASA","Version":1.0}"#,
        )
        .unwrap();
        fs::write(old.join("config.json"), b"custom config").unwrap();
        fs::write(old.join("data/players.db"), b"players").unwrap();
        if recorded_id.is_some() {
            installed::write_record(
                &old,
                &installed::Record {
                    resource_id: recorded_id,
                    ..Default::default()
                },
            )
            .unwrap();
        }
        let update = zip(&[
            ("UnicodeRCON/UnicodeRCON.dll", &b"new"[..]),
            (
                "UnicodeRCON/PluginInfo.json",
                br#"{"FullName":"UnicodeRCON","Version":1.3}"#,
            ),
            ("UnicodeRCON/config.json", b"default config"),
        ]);
        package::install(
            update,
            &root,
            Some("UnicodeRCONASA"),
            Some(96),
            None,
            &cancel,
        )
        .unwrap();
        let new = root.join("UnicodeRCON");
        assert!(!old.exists());
        assert_eq!(fs::read(new.join("UnicodeRCON.dll")).unwrap(), b"new");
        assert!(!new.join("UnicodeRCONASA.dll").exists());
        assert!(!new.join("UnicodeRCONASA.dll.ArkApi").exists());
        assert_eq!(fs::read(new.join("config.json")).unwrap(), b"custom config");
        assert_eq!(fs::read(new.join("data/players.db")).unwrap(), b"players");
        let plugins = installed::list(&root).unwrap();
        assert_eq!(plugins.len(), 1);
        assert_eq!(plugins[0].folder, "UnicodeRCON");
        assert_eq!(plugins[0].resource_id, Some(96));
        assert_eq!(plugins[0].version.as_deref(), Some("1.3"));
    }
}

#[test]
fn renamed_update_keeps_both_directories_when_the_destination_is_occupied() {
    let temp = tempdir().unwrap();
    let root = temp.path().join("Plugins");
    fs::create_dir_all(root.join("Demo")).unwrap();
    fs::write(root.join("Demo/Demo.dll"), b"old").unwrap();
    fs::create_dir(root.join("DemoASA")).unwrap();
    fs::write(root.join("DemoASA/keep.txt"), b"other").unwrap();
    let package = zip(&[("DemoASA/DemoASA.dll", b"new")]);
    let error = package::install(
        package,
        &root,
        Some("Demo"),
        None,
        None,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(error.contains("已存在"), "{error}");
    assert_eq!(fs::read(root.join("Demo/Demo.dll")).unwrap(), b"old");
    assert_eq!(fs::read(root.join("DemoASA/keep.txt")).unwrap(), b"other");
    assert!(!root.join("DemoASA/DemoASA.dll").exists());
}

#[test]
fn 官网分发十台实例后重读均显示完整发布版本() {
    let temp = tempdir().unwrap();
    let file = zip(&[
        ("Z-Pulse/Z-Pulse.dll", b"test only"),
        ("Z-Pulse/PluginInfo.json", br#"{"Version":1.1}"#),
    ]);
    let mut operation = Prepared::Install {
        package: package::prepare(file).unwrap(),
        resource_id: Some(88),
        version: Some("1.1.3".into()),
        update_matching: false,
    };
    for i in 0..10 {
        let root = temp.path().join(i.to_string()).join("ArkApi/Plugins");
        operation
            .apply(&root, None, &AtomicBool::new(false))
            .unwrap();
        let installed = installed::list(&root).unwrap();
        assert_eq!(installed[0].version.as_deref(), Some("1.1.3"));
        assert_eq!(installed[0].resource_id, Some(88));
    }
}

#[test]
fn published_version_only_applies_while_the_installed_binary_matches() {
    let work = tempdir().unwrap();
    let root = work.path().join("Plugins");
    let file = zip(&[
        ("Demo.dll", b"one"),
        ("PluginInfo.json", br#"{"Version":1.23}"#),
    ]);
    package::install(
        file,
        &root,
        None,
        Some(7),
        Some("1.2.3"),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        installed::list(&root).unwrap()[0].version.as_deref(),
        Some("1.2.3")
    );
    fs::write(root.join("Demo/Demo.dll"), b"two").unwrap();
    assert_eq!(
        installed::list(&root).unwrap()[0].version.as_deref(),
        Some("1.23")
    );
}

#[tokio::test]
#[ignore = "从公开 ASA 资源目录下载官方插件，只在临时实例目录中验证"]
async fn live_catalog_and_official_plugin_lifecycle() {
    let catalog = catalog::list(true).await.unwrap();
    let paid = catalog.items.iter().filter(|r| r.paid).count();
    let plugin = catalog.items.iter().find(|r| r.id == 34).unwrap();
    assert!(paid > 0 && paid < catalog.items.len());
    assert!(!catalog.items.iter().any(|r| r.id == 31));
    assert!(
        catalog::download(catalog.items.iter().find(|r| r.paid).unwrap())
            .await
            .is_err()
    );
    let file = catalog::download(plugin).await.unwrap();
    let work = tempdir().unwrap();
    let root = work.path().join("Plugins");
    let cancel = AtomicBool::new(false);
    package::install(
        package::open_package(file.zip.path()).unwrap(),
        &root,
        None,
        Some(plugin.id),
        Some(&file.version),
        &cancel,
    )
    .unwrap();
    let local = installed::list(&root).unwrap().remove(0);
    println!(
        "ASA 插件共 {} 项，免费 {} 项，收费 {paid} 项。已安装 {} {:?}",
        catalog.items.len(),
        catalog.items.len() - paid,
        local.folder,
        local.version
    );
    assert!(local.version.is_some());
    package::install(
        package::open_package(file.zip.path()).unwrap(),
        &root,
        Some(&local.folder),
        Some(plugin.id),
        Some(&file.version),
        &cancel,
    )
    .unwrap();
    package::uninstall(&root, &local.folder).unwrap();
    assert!(installed::list(&root).unwrap().is_empty());
}
