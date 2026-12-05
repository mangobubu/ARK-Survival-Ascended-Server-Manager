use super::{
    launch::{INI, PROFILE},
    review::Review,
};
use crate::instance_config_import_mapping::parse_bool;
use serde_json::{Value, json};

pub(super) fn import_settings(
    p: &Value,
    config: &mut Value,
    review: &mut Review,
) -> Result<(), String> {
    for (legacy, key, label) in [
        ("UseBattlEye", "noBattlEye", "禁用 BattlEye"),
        (
            "StasisKeepControllers",
            "stasisKeepControllers",
            "保留休眠控制器",
        ),
        (
            "AllowFlyerSpeedLeveling",
            "allowFlyerSpeedLeveling",
            "允许飞行生物加点移速",
        ),
        ("NoDinos", "noDinos", "禁用恐龙"),
        ("NoWildBabies", "noWildBabies", "禁用野生幼崽"),
        (
            "UseStructureStasisGrid",
            "useStructureStasisGrid",
            "建筑休眠网格",
        ),
        (
            "NoTransferFromFiltering",
            "noTransferFromFiltering",
            "跨服传输过滤",
        ),
        ("OutputServerLog", "serverGameLog", "服务端日志"),
        (
            "ServerAdminLogsIncludeTribeLogs",
            "serverGameLogIncludeTribe",
            "包含部落日志",
        ),
        ("EnableExclusiveJoin", "exclusiveJoin", "专属加入"),
        (
            "DisableCustomCosmetics",
            "disableCustomCosmetics",
            "禁用自定义外观",
        ),
        ("ForceRespawnDinos", "destroyWildDinos", "强制刷新野生恐龙"),
        (
            "EnableAllowCaveFlyers",
            "forceAllowCaveFlyers",
            "允许洞穴飞行",
        ),
        ("EnableAutoRestartOnCrash", "restartOnCrash", "崩溃重启"),
    ] {
        if let Some(b) = p[legacy].as_bool() {
            let value = if legacy == "UseBattlEye" { !b } else { b };
            let result = review.field(
                key,
                label,
                false,
                [
                    (PROFILE, Some(value.to_string())),
                    (INI, config[key].as_bool().map(|v| v.to_string())),
                ],
            );
            let value =
                parse_bool(&result).ok_or_else(|| format!("{label} 请选择 true 或 false"))?;
            config[key] = json!(value);
        }
    }
    if let Some(event) = p["EventName"].as_str() {
        config["activeEvent"] = json!(event);
    }
    if let Some(priority) = p["ProcessPriority"].as_str() {
        config["processPriority"] = json!(priority);
    }
    if let Some(mask) = p["ProcessAffinity"].as_u64() {
        let cores = (0..64)
            .filter(|i| mask & (1u64 << i) != 0)
            .map(|i| i.to_string())
            .collect::<Vec<_>>();
        config["cpuAffinity"] = json!(if cores.is_empty() {
            "自动".into()
        } else {
            cores.join(",")
        });
    }
    Ok(())
}
