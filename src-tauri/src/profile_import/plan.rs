use super::{
    Reservations,
    fields::{Sources, string},
    launch::{LOG, PROFILE, latest_launch},
    review::{Decision, Preview, Review},
    settings::import_settings,
};
use crate::{
    app_state::AppRuntime,
    ark_config,
    ark_config_values::{is_directory_name, launch_arg_tokens},
    instance_config_import::read_install_config,
    instance_config_import_ini::IniFile,
    instance_config_import_paths::path_text,
    instance_runtime_config::{install_path_key, normalize_path_text, validate_instance_payload},
    models::AddInstancePayload,
    path_security,
    server_maps::MAPS,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub(super) struct Plan {
    pub row: Preview,
    pub payload: Option<AddInstancePayload>,
}

fn install_root(runtime: &AppRuntime, raw: &str, desktop: bool) -> Result<PathBuf, String> {
    let path = normalize_path_text(raw);
    if !path.is_absolute() {
        return Err("请指定运行管理器主机上的服务端安装目录".into());
    }
    let path = path
        .canonicalize()
        .map_err(|_| format!("找不到服务端目录 {raw}，可重新指定"))?;
    if !path.is_dir() {
        return Err("服务端安装位置必须是文件夹".into());
    }
    let bin = ark_config::server_binary_dir(&path);
    let asa = bin.join("ArkAscendedServer.exe");
    if !desktop || !asa.is_file() {
        path_security::ensure_managed_path_allowed(runtime, &path)?;
    }
    if !asa.is_file() && bin.join("ShooterGameServer.exe").is_file() {
        return Err("此目录是 ARK: Survival Evolved 服务端，请选择 ASA 安装目录".into());
    }
    let cfg = ark_config::install_config_dir(&path);
    if !asa.is_file()
        && !IniFile::ALL
            .iter()
            .any(|file| cfg.join(file.name()).is_file())
    {
        return Err("所选目录没有 ASA 服务端程序或 WindowsServer 配置".into());
    }
    super::inside(&path, &asa)?;
    for file in IniFile::ALL {
        super::inside(&path, &cfg.join(file.name()))?;
    }
    Ok(path)
}

pub(super) fn prepare(
    runtime: &AppRuntime,
    file: &super::ProfileFile,
    desktop: bool,
    used: &mut Reservations,
    decision: Option<&Decision>,
) -> Plan {
    let mut row = Preview {
        file_name: file.name.clone(),
        name: file.name.clone(),
        ..Default::default()
    };
    let result = build(runtime, file, desktop, used, decision, &mut row);
    let payload = match result {
        Ok(p) => p,
        Err(error) => {
            row.error = Some(error);
            None
        }
    };
    Plan { row, payload }
}

fn build(
    runtime: &AppRuntime,
    file: &super::ProfileFile,
    desktop: bool,
    used: &mut Reservations,
    decision: Option<&Decision>,
    row: &mut Preview,
) -> Result<Option<AddInstancePayload>, String> {
    let p: Value = serde_json::from_str(file.content.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("配置 JSON 无效（第 {} 行，第 {} 列）", e.line(), e.column()))?;
    if ![
        "ProfileID",
        "ProfileName",
        "InstallDirectory",
        "ServerMap",
        "ServerName",
    ]
    .iter()
    .any(|k| p.get(k).is_some())
    {
        return Err("无法识别此文件的 .profile 配置结构".into());
    }
    let text = |k| string(&p, k);
    let args = launch_arg_tokens(p["AdditionalArgs"].as_str().unwrap_or_default());
    row.name = text("ProfileName")
        .filter(|s| !s.is_empty())
        .or_else(|| text("ServerName"))
        .unwrap_or_else(|| file.name.clone());
    let directory = file
        .install_path
        .clone()
        .or_else(|| text("InstallDirectory"))
        .unwrap_or_default();
    row.needs_path = true;
    let root = install_root(runtime, &directory, desktop)?;
    row.needs_path = false;
    let install = path_text(&root);
    row.install_path = install.clone();
    let path_key = install_path_key(&install);
    let id = text("ProfileID")
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 100
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
        .unwrap_or_else(|| format!("profile-{:x}", Sha256::digest(path_key.as_bytes())));
    if used.paths.contains(&path_key) {
        row.skipped = true;
        return Ok(None);
    }
    if used.ids.contains(&id) {
        return Err("同一实例 ID 已指向其他安装目录".into());
    }

    let mut ini = read_install_config(&root, &ark_config::install_config_dir(&root))?;
    let log = latest_launch(&root)?;
    let inferred_root = text("CrossArkClusterId")
        .as_deref()
        .filter(|id| is_directory_name(id))
        .and_then(|id| {
            root.parent()?
                .parent()
                .filter(|dir| dir.join("clusters").join(id).is_dir())
        })
        .filter(|_| p["ClusterDirOverride"].as_bool() == Some(true))
        .map(path_text);
    let evidence =
        serde_json::to_vec(&(&p, &ini, &log, &inferred_root)).map_err(|e| e.to_string())?;
    row.revision = format!("{:x}", Sha256::digest(evidence));
    if decision.is_some_and(|d| d.revision != row.revision) {
        return Err("来源在预览后已变化，请重新预览此批配置".into());
    }
    let mut review = Review {
        issues: vec![],
        unresolved: false,
        answers: decision.map(|d| &d.answers),
    };
    let missing = [IniFile::User, IniFile::Game]
        .into_iter()
        .map(|f| f.name())
        .filter(|name| !ini.found_files.iter().any(|p| Path::new(p).ends_with(name)))
        .collect::<Vec<_>>();
    review.missing_ini(&missing);
    let sources = Sources {
        profile: &p,
        ini: &ini,
        log: &log,
        args: &args,
    };
    let (name, map, mode) = sources.session(&mut review, used);
    let (game_port, rcon_port, max_players) = sources.network(&mut review, used);
    let (cluster, cluster_dir) = sources.cluster(&mut review, inferred_root);
    let password = sources.credential(
        &mut review,
        "serverPassword",
        "进服密码",
        "ServerPassword",
        false,
    );
    let admin = sources.credential(
        &mut review,
        "adminPassword",
        "管理员密码",
        "AdminPassword",
        true,
    );
    let spectator = sources.credential(
        &mut review,
        "spectatorPassword",
        "旁观者密码",
        "SpectatorPassword",
        false,
    );
    let mods = sources.mods(&mut review)?;
    let custom = sources.remaining_args();
    let alt = review.field(
        "altSaveDirectoryName",
        "自定义存档目录名",
        false,
        [(PROFILE, text("AltSaveDirectoryName")), (LOG, log.alt_save)],
    );
    let alt = if !alt.is_empty() && !is_directory_name(&alt) {
        review.correction(
            "altSaveDirectoryName",
            "自定义存档目录名",
            "请输入单个存档文件夹名".into(),
            &alt,
        )
    } else {
        alt
    };

    ini.config["customLaunchArgs"] = json!(custom);
    ini.config["spectatorPassword"] = json!(spectator);
    ini.config["altSaveDirectoryName"] = json!(alt);
    import_settings(&p, &mut ini.config, &mut review)?;
    let exe = ark_config::asa_server_executable(&root);
    row.api_setup = p["EnableArkApi"].as_bool() == Some(true)
        && !crate::asa_server_api::ApiInstallation::detect(&exe).ready();
    row.legacy_wipe_schedule = p["EnableWildDinoWipeFixedTime"].as_bool() == Some(true)
        || p["EnableWildDinoWipeInterval"].as_bool() == Some(true);
    let (map_code, map_name) = MAPS
        .iter()
        .find(|m| m.code.eq_ignore_ascii_case(&map))
        .map(|m| (m.code.clone(), m.name.clone()))
        .unwrap_or_else(|| (map.clone(), map.clone()));
    let payload = AddInstancePayload {
        id: Some(id.clone()),
        name: name.clone(),
        map: map_name,
        map_code,
        mode: mode.clone(),
        status: None,
        players: None,
        game_port,
        max_players,
        install_path: install,
        rcon_port,
        cluster_id: cluster,
        cluster_dir_override: cluster_dir,
        server_password: password,
        admin_password: admin,
        // 创建时此值保存为后续自动更新策略；批量接管仅发列表刷新事件。
        auto_install: p["EnableAutoUpdate"].as_bool().unwrap_or(false),
        description: String::new(),
        imported_config: Some(ini.config),
        imported_mods: Some(mods),
    };
    row.issues = review.issues;
    if !review.unresolved {
        validate_instance_payload(&payload)?;
        if !["PvE", "PvP"].contains(&mode.as_str())
            || max_players == 0
            || (!alt.is_empty() && !is_directory_name(&alt))
            || !map
                .chars()
                .all(|c| c.is_alphanumeric() || "_./-".contains(c))
        {
            return Err("请核对游戏模式、地图代号、人数上限、存档目录名和 MOD ID 的格式".into());
        }
        if used.names.contains(&name.to_lowercase())
            || used.ports.contains(&game_port)
            || used.ports.contains(&rcon_port)
        {
            return Err("实例名称或端口仍然重复，请重新选择".into());
        }
    }
    used.ids.insert(id);
    used.paths.insert(path_key);
    used.names.insert(name.to_lowercase());
    used.ports.extend([game_port, rcon_port]);
    Ok((!review.unresolved).then_some(payload))
}
