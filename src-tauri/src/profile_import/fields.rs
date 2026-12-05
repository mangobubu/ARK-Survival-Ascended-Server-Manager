use super::{
    Reservations,
    launch::{
        EXTRA, INI, LOG, Launch, PROFILE, PROFILE_FLAGS, TRANSFER_BACKUP, USE_STORE, flag,
        normal_mods,
    },
    review::Review,
};
use crate::{
    instance_config_import_mapping::parse_active_mods,
    instance_runtime_config::system_port_unavailable_reason,
    models::{ImportedServerConfigPreview, ModItem},
};
use serde_json::Value;

pub(super) fn string(value: &Value, key: &str) -> Option<String> {
    match value.get(key)? {
        Value::String(text) => Some(text.trim().to_owned()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

pub(super) struct Sources<'a> {
    pub profile: &'a Value,
    pub ini: &'a ImportedServerConfigPreview,
    pub log: &'a Launch,
    pub args: &'a [(&'a str, String)],
}

impl Sources<'_> {
    fn text(&self, key: &str) -> Option<String> {
        string(self.profile, key)
    }
    fn arg(&self, key: &str) -> Option<String> {
        self.args
            .iter()
            .rev()
            .find_map(|(_, part)| flag(part, key))
            .map(str::to_owned)
    }
    pub fn session(&self, review: &mut Review, used: &Reservations) -> (String, String, String) {
        let session = string(&self.ini.config, "sessionName");
        let profile_name = self
            .text("ServerName")
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if session.is_none() {
                    self.text("ProfileName")
                } else {
                    None
                }
            });
        let mut name = review.field(
            "name",
            "服名",
            true,
            [(PROFILE, profile_name), (INI, session)],
        );
        if used.names.contains(&name.to_lowercase()) {
            name = review.correction("name", "服名", format!("服名 {name} 已被占用"), &name);
        }
        let map = review.field(
            "mapCode",
            "地图代号",
            true,
            [
                (PROFILE, self.text("ServerMap")),
                ("磁盘存档", self.ini.map_code.clone()),
                (LOG, self.log.map.clone()),
            ],
        );
        let map = if map
            .chars()
            .all(|c| c.is_alphanumeric() || "_./-".contains(c))
        {
            map
        } else {
            review.correction(
                "mapCode",
                "地图代号",
                "请输入单个关卡名或资源路径".into(),
                &map,
            )
        };
        let mode = review.field(
            "mode",
            "游戏模式",
            true,
            [
                (INI, self.ini.mode.clone()),
                (
                    PROFILE,
                    self.profile["ServerPVE"]
                        .as_bool()
                        .map(|pve| if pve { "PvE".into() } else { "PvP".into() }),
                ),
            ],
        );
        (name, map, mode)
    }

    pub fn network(&self, review: &mut Review, used: &Reservations) -> (u16, u16, u32) {
        let game = review.field(
            "gamePort",
            "游戏端口",
            true,
            [
                (PROFILE, self.text("ServerPort")),
                (EXTRA, self.arg("-port")),
                (INI, self.ini.game_port.map(|n| n.to_string())),
                (LOG, self.log.port.clone()),
            ],
        );
        let game_port = resolve_port(review, "gamePort", "游戏端口", game, used, None)
            .parse()
            .unwrap_or(0);
        let rcon = review.field(
            "rconPort",
            "RCON 端口",
            true,
            [
                (PROFILE, self.text("RCONPort")),
                (INI, self.ini.rcon_port.map(|n| n.to_string())),
                (LOG, self.log.rcon.clone()),
            ],
        );
        let rcon_port = resolve_port(review, "rconPort", "RCON 端口", rcon, used, Some(game_port))
            .parse()
            .unwrap_or(0);
        let value = review.field(
            "maxPlayers",
            "人数上限",
            true,
            [
                (PROFILE, self.text("MaxPlayers")),
                (EXTRA, self.arg("-WinLiveMaxPlayers")),
                (INI, self.ini.max_players.map(|n| n.to_string())),
                (LOG, self.log.max_players.clone()),
            ],
        );
        let capacity = value
            .parse::<u32>()
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or_else(|| {
                review
                    .correction(
                        "maxPlayers",
                        "人数上限",
                        "请输入大于零的整数".into(),
                        &value,
                    )
                    .parse()
                    .unwrap_or(0)
            });
        (game_port, rcon_port, capacity)
    }

    pub fn cluster(
        &self,
        review: &mut Review,
        inferred_root: Option<String>,
    ) -> (String, Option<String>) {
        let id = review.field(
            "clusterId",
            "集群 ID",
            false,
            [
                (PROFILE, self.text("CrossArkClusterId")),
                (EXTRA, self.arg("-clusterid")),
                (INI, self.ini.cluster_id.clone()),
                (LOG, self.log.cluster_id.clone()),
            ],
        );
        let dir = review.field(
            "clusterDirOverride",
            "集群共享根目录",
            !id.is_empty(),
            [
                (
                    PROFILE,
                    self.profile["ClusterDirOverride"]
                        .as_str()
                        .map(str::to_owned),
                ),
                (EXTRA, self.arg("-ClusterDirOverride")),
                (INI, string(&self.ini.config, "clusterDirOverride")),
                (LOG, self.log.cluster_dir.clone()),
                ("原集群数据目录", inferred_root),
            ],
        );
        let directory = (!dir.is_empty() || !id.is_empty()).then_some(dir);
        (id, directory)
    }

    pub fn credential(
        &self,
        review: &mut Review,
        key: &'static str,
        label: &'static str,
        from: &str,
        required: bool,
    ) -> String {
        review.field(
            key,
            label,
            required,
            [
                (PROFILE, self.text(from)),
                (INI, string(&self.ini.config, key)),
            ],
        )
    }

    pub fn mods(&self, review: &mut Review) -> Result<Vec<ModItem>, String> {
        let ini = self
            .ini
            .managed_fields
            .iter()
            .any(|key| key == "activeMods")
            .then(|| {
                self.ini
                    .mods
                    .iter()
                    .map(|m| m.id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            });
        let value = review.field(
            "mods",
            "MOD 加载顺序",
            false,
            [
                (EXTRA, self.arg("-mods").as_deref().map(normal_mods)),
                (
                    PROFILE,
                    self.text("ServerModIds")
                        .filter(|v| !v.is_empty())
                        .map(|v| normal_mods(&v)),
                ),
                (INI, ini),
                (LOG, self.log.mods.clone()),
            ],
        );
        let valid = |s: &str| {
            s.is_empty()
                || s.split(',').all(|id| {
                    !id.trim().is_empty() && id.trim().bytes().all(|b| b.is_ascii_digit())
                })
        };
        let value = if valid(&value) {
            value
        } else {
            review.correction(
                "mods",
                "MOD 加载顺序",
                "请用逗号分隔数字 MOD ID".into(),
                &value,
            )
        };
        if !review.unresolved && !valid(&value) {
            return Err("MOD ID 应为逗号分隔的数字".into());
        }
        Ok(parse_active_mods(&value))
    }
    pub fn remaining_args(&self) -> String {
        // 旧管理器将这两个开关单独存放，AdditionalArgs 也可以手动指定同一个参数。
        let mut result = Vec::new();
        for (key, argument, from_log) in [
            ("UseStore", USE_STORE, self.log.use_store),
            (
                "BackupTransferPlayerDatas",
                TRANSFER_BACKUP,
                self.log.backup_transfer_player_datas,
            ),
        ] {
            if self.profile[key].as_bool().unwrap_or(from_log)
                && !self
                    .args
                    .iter()
                    .any(|(_, arg)| arg.eq_ignore_ascii_case(argument))
            {
                result.push(argument);
            }
        }
        result.extend(
            self.args
                .iter()
                .filter(|(_, arg)| !PROFILE_FLAGS.iter().any(|key| flag(arg, key).is_some()))
                .map(|(raw, _)| *raw),
        );
        result.join(" ")
    }
}

fn resolve_port(
    review: &mut Review,
    key: &'static str,
    label: &'static str,
    value: String,
    used: &Reservations,
    other: Option<u16>,
) -> String {
    let reason = match value.parse::<u16>() {
        Ok(p) if p >= 1024 => {
            if used.ports.contains(&p) || other == Some(p) {
                Some(format!("端口 {p} 已被占用或与其他实例重复"))
            } else {
                system_port_unavailable_reason(p)
                    .map(|_| format!("主机端口 {p} 正在使用，可停止原服务后重新预览或填写新端口"))
            }
        }
        _ => Some("端口须在 1024 至 65535 之间".into()),
    };
    if let Some(reason) = reason {
        review.correction(key, label, reason, &value)
    } else {
        value
    }
}
