use super::*;
use crate::{
    ark_config,
    ark_config_game_user_settings::is_map_setting,
    import_export,
    instance_config_import::read_server_directory_config,
    instance_config_import_ini::{IniDocument, IniFile, PreservedIni},
};

const PHASE_ONE: &str = include_str!("../../instance_config_import/fixtures/phase1-export.json");

fn count_unstructured(preserved: &PreservedIni) -> usize {
    preserved
        .values()
        .flatten()
        .flat_map(|section| &section.entries)
        .filter(|entry| !is_map_setting(&entry.key.to_ascii_lowercase()))
        .count()
}

fn assert_raw_only(preserved: &PreservedIni) {
    let mut expected = vec![
        "MaxTribeLogs",
        "bDisableDefaultMapItemSets",
        "bDisableWorldBuffs",
        "bEnableWorldBuffScaling",
        "AdjustableMutagenSpawnDelayMultiplier",
        "DestroyUnconnectedWaterPipes",
        "bUseNewAIBehaviorTree",
        "ServerPerformanceMode",
        "MaxActiveActors",
        "StartTimeHour",
        "OverrideSecondsUntilBuriedTreasureAutoReveals",
        "ElementalIslandShutdownFrequencyMultiplier",
    ];
    let mut actual: Vec<_> = preserved
        .values()
        .flatten()
        .flat_map(|s| &s.entries)
        .filter(|e| !is_map_setting(&e.key.to_ascii_lowercase()))
        .map(|e| e.key.as_str())
        .collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn 第一阶段导出升级与表单清除保留未支持的属性索引() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(&temp.path().join("state"));
    let legacy: Value = serde_json::from_str(PHASE_ONE).unwrap();
    let original: PreservedIni =
        serde_json::from_value(legacy["instances"][0]["config"]["preservedIni"].clone()).unwrap();
    assert_eq!(count_unstructured(&original), 98);
    import_export::import_instances_from_content(&runtime, PHASE_ONE).unwrap();
    let mut instance = runtime.get_instance("migration").unwrap();
    instance.install_path = temp.path().join("server").display().to_string();
    runtime.upsert_instance(instance.clone()).unwrap();
    let mut config = runtime.get_config("migration").unwrap();
    assert!(config.get("visibility").is_none());
    assert_eq!(config["playerWeightPerLevel"], json!(3.0));
    assert_eq!(config["playerCraftingSpeedPerLevel"], json!(10.0));
    assert_eq!(config["cryoHospitalHoursToDrainTorpor"], json!(0.0001));
    assert_eq!(config["disablePveGamma"], true);
    assert!(!config["preservedIni"].to_string().contains("CryoHospital"));
    let preserved: PreservedIni = serde_json::from_value(config["preservedIni"].clone()).unwrap();
    assert_raw_only(&preserved);

    config["adminPassword"] = json!("fixture-local");
    config["customGameIniSettings"] =
        json!("PerLevelStatsMultiplier_Player[7]=42\nPerLevelStatsMultiplier_Player[2]=4.5");
    config["disablePveGamma"] = json!(false);
    config["playerHealthPerLevel"] = Value::Null;
    use crate::instance_config_commands::write_instance_config;
    use crate::models::InstanceConfigDraft;
    let save = |config| {
        write_instance_config(
            &runtime,
            "migration",
            InstanceConfigDraft::new(config, vec![], None),
        )
    };
    let (_, result) = save(config).unwrap();
    let game = fs::read_to_string(&result.game_ini_path).unwrap();
    assert!(game.contains("PerLevelStatsMultiplier_Player[7]=3"));
    assert_eq!(
        game.matches("PerLevelStatsMultiplier_Player[7]=").count(),
        1
    );
    assert!(!game.contains("PerLevelStatsMultiplier_Player[0]="));
    assert!(game.contains("PerLevelStatsMultiplier_Player[2]=4.5"));
    assert!(
        fs::read_to_string(&result.game_user_settings_path)
            .unwrap()
            .contains("DisablePvEGamma=False")
    );
    let stored = runtime.get_config("migration").unwrap();
    assert!(
        !stored["customGameIniSettings"]
            .as_str()
            .unwrap()
            .contains("[7]")
    );
    assert!(stored["playerHealthPerLevel"].is_null());
    // 实例库本身写入失败时也恢复已替换的 INI。
    let blocked_state = runtime.data_dir().join("manager-state.json.tmp");
    fs::create_dir(&blocked_state).unwrap();
    let mut changed = stored.clone();
    changed["playerWeightPerLevel"] = json!(11.0);
    assert!(save(changed).is_err());
    assert_eq!(runtime.get_config("migration").unwrap(), stored);
    assert_eq!(fs::read_to_string(&result.game_ini_path).unwrap(), game);
    fs::remove_dir(blocked_state).unwrap();
    // 写回失败不能把未生效的设置和迁移副本写进实例库。
    fs::remove_file(&result.engine_ini_path).unwrap();
    fs::create_dir(&result.engine_ini_path).unwrap();
    let mut modified = stored.clone();
    modified["playerWeightPerLevel"] = json!(9.0);
    let error = save(modified).unwrap_err();
    assert!(error.contains("Engine.ini"));
    assert_eq!(runtime.get_config("migration").unwrap(), stored);
    assert_eq!(fs::read_to_string(&result.game_ini_path).unwrap(), game);
}

#[test]
fn 切换和清除网卡地址时只更新会话节的绑定地址() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("network-binding", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    let mut previous = None;
    for address in [Some("192.0.2.18"), Some("2001:db8::18"), None] {
        let config = json!({ "multiHomeEnabled": true, "multiHomeAddress": address });
        let applied =
            ark_config::apply_with_previous(&instance, &config, &[], previous.as_ref()).unwrap();
        let text = fs::read_to_string(applied.game_user_settings_path).unwrap();
        let ini = IniDocument::parse(IniFile::User, &text);
        assert_eq!(ini.peek("SessionSettings", "MultiHome"), address);
        assert_eq!(ini.peek("MultiHome", "MultiHome"), Some("True"));
        previous = Some(applied.config);
    }
}

#[test]
fn 指定节中的同名键独立读写且公告保留内容() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("sections", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    let dir = ark_config::config_dir(&instance);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Game.ini"),"[/sCript/ShooterGame.ShooterGameMode]\nEnableDinoStackingDetection=False\nDinoStackingCheckRadius=32.5\nDinoStackingMaxOverlap=9\nDinoStackingChecksPerFrame=3").unwrap();
    fs::write(dir.join("GameUserSettings.ini"),"[serversettings]\nEnableDinoStackingDetection=True\nDinoStackingCheckRadius=75\nDinoStackingMaxOverlap=50\nDinoStackingChecksPerFrame=8\nMessage=模组保留\n[SessionSettings]\nMultiHome=192.0.2.30\n[MultiHome]\nMultiHome=True\n[MessageOfTheDay]\nMessage=欢迎 [ASA]=1;2\\n请遵守规则\nDuration=37\n[Ragnarok]\nEnableVolcano=False\nVolcanoInterval=0.5\n[AnotherMod]\nDuration=4").unwrap();
    let mut cfg = read_server_directory_config(&dir).unwrap().config;
    for (key, expected) in [
        ("gameDinoStackingDetection", json!(false)),
        ("serverDinoStackingDetection", json!(true)),
        ("gameDinoStackingCheckRadius", json!(32.5)),
        ("serverDinoStackingCheckRadius", json!(75.0)),
        ("gameDinoStackingMaxOverlap", json!(9)),
        ("serverDinoStackingMaxOverlap", json!(50)),
        ("gameDinoStackingChecksPerFrame", json!(3)),
        ("serverDinoStackingChecksPerFrame", json!(8)),
        ("multiHomeAddress", json!("192.0.2.30")),
        ("multiHomeEnabled", json!(true)),
        ("motdMessage", json!("欢迎 [ASA]=1;2\\n请遵守规则")),
        ("motdDuration", json!(37)),
        ("enableVolcano", json!(false)),
        ("volcanoInterval", json!(0.5)),
    ] {
        assert_eq!(cfg[key], expected, "{key}");
    }
    instance.install_path = temp.path().join("copy").display().to_string();
    let first = ark_config::apply_instance_config(&instance, &cfg, &[]).unwrap();
    assert!(first.launch_arguments.iter().any(|s| s == "-MULTIHOME"));
    cfg = first.config.clone();
    cfg["multiHomeEnabled"] = json!(false);
    cfg["motdMessage"] = Value::Null;
    cfg["serverDinoStackingCheckRadius"] = Value::Null;
    cfg["motdDuration"] = json!(0);
    cfg["gameDinoStackingChecksPerFrame"] = json!(2);
    let restored =
        ark_config::apply_with_previous(&instance, &cfg, &[], Some(&first.config)).unwrap();
    assert!(!restored.launch_arguments.iter().any(|s| s == "-MULTIHOME"));
    let text = fs::read_to_string(restored.game_user_settings_path).unwrap();
    let doc = IniDocument::parse(IniFile::User, &text);
    assert_eq!(doc.peek("ServerSettings", "DinoStackingCheckRadius"), None);
    assert_eq!(doc.peek("MessageOfTheDay", "Message"), None);
    assert_eq!(doc.peek("ServerSettings", "Message"), Some("模组保留"));
    assert_eq!(doc.peek("MessageOfTheDay", "Duration"), Some("0"));
    assert_eq!(doc.peek("AnotherMod", "Duration"), Some("4"));
    assert_eq!(doc.peek("MultiHome", "MultiHome"), Some("False"));
    assert_eq!(doc.peek("SessionSettings", "MultiHome"), Some("192.0.2.30"));
    let game = fs::read_to_string(restored.game_ini_path).unwrap();
    assert!(
        game.contains("DinoStackingCheckRadius=32.5")
            && game.contains("DinoStackingChecksPerFrame=2")
    );
}

#[test]
fn 地图选项只写显式赋值且在其他地图保留磁盘手改() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("map-fields", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    let blank = ark_config::apply_instance_config(&instance, &json!({}), &[]).unwrap();
    assert!(
        !fs::read_to_string(&blank.game_user_settings_path)
            .unwrap()
            .contains("[Ragnarok]")
    );
    let mut cfg = json!({"volcanoInterval":1.0,"valgueroMemorialEntries":"甲;乙;","worldBossKingKaijuSpawnTime":"00:05"});
    let first = ark_config::apply_instance_config(&instance, &cfg, &[]).unwrap();
    let gus = fs::read_to_string(&first.game_user_settings_path).unwrap();
    fs::write(
        &first.game_user_settings_path,
        gus.replace("VolcanoInterval=1", "VolcanoInterval=2.5"),
    )
    .unwrap();
    let island =
        ark_config::apply_with_previous(&instance, &first.config, &[], Some(&first.config))
            .unwrap();
    assert_eq!(island.config["volcanoInterval"], json!(2.5));
    instance.map_code = "Ragnarok_WP".into();
    cfg = island.config.clone();
    cfg["volcanoInterval"] = json!(3.75);
    let changed =
        ark_config::apply_with_previous(&instance, &cfg, &[], Some(&island.config)).unwrap();
    instance.install_path = temp.path().join("new").display().to_string();
    instance.map_code = "TheIsland_WP".into();
    let copied = ark_config::apply_instance_config(&instance, &changed.config, &[]).unwrap();
    let result = read_server_directory_config(&copied.config_dir)
        .unwrap()
        .config;
    assert_eq!(result["volcanoInterval"], json!(3.75));
    assert_eq!(result["valgueroMemorialEntries"], "甲;乙;");
    assert_eq!(result["worldBossKingKaijuSpawnTime"], "00:05");
}

#[test]
fn 方舟俱乐部只在对应地图加载一次所需的官方模组() {
    use crate::models::ModItem;
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("club", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    instance.map_code = "BobsMissions_WP".to_owned();
    let mods: Vec<ModItem> = ["12345", "1005639"]
        .iter()
        .map(|id| ModItem {
            id: id.to_string(),
            name: id.to_string(),
            version: String::new(),
            size: String::new(),
            enabled: *id == "12345",
            update_available: None,
        })
        .collect();
    let result = ark_config::apply_instance_config(&instance, &json!({}), &mods).unwrap();
    assert!(
        result
            .launch_arguments
            .iter()
            .any(|a| a == "-mods=1005639,12345")
    );
    assert!(
        fs::read_to_string(result.game_user_settings_path)
            .unwrap()
            .contains("ActiveMods=1005639,12345")
    );
    instance.map_code = "TheIsland_WP".to_owned();
    let args = ark_config::build_launch_arguments(&instance, &json!({}), &mods);
    assert!(args.iter().any(|a| a == "-mods=12345"));
}

#[test]
fn 非法覆盖值不会写入而历史未识别值可迁移() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("validation", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    for (key, value) in [
        ("motdMessage", json!("Hi\n[Another]")),
        ("worldBossKingKaijuSpawnTime", json!("24:80")),
        ("multiHomeAddress", json!("not-an-ip")),
        ("motdDuration", json!(1.5)),
        ("armadoggoDeathCooldown", json!(0)),
    ] {
        let mut cfg = json!({});
        cfg[key] = value;
        assert!(
            ark_config::apply_instance_config(&instance, &cfg, &[]).is_err(),
            "{key}"
        );
    }
    let dir = ark_config::config_dir(&instance);
    fs::write(dir.join("GameUserSettings.ini"),"[ServerSettings]\nWorldBossKingKaijuSpawnTime=legacy-time\n[SessionSettings]\nMultiHome=legacy-address\n").unwrap();
    let p = read_server_directory_config(&dir).unwrap().config;
    assert!(p.get("multiHomeAddress").is_none() && p.get("worldBossKingKaijuSpawnTime").is_none());
    instance.install_path = temp.path().join("restored").display().to_string();
    let result = ark_config::apply_instance_config(&instance, &p, &[]).unwrap();
    let text = fs::read_to_string(result.game_user_settings_path).unwrap();
    assert!(
        text.contains("WorldBossKingKaijuSpawnTime=legacy-time")
            && text.contains("MultiHome=legacy-address")
    );
}

#[test]
fn 旧配置升级优先采用手填设置并保留其他节() {
    let mut old: Value = serde_json::from_str(PHASE_ONE).unwrap();
    let cfg = &mut old["instances"][0]["config"];
    cfg["customGameIniSettings"] = json!("perlevelstatsmultiplier_player[7]=5.25\nOther=7");
    cfg["preservedIni"]["Game.ini"].as_array_mut().unwrap().push(json!({
        "section":"Unrelated","entries":[{"key":"PerLevelStatsMultiplier_Player[7]","value":"29"}]}));
    crate::ark_config_ini::overrides::upgrade(cfg).unwrap();
    assert_eq!(cfg["playerWeightPerLevel"], json!(5.25));
    assert_eq!(cfg["customGameIniSettings"], json!("Other=7"));
    assert!(cfg["preservedIni"].to_string().contains("29"));
}

#[test]
fn utf16_带引号空值和同名跨文件键经空目录还原() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("utf16", ServerStatus::Stopped);
    instance.install_path = temp.path().join("source").display().to_string();
    let dir = ark_config::config_dir(&instance);
    fs::create_dir_all(&dir).unwrap();
    let raw = "[mOD.Config]\r\nName=\"中文=字符\"\r\nEmpty=\r\n+List=one\r\n-List=two\r\n";
    let mut bytes = vec![0xfe, 0xff];
    for unit in raw.encode_utf16() {
        bytes.extend(unit.to_be_bytes());
    }
    fs::write(dir.join("Game.ini"), bytes).unwrap();
    fs::write(dir.join("Engine.ini"), "[MOD.Config]\r\nName=Engine\r\n").unwrap();
    let preview = read_server_directory_config(&dir).unwrap();
    instance.install_path = temp.path().join("target").display().to_string();
    let result = ark_config::apply_instance_config(&instance, &preview.config, &[]).unwrap();
    assert!(
        fs::read_to_string(&result.game_ini_path)
            .unwrap()
            .contains(raw)
    );
    assert!(
        fs::read_to_string(&result.engine_ini_path)
            .unwrap()
            .contains("[MOD.Config]\r\nName=Engine")
    );
}

#[test]
fn 物品覆盖数组含_unreal_操作时整组保留() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("ops", ServerStatus::Stopped);
    instance.install_path = temp.path().join("source").display().to_string();
    let dir = ark_config::config_dir(&instance);
    fs::create_dir_all(&dir).unwrap();
    let ops = "!ConfigOverrideItemMaxQuantity=ClearArray\r\n+ConfigOverrideItemMaxQuantity=(ItemClassString=\"Test_C\",Quantity=(MaxItemQuantity=9,bIgnoreMultiplier=True))";
    fs::write(
        dir.join("Game.ini"),
        format!("[/SCRIPT/SHOOTERGAME.SHOOTERGAMEMODE]\r\n{ops}"),
    )
    .unwrap();
    let preview = read_server_directory_config(&dir).unwrap();
    assert!(preview.config.get("itemStackOverrides").is_none());
    instance.install_path = temp.path().join("destination").display().to_string();
    let applied = ark_config::apply_instance_config(&instance, &preview.config, &[]).unwrap();
    assert!(
        fs::read_to_string(applied.game_ini_path)
            .unwrap()
            .contains(ops)
    );
}

#[test]
fn 不同地图间应用仍保留原文件中的显式值() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("map", ServerStatus::Stopped);
    instance.install_path = temp.path().display().to_string();
    instance.map_code = "LostColony_WP".into();
    let mut config = json!({"limitBunkersPerTribeNum":8});
    let first = ark_config::apply_instance_config(&instance, &config, &[]).unwrap();
    assert!(
        !fs::read_to_string(&first.game_user_settings_path)
            .unwrap()
            .contains("CrossARKAllowForeignDinoDownloads=")
    );
    instance.map_code = "Aberration_WP".into();
    config = first.config;
    config["crossArkAllowForeignDinoDownloads"] = json!(true);
    let second = ark_config::apply_instance_config(&instance, &config, &[]).unwrap();
    let text = fs::read_to_string(&second.game_user_settings_path).unwrap();
    assert!(text.contains("LimitBunkersPerTribeNum=8"));
    assert!(text.contains("CrossARKAllowForeignDinoDownloads=True"));
    instance.map_code = "TheIsland_WP".into();
    instance.install_path = temp.path().join("empty").display().to_string();
    let third = ark_config::apply_instance_config(&instance, &second.config, &[]).unwrap();
    let text = fs::read_to_string(third.game_user_settings_path).unwrap();
    assert!(
        text.contains("LimitBunkersPerTribeNum=8")
            && text.contains("CrossARKAllowForeignDinoDownloads=True")
    );
}

#[test]
fn 手改自定义块内外的同名数组保留顺序并可迁移() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("custom", ServerStatus::Stopped);
    instance.install_path = temp.path().join("original").display().to_string();
    let first = ark_config::apply_instance_config(
        &instance,
        &json!({"customGameIniSettings":"+ModItems=\"two\""}),
        &[],
    )
    .unwrap();
    let old = fs::read_to_string(&first.game_ini_path).unwrap();
    let before = old
        .find("; ASA-SERVER-MANAGER:CUSTOM-INI:customGameIniSettings:BEGIN")
        .unwrap();
    let disk = format!(
        "{}-ModItems=one\r\n{}+ModItems=three\r\n",
        &old[..before],
        &old[before..]
    );
    fs::write(&first.game_ini_path, &disk).unwrap();
    let extract = |text: &str| {
        text.lines()
            .filter(|l| l.contains("ModItems="))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let expected = extract(&disk);
    let kept = ark_config::apply_with_previous(&instance, &first.config, &[], Some(&first.config))
        .unwrap();
    assert_eq!(
        extract(&fs::read_to_string(&kept.game_ini_path).unwrap()),
        expected
    );
    instance.install_path = temp.path().join("empty").display().to_string();
    let restored = ark_config::apply_instance_config(&instance, &kept.config, &[]).unwrap();
    assert_eq!(
        extract(&fs::read_to_string(&restored.game_ini_path).unwrap()),
        expected
    );
    let mut edited = restored.config.clone();
    edited["customGameIniSettings"] = json!("+ModItems=four");
    let changed =
        ark_config::apply_with_previous(&instance, &edited, &[], Some(&restored.config)).unwrap();
    assert_eq!(
        extract(&fs::read_to_string(&changed.game_ini_path).unwrap()),
        ["+ModItems=four"]
    );
}

#[test]
fn 实服目录经实例导出导入空目录后完整恢复() {
    let temp = tempfile::tempdir().unwrap();
    let mut instance = test_instance("migration", ServerStatus::Stopped);
    instance.install_path = temp.path().join("origin").display().to_string();
    let original = ark_config::config_dir(&instance);
    fs::create_dir_all(&original).unwrap();
    for (name, data) in [
        (
            "Game.ini",
            include_str!("../../instance_config_import/fixtures/Game.ini"),
        ),
        (
            "GameUserSettings.ini",
            include_str!("../../instance_config_import/fixtures/GameUserSettings.ini"),
        ),
        (
            "Engine.ini",
            include_str!("../../instance_config_import/fixtures/Engine.ini"),
        ),
    ] {
        fs::write(original.join(name), data).unwrap();
    }
    let preview = read_server_directory_config(&original).unwrap();
    let captured: PreservedIni =
        serde_json::from_value(preview.config["preservedIni"].clone()).unwrap();
    assert_raw_only(&captured);
    let saved = ark_config::apply_instance_config(&instance, &preview.config, &preview.mods)
        .unwrap()
        .config;
    let source = test_runtime(&temp.path().join("manager1"));
    source
        .persist_change(|data| {
            data.instances.push(instance.clone());
            data.configs.insert(instance.id.clone(), saved.into());
            Ok(())
        })
        .unwrap();
    let transfer =
        import_export::export_instances_for_transfer(&source, vec![instance.id.clone()]).unwrap();
    assert!(!transfer.content.contains("fixture-only"));
    let target = test_runtime(&temp.path().join("manager2"));
    import_export::import_instances_from_content(&target, &transfer.content).unwrap();
    let mut config = target.get_config(&instance.id).unwrap();
    config["adminPassword"] = json!("new-test-password");
    instance.install_path = temp.path().join("empty").display().to_string();
    let restored = ark_config::apply_instance_config(&instance, &config, &[]).unwrap();
    for (file, sections) in &captured {
        let text = fs::read_to_string(restored.config_dir.join(file.name())).unwrap();
        let doc = IniDocument::parse(*file, &text);
        for expected in sections {
            let actual = doc
                .sections
                .iter()
                .filter(|s| s.section.eq_ignore_ascii_case(&expected.section))
                .flat_map(|s| &s.entries);
            let values: Vec<_> = actual
                .filter(|e| expected.entries.iter().any(|k| k.key == e.key))
                .map(|e| (&e.key, &e.value))
                .collect();
            assert_eq!(
                values,
                expected
                    .entries
                    .iter()
                    .map(|e| (&e.key, &e.value))
                    .collect::<Vec<_>>(),
                "{} [{}]",
                file.name(),
                expected.section
            );
        }
    }
    let restored_preview = read_server_directory_config(&restored.config_dir).unwrap();
    let catalog: Vec<_> = crate::ark_config_ini::overrides::metadata_defaults().collect();
    assert_eq!(catalog.len(), 86);
    for definition in catalog {
        let field = definition.key;
        assert!(preview.config.get(field).is_some());
        assert_eq!(
            restored_preview.config.get(field),
            preview.config.get(field)
        );
    }
    assert_eq!(restored_preview.config["playerWeightPerLevel"], json!(3.0));
    assert_eq!(
        restored_preview.config["playerCraftingSpeedPerLevel"],
        json!(10.0)
    );
    assert_eq!(
        restored_preview.config["cryoHospitalHoursToDrainTorpor"],
        json!(0.0001)
    );
    let stacks = &restored_preview.config["itemStackOverrides"];
    assert_eq!(stacks.as_array().unwrap().len(), 14);
    assert_eq!(*stacks, preview.config["itemStackOverrides"]);
    assert!(
        fs::read_to_string(&restored.engine_ini_path)
            .unwrap()
            .contains("[SystemSettings]")
    );
    let gus = fs::read_to_string(&restored.game_user_settings_path).unwrap();
    let source = IniDocument::parse(
        IniFile::User,
        include_str!("../../instance_config_import/fixtures/GameUserSettings.ini"),
    );
    let preferences: std::collections::HashSet<_> = source
        .sections
        .iter()
        .filter(|s| {
            matches!(
                s.section.as_str(),
                "ScalabilityGroups"
                    | "/Script/ShooterGame.ShooterGameUserSettings"
                    | "/Script/Engine.GameUserSettings"
                    | "Startup"
            )
        })
        .flat_map(|section| section.entries.iter().map(|e| (&section.section, &e.key)))
        .collect();
    assert_eq!(preferences.len(), 314);
    for section in [
        "[ScalabilityGroups]",
        "[/Script/ShooterGame.ShooterGameUserSettings]",
        "[/Script/Engine.GameUserSettings]",
        "[Startup]",
    ] {
        assert!(!gus.contains(section));
    }
    assert!(gus.contains("RCONEnabled=True") && gus.contains("DifficultyOffset=1"));
    let again = ark_config::apply_instance_config(&instance, &restored.config, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(again.game_user_settings_path).unwrap(),
        gus
    );
    // 引号、空值、数组操作与固定节以外的大小写均应按原文件迁移。
    let edit_path = restored.config_dir.join(IniFile::Game.name());
    let disk = fs::read_to_string(&edit_path)
        .unwrap()
        .replace("MaxTribeLogs=", "HandEdited=");
    let text = format!(
        "{disk}\r\n[Mod.Section]\r\n+Items=\"A=B\"\r\n-Items=Old\r\n.Items=New\r\n!Items=\r\n"
    );
    fs::write(&edit_path, text).unwrap();
    let saved =
        ark_config::apply_with_previous(&instance, &restored.config, &[], Some(&restored.config))
            .unwrap();
    let snapshot = saved.config["preservedIni"].to_string();
    assert!(snapshot.contains("HandEdited") && !snapshot.contains("MaxTribeLogs"));
    let written = fs::read_to_string(edit_path).unwrap();
    assert!(written.contains("+Items=\"A=B\"\r\n-Items=Old\r\n.Items=New\r\n!Items="));
}
