use super::{available_test_ports, test_runtime};
use crate::{
    ark_config,
    profile_import::{self, Decision, Preview, ProfileFile},
};
use serde_json::json;
use std::{collections::BTreeMap, fs, path::Path};

fn profile(root: &Path, label: &str, with_log: bool) -> ProfileFile {
    let install = root.join("Servers").join(label);
    let config = ark_config::install_config_dir(&install);
    let bin = ark_config::server_binary_dir(&install);
    fs::create_dir_all(&config).unwrap();
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(root.join("clusters/shared")).unwrap();
    fs::write(bin.join("ArkAscendedServer.exe"), []).unwrap();
    fs::write(
        config.join("Game.ini"),
        "[/Script/ShooterGame.ShooterGameMode]\n",
    )
    .unwrap();
    let (game, rcon) = available_test_ports();
    fs::write(config.join("GameUserSettings.ini"), format!("[SessionSettings]\nSessionName={label}\nPort={game}\n[ServerSettings]\nServerPVE=True\nRCONPort={rcon}\nServerAdminPassword=fixture-only\n[MyMod]\n+Option=first\n+Option=second\n")).unwrap();
    if with_log {
        let logs = install.join("ShooterGame/Saved/Logs");
        fs::create_dir_all(&logs).unwrap();
        fs::write(logs.join("ShooterGame.log"), format!("[2026.01.01-00.00.00:000][ 42]Commandline: Ragnarok_WP?listen -WinLiveMaxPlayers=10?AltSaveDirectoryName=bakdata -mods=33,11 -clusterid=shared -ClusterDirOverride=\"{}\"\n",root.display())).unwrap();
    }
    let doc = json!({"ProfileID":label, "ProfileName":label, "InstallDirectory":install,"ServerName":label,
        "ServerMap":"Ragnarok_WP","ServerPort":game,"RCONPort":rcon,"MaxPlayers":10,
        "AdminPassword":"fixture-only","AdditionalArgs":"-NoGameAnalytics -mods=33,11,7","ServerModIds":"",
        "ClusterDirOverride":true,"CrossArkClusterId":"shared","AltSaveDirectoryName":"bakdata",
        "UseStore":true,"BackupTransferPlayerDatas":true,"NewSaveFormat":true});
    ProfileFile {
        name: format!("{label}.profile"),
        content: doc.to_string(),
        install_path: None,
    }
}

fn decision(row: &Preview, answers: serde_json::Value) -> Decision {
    serde_json::from_value(json!({"revision":row.revision,"answers":answers})).unwrap()
}

#[test]
fn 批量预览只列真实冲突且选择日志能原序接管并幂等重试() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("legacy data");
    let runtime = test_runtime(temp.path());
    let files = [
        profile(&root, "Ready", false),
        profile(&root, "Ragnarok", true),
    ];
    let gus =
        ark_config::install_config_dir(&root.join("Servers/Ragnarok")).join("GameUserSettings.ini");
    let original = fs::read(&gus).unwrap();
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    assert!(rows[0].issues.is_empty() && rows[0].error.is_none());
    assert_eq!(
        rows[1].issues.iter().map(|i| i.key).collect::<Vec<_>>(),
        ["mods"]
    );
    let issue = &rows[1].issues[0];
    assert_eq!(
        issue
            .choices
            .iter()
            .map(|c| c.value.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["33,11,7", "33,11"]
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("fixture-only")
    );
    assert!(runtime.list_instances().unwrap().is_empty());
    assert_eq!(fs::read(&gus).unwrap(), original);
    let mut decisions = BTreeMap::from([(files[1].name.clone(), decision(&rows[1], json!({})))]);
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "failed"
    );
    assert_eq!(fs::read(&gus).unwrap(), original);
    decisions.insert(files[0].name.clone(), decision(&rows[0], json!({})));
    decisions.insert(
        files[1].name.clone(),
        decision(&rows[1], json!({"mods":{"source":"最近启动日志"}})),
    );
    let results = profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap();
    assert!(
        results.iter().all(|r| r.status == "imported"),
        "{:?}",
        results.iter().map(|r| &r.message).collect::<Vec<_>>()
    );
    let instance = runtime.get_instance("Ragnarok").unwrap();
    assert_eq!(instance.max_players, 10);
    assert_eq!(instance.cluster_id, "shared");
    let cfg = runtime.get_config("Ragnarok").unwrap();
    let mods = runtime.get_mods("Ragnarok").unwrap();
    let args = ark_config::build_launch_arguments(&instance, &cfg, &mods);
    assert!(args[0].contains("?AltSaveDirectoryName=bakdata"));
    assert!(args.contains(&"-usestore".into()));
    assert!(args.contains(&"-BackupTransferPlayerDatas".into()));
    assert!(
        !args.iter().any(|s| s.eq_ignore_ascii_case("-newsaveformat")
            || s.eq_ignore_ascii_case("-converttostore"))
    );
    assert_eq!(
        args.iter()
            .filter(|s| s.starts_with("-mods="))
            .collect::<Vec<_>>(),
        ["-mods=33,11"]
    );
    assert!(args.contains(&"-NoGameAnalytics".into()));
    assert!(args.contains(&format!("-ClusterDirOverride={}", root.display())));
    let written = fs::read_to_string(&gus).unwrap();
    assert!(written.contains("+Option=first") && written.contains("+Option=second"));
    let retry = profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap();
    assert!(retry.iter().all(|r| r.status == "skipped"));
    assert_eq!(runtime.list_instances().unwrap().len(), 2);
}

#[cfg(windows)]
#[test]
fn 集群目录的等价路径只合并同一目录() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(tmp.path());
    let mut file = profile(tmp.path(), "Cluster", true);
    let mut doc: serde_json::Value = serde_json::from_str(&file.content).unwrap();
    let clusters = tmp.path().join("clusters");
    for (directory, expected) in [
        (clusters.join(".."), vec!["mods"]),
        (clusters, vec!["clusterDirOverride", "mods"]),
    ] {
        doc["ClusterDirOverride"] = json!(directory);
        file.content = doc.to_string();
        let rows =
            profile_import::preview_batch(&runtime, std::slice::from_ref(&file), true).unwrap();
        assert!(rows[0].error.is_none());
        assert_eq!(
            rows[0].issues.iter().map(|i| i.key).collect::<Vec<_>>(),
            expected
        );
    }
}

#[test]
fn 存储参数可从日志补全且手填参数不重复并可选择默认存档目录() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(tmp.path());
    let mut file = profile(tmp.path(), "Storage", true);
    let mut p: serde_json::Value = serde_json::from_str(&file.content).unwrap();
    p.as_object_mut()
        .unwrap()
        .remove("BackupTransferPlayerDatas");
    p["AdditionalArgs"] = json!(r#"-Hint="keep -usestore here" "-UseStore" -mods=33,11"#);
    file.content = p.to_string();
    let log = tmp
        .path()
        .join("Servers/Storage/ShooterGame/Saved/Logs/ShooterGame.log");
    fs::write(
        log,
        "Commandline: Ragnarok_WP?listen -mods=33,11 -usestore -BackupTransferPlayerDatas\n",
    )
    .unwrap();
    let files = [file];
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    assert_eq!(
        rows[0].issues.iter().map(|i| i.key).collect::<Vec<_>>(),
        ["altSaveDirectoryName"]
    );
    let decisions = BTreeMap::from([(
        files[0].name.clone(),
        decision(
            &rows[0],
            json!({"altSaveDirectoryName":{"source":"最近启动日志"}}),
        ),
    )]);
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "imported"
    );
    let instance = runtime.get_instance("Storage").unwrap();
    let cfg = runtime.get_config("Storage").unwrap();
    let args = ark_config::build_launch_arguments(&instance, &cfg, &[]);
    assert_eq!(
        args.iter()
            .filter(|a| a.eq_ignore_ascii_case("-usestore"))
            .count(),
        1
    );
    assert!(args.contains(&"-Hint=keep -usestore here".into()));
    assert!(args.contains(&"-BackupTransferPlayerDatas".into()));
    assert!(!args[0].contains("AltSaveDirectoryName"));
}

#[test]
fn 过期预览和损坏配置不会覆盖磁盘且缺失值可补填() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let mut file = profile(temp.path(), "Missing", false);
    let mut doc: serde_json::Value = serde_json::from_str(&file.content).unwrap();
    doc.as_object_mut().unwrap().remove("MaxPlayers");
    file.content = doc.to_string();
    let files = [
        file,
        ProfileFile {
            name: "broken.profile".into(),
            content: "{".into(),
            install_path: None,
        },
    ];
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    assert_eq!(rows[0].issues.len(), 1);
    assert_eq!(rows[0].issues[0].key, "maxPlayers");
    assert!(rows[1].error.is_some());
    let decisions = BTreeMap::from([(
        files[0].name.clone(),
        decision(&rows[0], json!({"maxPlayers":{"text":"15"}})),
    )]);
    let cfg = ark_config::install_config_dir(&temp.path().join("Servers/Missing")).join("Game.ini");
    fs::write(
        &cfg,
        "[/Script/ShooterGame.ShooterGameMode]\nMatingIntervalMultiplier=3.5\n",
    )
    .unwrap();
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "failed"
    );
    assert!(runtime.list_instances().unwrap().is_empty());
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    let decisions = BTreeMap::from([(
        files[0].name.clone(),
        decision(&rows[0], json!({"maxPlayers":{"text":"15"}})),
    )]);
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "imported"
    );
    assert_eq!(runtime.get_instance("Missing").unwrap().max_players, 15);
}

#[test]
fn 口令冲突只显示来源且端口和目录所有权不能绕过校验() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(tmp.path());
    let first = profile(tmp.path(), "First", false);
    let mut other = profile(tmp.path(), "Other", false);
    let first_doc: serde_json::Value = serde_json::from_str(&first.content).unwrap();
    let mut other_doc: serde_json::Value = serde_json::from_str(&other.content).unwrap();
    other_doc["AdminPassword"] = json!("second-fixture-only");
    other_doc["ServerPort"] = first_doc["ServerPort"].clone();
    other.content = other_doc.to_string();
    let files = [first, other];
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    assert!(rows[1].issues.iter().any(|i| i.key == "gamePort"));
    let issue = rows[1]
        .issues
        .iter()
        .find(|i| i.key == "adminPassword")
        .unwrap();
    assert!(
        issue.secret && issue.choices.len() == 2 && issue.choices.iter().all(|c| c.value.is_none())
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("fixture-only")
    );
    let decisions = BTreeMap::from([
        (files[0].name.clone(), decision(&rows[0], json!({}))),
        (
            files[1].name.clone(),
            decision(
                &rows[1],
                json!({"adminPassword":{"source":"INI"},"gamePort":{"text":first_doc["ServerPort"].to_string()}}),
            ),
        ),
    ]);
    let result = profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap();
    assert_eq!(result[0].status, "imported");
    assert_eq!(result[1].status, "failed");
    assert_eq!(runtime.list_instances().unwrap().len(), 1);
}

#[test]
fn 缺少主配置与_web_目录边界在写入前处理() {
    let tmp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(tmp.path());
    let file = profile(tmp.path(), "Lost", false);
    let root = tmp.path().join("Servers/Lost");
    let game = ark_config::install_config_dir(&root).join("Game.ini");
    fs::remove_file(&game).unwrap();
    let files = [file];
    let rows = profile_import::preview_batch(&runtime, &files, true).unwrap();
    assert_eq!(
        rows[0].issues.iter().map(|i| i.key).collect::<Vec<_>>(),
        ["missingIni"]
    );
    let decisions = BTreeMap::from([(files[0].name.clone(), decision(&rows[0], json!({})))]);
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "failed"
    );
    assert!(!game.exists());
    let web = profile_import::preview_batch(&runtime, &files, false).unwrap();
    assert!(web[0].needs_path && web[0].error.is_some());
    let decisions = BTreeMap::from([(
        files[0].name.clone(),
        decision(&rows[0], json!({"missingIni":{"source":"使用已有配置"}})),
    )]);
    assert_eq!(
        profile_import::apply_batch(&runtime, &files, true, &decisions).unwrap()[0].status,
        "imported"
    );
    assert!(game.is_file());
}
