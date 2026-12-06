use crate::{
    ark_config_values::split_custom_args, instance_config_import_ini::decode_config_bytes,
};
use serde::Serialize;
use std::{fs, io::Read, path::Path};

pub(super) const PROFILE: &str = ".profile";
pub(super) const EXTRA: &str = ".profile 启动参数";
pub(super) const INI: &str = "INI";
pub(super) const LOG: &str = "最近启动日志";
pub(super) const USE_STORE: &str = "-usestore";
pub(super) const TRANSFER_BACKUP: &str = "-BackupTransferPlayerDatas";

#[derive(Serialize, Default)]
pub(super) struct Launch {
    pub map: Option<String>,
    pub mods: Option<String>,
    pub cluster_id: Option<String>,
    pub cluster_dir: Option<String>,
    pub alt_save: Option<String>,
    pub use_store: bool,
    pub backup_transfer_player_datas: bool,
    pub max_players: Option<String>,
    pub port: Option<String>,
    pub rcon: Option<String>,
}

pub(super) fn normal_mods(value: &str) -> String {
    let mut ids = Vec::new();
    for id in value.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        if !ids.contains(&id) {
            ids.push(id)
        }
    }
    ids.join(",")
}

pub(super) fn flag<'a>(part: &'a str, name: &str) -> Option<&'a str> {
    let (key, value) = part.split_once('=')?;
    key.eq_ignore_ascii_case(name)
        .then(|| value.trim_matches('"'))
}

pub(super) const PROFILE_FLAGS: &[&str] = &[
    "-mods",
    "-clusterid",
    "-ClusterDirOverride",
    "-WinLiveMaxPlayers",
    "-port",
];

impl Launch {
    fn parse(line: &str) -> Option<Self> {
        // 聊天、RCON 和插件消息也可能包含“Commandline”，只取引擎自身的启动记录。
        let mut command = line.trim_start();
        while command.starts_with('[') {
            command = command.split_once(']')?.1.trim_start();
        }
        if let Some(rest) = command.strip_prefix("LogInit:") {
            command = rest.trim_start();
        }
        let lower = command.to_ascii_lowercase();
        let offset = ["commandline:", "command line:"]
            .iter()
            .find(|prefix| lower.starts_with(**prefix))?
            .len();
        let args = split_custom_args(command[offset..].trim());
        let mut tokens = args.iter();
        let first = tokens.next()?;
        let map_token = if first.to_ascii_lowercase().ends_with(".exe") {
            tokens.next()?
        } else {
            first
        };
        let mut url = map_token.split('?');
        let map = url.next()?.trim_matches('"');
        if map.is_empty() || map.starts_with('-') {
            return None;
        }
        // 旧管理器也会把 ?URL 选项拼在 -WinLiveMaxPlayers 等独立参数后。
        let opts: Vec<_> = args
            .iter()
            .flat_map(|part| part.split('?').skip(1))
            .collect();
        let arg = |key| {
            args.iter()
                .rev()
                .find_map(|s| flag(s.split('?').next().unwrap_or(s), key))
                .map(str::to_owned)
        };
        let option = |key| {
            opts.iter()
                .rev()
                .find_map(|s| flag(s, key))
                .map(str::to_owned)
        };
        let has_flag = |name: &str| {
            args.iter()
                .any(|s| s.split('?').next().unwrap_or(s).eq_ignore_ascii_case(name))
        };
        Some(Self {
            map: Some(map.into()),
            mods: Some(normal_mods(&arg("-mods").unwrap_or_default())),
            cluster_id: arg("-clusterid"),
            cluster_dir: arg("-ClusterDirOverride"),
            // 一条完整的启动命令没有指定目录时，实际使用的是 SavedArks。
            alt_save: Some(
                option("AltSaveDirectoryName")
                    .or_else(|| arg("-AltSaveDirectoryName"))
                    .unwrap_or_default(),
            ),
            use_store: has_flag(USE_STORE),
            backup_transfer_player_datas: has_flag(TRANSFER_BACKUP),
            max_players: arg("-WinLiveMaxPlayers").or_else(|| option("MaxPlayers")),
            port: arg("-port").or_else(|| option("Port")),
            rcon: option("RCONPort"),
        })
    }
}

pub(super) fn latest_launch(root: &Path) -> Result<Launch, String> {
    let dir = root.join("ShooterGame/Saved/Logs");
    if !dir.is_dir() {
        return Ok(Launch::default());
    }
    crate::path_security::ensure_instance_entry_inside(root, &dir)?;
    let mut logs = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| format!("无法读取启动日志目录：{e}"))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if (name == "shootergame.log"
            || name.starts_with("shootergame-backup-") && name.ends_with(".log"))
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            logs.push((
                entry.metadata().and_then(|m| m.modified()).ok(),
                entry.path(),
            ));
        }
    }
    logs.sort_unstable_by(|a, b| b.cmp(a));
    for (_, path) in logs {
        crate::path_security::ensure_instance_entry_inside(root, &path)?;
        let mut bytes = Vec::new();
        fs::File::open(path)
            .and_then(|f| f.take(512 * 1024).read_to_end(&mut bytes))
            .map_err(|e| format!("无法读取启动日志：{e}"))?;
        if let Some(launch) = decode_config_bytes(&bytes)
            .lines()
            .rev()
            .find_map(Launch::parse)
        {
            return Ok(launch);
        }
    }
    Ok(Launch::default())
}
