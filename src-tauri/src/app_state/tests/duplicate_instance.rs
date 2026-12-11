use super::*;
use crate::{
    ark_config,
    models::{DuplicateInstancePayload, InstanceMapEdit},
};

fn duplicate_payload(name: &str, path: &Path) -> DuplicateInstancePayload {
    DuplicateInstancePayload {
        name: name.into(),
        map: InstanceMapEdit {
            name: "Club ARK".into(),
            code: "BobsMissions_WP".into(),
        },
        install_path: path.to_string_lossy().into_owned(),
    }
}

#[test]
fn 复制运行实例沿用设置和模组并仅写入目标配置() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let mut payload = test_payload(&temp.path().join("source"));
    payload.mode = "PvP".into();
    payload.auto_install = true;
    payload.imported_config = Some(json!({
        "xpMultiplier": 4.5, "spectatorPassword": "spectator", "saveInterval": 27,
        "customLaunchArgs": r#"-log -pOrT=9999?Keep=1 "?RCONPort=1234?Other=A B" -Custom="A B""#,
        "customServerSettings": "SourceOption=1", "restartOnCrash": false
    }));
    payload.imported_mods = Some(
        serde_json::from_value(json!([
            {"id":"456","name":"已启用","version":"3","size":"5 MB","enabled":true},
            {"id":"123","name":"已暂停","version":"1","size":"2 MB","enabled":false}
        ]))
        .unwrap(),
    );
    let mut source = runtime.create_instance(payload).unwrap();
    source.status = ServerStatus::Running;
    source.players = 3;
    source.pid = Some(12345);
    source.server_version = "99.1".into();
    source.last_started_at = Some("earlier".into());
    runtime.upsert_instance(source.clone()).unwrap();
    let mut last = test_instance("last", ServerStatus::Stopped);
    last.game_port = 8100;
    last.rcon_port = 32100;
    runtime.upsert_instance(last).unwrap();
    let ports = runtime.suggest_instance_ports().unwrap();

    let user_ini = ark_config::config_dir(&source).join("GameUserSettings.ini");
    let original = fs::read_to_string(&user_ini).unwrap()
        + "\r\n[MyMod]\r\n; comment\r\nEntry=A\r\nEntry=B\r\n";
    fs::write(&user_ini, &original).unwrap();
    let world = ark_config::saved_dir(&source).join("TheIsland_WP.ark");
    fs::write(&world, b"source world").unwrap();
    let target = temp.path().join("copy");
    let target_dir = ark_config::install_config_dir(&target);
    fs::create_dir_all(&target_dir).unwrap();
    fs::write(
        target_dir.join("GameUserSettings.ini"),
        "[OldMod]\r\nOld=1\r\n",
    )
    .unwrap();

    let (copy, auto_install) = runtime
        .duplicate_instance(&source.id, duplicate_payload("副本", &target))
        .unwrap();
    assert!(auto_install);
    assert_ne!(copy.id, source.id);
    assert_eq!(
        (Some(copy.game_port), Some(copy.rcon_port)),
        (ports.game_port, ports.rcon_port)
    );
    assert_eq!(
        (&copy.name[..], &copy.map[..], &copy.map_code[..]),
        ("副本", "Club ARK", "BobsMissions_WP")
    );
    assert_eq!(copy.status, ServerStatus::Stopped);
    assert_eq!(
        (copy.pid, copy.players, copy.last_started_at),
        (None, 0, None)
    );
    assert_eq!(copy.version_state, "未安装");
    assert!(copy.server_version.is_empty());
    assert_eq!(
        (
            &copy.mode,
            copy.max_players,
            &copy.cluster_id,
            &copy.description
        ),
        (
            &source.mode,
            source.max_players,
            &source.cluster_id,
            &source.description
        )
    );

    let reloaded = AppRuntime::load_directory(temp.path().into()).unwrap();
    let config = reloaded.get_config(&copy.id).unwrap();
    let source_config = runtime.get_config(&source.id).unwrap();
    for key in [
        "serverPassword",
        "adminPassword",
        "spectatorPassword",
        "xpMultiplier",
        "saveInterval",
        "clusterDirOverride",
        "restartOnCrash",
        "autoUpdateServer",
        "customServerSettings",
    ] {
        assert_eq!(config[key], source_config[key], "{key}");
    }
    let mods = reloaded.get_mods(&copy.id).unwrap();
    assert_eq!(json!(mods), json!(runtime.get_mods(&source.id).unwrap()));
    assert_eq!(
        config["customLaunchArgs"],
        r#"-log ?Keep=1 "?Other=A B" -Custom="A B""#
    );
    let args = ark_config::build_launch_arguments(
        &reloaded.get_instance(&copy.id).unwrap(),
        &config,
        &mods,
    );
    assert!(args[0].starts_with("BobsMissions_WP?listen?SessionName=副本?"));
    assert!(args[0].contains(&format!("?RCONPort={}", copy.rcon_port)));
    assert!(args.contains(&format!("-port={}", copy.game_port)));
    assert!(args.contains(&"-mods=1005639,456".into()));
    let ini = fs::read_to_string(target_dir.join("GameUserSettings.ini")).unwrap();
    for line in [
        "SessionName=副本",
        &format!("Port={}", copy.game_port),
        &format!("RCONPort={}", copy.rcon_port),
        "SourceOption=1",
        "[MyMod]\r\n; comment\r\nEntry=A\r\nEntry=B",
    ] {
        assert!(ini.contains(line), "{line}");
    }
    assert!(!ini.contains("[OldMod]"));
    assert_eq!(fs::read_to_string(user_ini).unwrap(), original);
    assert_eq!(fs::read(world).unwrap(), b"source world");
    assert!(!target.join("ShooterGame/Saved/TheIsland_WP.ark").exists());
    assert_eq!(
        runtime.get_instance(&source.id).unwrap().status,
        ServerStatus::Running
    );
}

#[test]
fn 复制校验和持久化失败均保留源实例与目标原文件() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let source_dir = temp.path().join("source");
    let mut payload = test_payload(&source_dir);
    while payload.game_port > 65505 || payload.rcon_port > 65505 {
        (payload.game_port, payload.rcon_port) = available_test_ports();
    }
    let source = runtime.create_instance(payload).unwrap();
    let target = temp.path().join("new");
    let copy =
        |name, path: &Path| runtime.duplicate_instance(&source.id, duplicate_payload(name, path));
    for path in [&source_dir, &source_dir.join("subdir"), temp.path()] {
        assert!(copy("副本", path).unwrap_err().contains("已由"));
    }
    assert!(
        copy(&source.name, &target)
            .unwrap_err()
            .contains("名称已存在")
    );
    assert!(copy(" ", &target).is_err());
    let mut bad_map = duplicate_payload("副本", &target);
    bad_map.map.code = "invalid?listen".into();
    assert!(runtime.duplicate_instance(&source.id, bad_map).is_err());
    assert!(
        runtime
            .duplicate_instance("missing", duplicate_payload("副本", &target))
            .is_err()
    );
    assert!(!target.exists());

    let dir = ark_config::install_config_dir(&target);
    fs::create_dir_all(&dir).unwrap();
    let ini = dir.join("Game.ini");
    fs::write(&ini, b"[Original]\r\nKey=Value\r\n").unwrap();
    let blocker = temp.path().join("manager-state.json.tmp");
    fs::create_dir(&blocker).unwrap();
    assert!(copy("副本", &target).is_err());
    assert_eq!(runtime.list_instances().unwrap().len(), 1);
    assert_eq!(fs::read(&ini).unwrap(), b"[Original]\r\nKey=Value\r\n");
    assert!(!dir.join("Engine.ini").exists());
    fs::remove_dir(blocker).unwrap();
    let (_, auto_install) = copy("副本", &target).unwrap();
    assert!(!auto_install);
}

#[test]
fn 新增和复制分配端口跳过系统占用与交叉冲突并处理端口耗尽() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let source = runtime
        .create_instance(test_payload(&temp.path().join("source")))
        .unwrap();
    let (listener, port) = loop {
        let listener = TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        if (1034..=65505).contains(&port)
            && [port + 20, port + 30].into_iter().all(|p| {
                p != source.game_port
                    && p != source.rcon_port
                    && system_port_unavailable_reason(p).is_none()
            })
        {
            break (listener, port);
        }
    };
    // 首个游戏候选被主机占用，第二个是已登记的 RCON 端口。
    let mut last = test_instance("last", ServerStatus::Stopped);
    last.game_port = port - 10;
    last.rcon_port = port + 10;
    runtime.upsert_instance(last.clone()).unwrap();
    let ports = runtime.suggest_instance_ports().unwrap();
    assert_eq!(
        (ports.game_port, ports.rcon_port),
        (Some(port + 20), Some(port + 30))
    );
    assert_eq!(
        runtime
            .check_instance_port(last.game_port, "gamePort")
            .unwrap()
            .suggested_port,
        ports.game_port
    );
    let target = temp.path().join("copy");
    let (copy, _) = runtime
        .duplicate_instance(&source.id, duplicate_payload("副本", &target))
        .unwrap();
    assert_eq!((copy.game_port, copy.rcon_port), (port + 20, port + 30));
    drop(listener);
    let mut end = copy;
    end.game_port = u16::MAX;
    end.rcon_port = u16::MAX - 1;
    runtime.upsert_instance(end).unwrap();
    let ports = runtime.suggest_instance_ports().unwrap();
    assert_eq!((ports.game_port, ports.rcon_port), (None, None));
    let exhausted = temp.path().join("exhausted");
    assert!(
        runtime
            .duplicate_instance(&source.id, duplicate_payload("末尾", &exhausted))
            .unwrap_err()
            .contains("端口")
    );
    assert!(!exhausted.exists());
}
