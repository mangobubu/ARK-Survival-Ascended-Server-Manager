use super::{editor_config, publish_instance_config_changed, save_editor_config};
use crate::{
    app_state::AppRuntime,
    ark_config_ini::overrides::valid_batch_override,
    models::{BatchOutcome, ServerStatus, validate_batch_ids},
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{collections::HashMap, sync::LazyLock};
use tauri::{AppHandle, State};

mod mods;

#[derive(Deserialize)]
#[serde(untagged)]
enum Choice {
    Item {
        value: String,
        #[serde(default)]
        disabled: bool,
    },
    Group {
        options: Vec<Choice>,
    },
}

impl Choice {
    fn accepts(&self, selected: &Value) -> bool {
        match self {
            Self::Item { value, disabled } => !disabled && selected == value,
            Self::Group { options } => options.iter().any(|item| item.accepts(selected)),
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Rule {
    Boolean,
    Number {
        min: f64,
        max: f64,
        #[serde(default)]
        integer: bool,
    },
    Choice {
        options: Vec<Choice>,
    },
    Time,
}

// 仅接收通用表单字段和非地图专属的 INI 覆盖项，不接受完整的实例草稿。
static FIELDS: LazyLock<HashMap<String, Rule>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../src/commonConfigFields.json"))
        .expect("通用配置字段格式错误")
});

fn validate_patch(patch: &Map<String, Value>) -> Result<(), String> {
    for (key, value) in patch {
        let valid = match FIELDS.get(key) {
            Some(Rule::Boolean) => value.is_boolean(),
            Some(Rule::Number { min, max, integer }) => {
                value.as_f64().is_some_and(|n| n >= *min && n <= *max)
                    && (!integer || value.is_u64())
            }
            Some(Rule::Choice { options }) => options.iter().any(|item| item.accepts(value)),
            Some(Rule::Time) => value.as_str().is_some_and(|time| {
                time.split_once(':').is_some_and(|(h, m)| {
                    h.len() == 2
                        && m.len() == 2
                        && h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit())
                        && h.parse::<u8>().is_ok_and(|n| n < 24)
                        && m.parse::<u8>().is_ok_and(|n| n < 60)
                })
            }),
            None => valid_batch_override(key, value),
        };
        if !valid {
            return Err(format!("参数 {key} 不支持批量修改或取值无效"));
        }
    }
    Ok(())
}

fn apply_patch(
    runtime: &AppRuntime,
    ids: Vec<String>,
    mut patch: Map<String, Value>,
    on_saved: impl Fn(&str),
) -> Result<Vec<BatchOutcome>, String> {
    validate_batch_ids(ids.iter().map(String::as_str))?;
    if patch.is_empty() {
        return Err("请至少添加一个要修改的参数或 MOD 操作".into());
    }
    // MOD 操作与普通参数一起校验、保存，但不能写入 ServerConfig。
    let changes = patch
        .remove("modChanges")
        .map(mods::Changes::parse)
        .transpose()?;
    validate_patch(&patch)?;
    let _configuration = runtime.begin_configuration_operation()?;
    let apply = |id: &str| {
        let _operation = runtime.begin_lifecycle_operation(id)?;
        // 在锁内读取各自最新的草稿，不依赖打开弹窗时的列表快照。
        let mut editor = editor_config(runtime, id)?;
        let changed = match &changes {
            Some(changes) => changes.apply(&mut editor.draft.mods)?,
            None => 0,
        };
        if changed == 0 && patch.is_empty() {
            return Ok(None);
        }
        let config = editor
            .draft
            .config
            .as_object_mut()
            .ok_or("实例配置格式无效")?;
        config.extend(patch.clone());
        let message = if editor.pending_restart {
            // 即使旧进程刚退出，也不通过批量保存提前切换端口、地图或目录。
            super::editable_instance(runtime, id)?;
            runtime.defer_config(id, editor.draft)?;
            "已合并至待重启配置"
        } else if save_editor_config(runtime, id, editor.draft)?.status == ServerStatus::Running {
            "已保存，重启后生效"
        } else {
            "已保存"
        };
        on_saved(id);
        Ok(Some(match changes {
            Some(_) => format!("{message}，变更 {changed} 个 MOD"),
            None => message.to_owned(),
        }))
    };
    Ok(ids
        .into_iter()
        .map(|id| match apply(&id) {
            Ok(None) => BatchOutcome {
                instance_id: id,
                ok: false,
                skipped: true,
                message: "MOD 加载列表无需修改".into(),
            },
            Ok(Some(message)) => BatchOutcome::new(id, Ok(message)),
            Err(error) => BatchOutcome::new(id, Err(error)),
        })
        .collect())
}

pub(crate) fn save_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    ids: Vec<String>,
    patch: Map<String, Value>,
) -> Result<Vec<BatchOutcome>, String> {
    apply_patch(runtime, ids, patch, |id| {
        let _ = publish_instance_config_changed(app, runtime, id, None);
    })
}

#[tauri::command(async)]
pub(crate) fn batch_save_instance_config(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_ids: Vec<String>,
    patch: Map<String, Value>,
) -> Result<Vec<BatchOutcome>, String> {
    save_for_runtime(&app, runtime.inner(), instance_ids, patch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_state::tests::{test_payload, test_runtime},
        ark_config,
    };
    use serde_json::json;

    #[test]
    fn 通用参数类型和范围与实例默认配置一致() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let item = runtime
            .create_instance(test_payload(&temp.path().join("asa")))
            .unwrap();
        let defaults = runtime.get_config(&item.id).unwrap();
        let patch = FIELDS
            .keys()
            .map(|key| (key.clone(), defaults[key].clone()))
            .collect();
        validate_patch(&patch).unwrap();
    }

    #[test]
    fn 批量参数拒绝专属字段和非法取值且不部分写入() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let item = runtime
            .create_instance(test_payload(&temp.path().join("asa")))
            .unwrap();
        let ini = ark_config::config_dir(&item).join("GameUserSettings.ini");
        let original = std::fs::read(&ini).unwrap();
        let ids = vec![item.id.clone()];
        for invalid in [
            json!({}),
            json!({"sessionName":"同名"}),
            json!({"gamePort":7788}),
            json!({"rconPort":32335}),
            json!({"queryPort":29000}),
            json!({"installPath":"other"}),
            json!({"mapCode":"Genesis_WP"}),
            json!({"altSaveDirectoryName":"other"}),
            json!({"customLaunchArgs":"-port=7890"}),
            json!({"customServerSettings":"RCONPort=33333"}),
            json!({"multiHomeAddress":"127.0.0.1"}),
            json!({"multiHomeEnabled":true}),
            json!({"adminPassword":"secret"}),
            json!({"preservedIni":{}}),
            json!({"mods":[]}),
            json!({"modChanges":[]}),
            json!({"modChanges":null}),
            json!({"modChanges":[{"kind":"add","id":"0"}]}),
            json!({"modChanges":[{"kind":"remove","id":"01"}]}),
            json!({"modChanges":[{"kind":"enable","id":"1 -port=123"}]}),
            json!({"modChanges":[{"kind":"clear","id":"123"}]}),
            json!({"modChanges":[{"kind":"add","id":"1","enabled":false}]}),
            json!({"modChanges":[{"kind":"replace","id":"1","newId":"1"}]}),
            json!({"modChanges":[{"kind":"replace","id":"1","newId":"2"},{"kind":"add","id":"2"}]}),
            json!({"modChanges":[{"kind":"disable","id":"3"},{"kind":"remove","id":"3"}]}),
            json!({"maxPlayers":1.5}),
            json!({"xpMultiplier":-1}),
            json!({"pve":"true"}),
            json!({"motdMessage":"msg\nPort=1234"}),
            json!({"restartTime":"24:00"}),
            json!({"serverPlatform":"ALL -port=7888"}),
            json!({"activeEvent":"birthday"}),
            json!({"allowMultipleTamedUnicorns":true}),
        ] {
            let mut patch = invalid.as_object().unwrap().clone();
            if !patch.is_empty() {
                patch.insert("tamingSpeed".into(), json!(4.5));
            }
            assert!(
                apply_patch(&runtime, ids.clone(), patch, |_| panic!(
                    "非法补丁不应进入保存"
                ))
                .is_err(),
                "{invalid}"
            );
        }
        assert_eq!(std::fs::read(&ini).unwrap(), original);
    }

    #[test]
    fn 批量模组逐服增删替换和启停并保留顺序与元数据() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let create = |name: &str, ids: &[(&str, bool)]| {
            let mut payload = test_payload(&temp.path().join(name));
            payload.name = name.into();
            payload.id = Some(name.into());
            payload.imported_mods = Some(
                ids.iter()
                    .map(|(id, enabled)| crate::models::ModItem {
                        id: id.to_string(),
                        name: format!("原名称 {id}"),
                        version: "v1".into(),
                        size: "1 MB".into(),
                        enabled: *enabled,
                        update_available: Some(true),
                    })
                    .collect(),
            );
            runtime.create_instance(payload).unwrap()
        };
        let first = create(
            "first",
            &[
                ("11", true),
                ("22", false),
                ("33", true),
                ("44", false),
                ("55", true),
                ("0066", false),
            ],
        );
        let second = create("second", &[("22", true), ("77", true)]);
        let conflict = create("conflict", &[("22", true), ("88", false)]);
        let changes = json!([
            {"kind":"replace","id":"22","newId":"88"},
            {"kind":"remove","id":"33"},
            {"kind":"enable","id":"44"},
            {"kind":"disable","id":"55"},
            {"kind":"add","id":"66"},
            {"kind":"add","id":"99","name":"新模组","size":"2 MB","version":"v2"}
        ]);
        let ids = vec![first.id.clone(), conflict.id.clone(), second.id.clone()];
        let patch = json!({"modChanges":changes, "xpMultiplier":3.5});
        let results =
            apply_patch(&runtime, ids, patch.as_object().unwrap().clone(), |_| {}).unwrap();
        assert!(
            results[0].ok && !results[1].ok && results[2].ok,
            "{results:?}"
        );
        assert!(results[1].message.contains("88"));
        assert_ne!(
            runtime.get_config(&conflict.id).unwrap()["xpMultiplier"],
            3.5
        );
        assert_eq!(runtime.get_mods(&conflict.id).unwrap().len(), 2);
        for (instance, active) in [(&first, "11,44,99"), (&second, "88,77,66,99")] {
            let config = runtime.get_config(&instance.id).unwrap();
            assert_eq!(config["xpMultiplier"], 3.5);
            assert!(config.get("modChanges").is_none());
            let mods = runtime.get_mods(&instance.id).unwrap();
            let args = ark_config::build_launch_arguments(instance, &config, &mods);
            assert!(args.contains(&format!("-mods={active}")));
            let ini = std::fs::read_to_string(
                ark_config::config_dir(instance).join("GameUserSettings.ini"),
            )
            .unwrap();
            assert!(
                ini.lines()
                    .any(|line| line == format!("ActiveMods={active}"))
            );
        }
        let mods = runtime.get_mods(&first.id).unwrap();
        assert_eq!(
            mods.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["11", "88", "44", "55", "0066", "99"]
        );
        assert_eq!(mods[1].name, "MOD 88");
        assert!(!mods[1].enabled && mods[1].update_available.is_none());
        assert_eq!(mods[2].update_available, Some(true));
        assert_eq!(mods[4].name, "原名称 0066");
        assert!(!mods[4].enabled);
        assert_eq!(mods[5].name, "新模组");

        let patch = json!({"modChanges":changes});
        let results = apply_patch(
            &runtime,
            vec![first.id, second.id],
            patch.as_object().unwrap().clone(),
            |_| panic!("无需修改时不应保存"),
        )
        .unwrap();
        assert!(results.iter().all(|item| item.skipped && !item.ok));
    }

    #[test]
    fn 仅修改模组保留待重启草稿且清空最后一个模组会更新启动参数() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let instance = runtime
            .create_instance(test_payload(&temp.path().join("asa")))
            .unwrap();
        let id = &instance.id;
        let run = |change: Value| {
            let patch = json!({"modChanges":[change]});
            let results = apply_patch(
                &runtime,
                vec![id.clone()],
                patch.as_object().unwrap().clone(),
                |_| {},
            )
            .unwrap();
            assert!(results[0].ok, "{results:?}");
        };
        run(json!({"kind":"add","id":"101"}));
        let mut draft = editor_config(&runtime, id).unwrap().draft;
        draft.mods[0].id = "202".into();
        draft.config["sessionName"] = json!("待重启名称");
        runtime.defer_config(id, draft).unwrap();
        let read = || super::super::get_instance_mods_for_runtime(&runtime, id).unwrap();
        assert_eq!(read()[0].id, "202");
        run(json!({"kind":"replace","id":"202","newId":"303"}));
        assert_eq!(read()[0].id, "303");
        assert_eq!(runtime.get_mods(id).unwrap()[0].id, "101");
        assert_eq!(
            runtime.pending_config(id).unwrap().unwrap().config["sessionName"],
            "待重启名称"
        );
        super::super::apply_pending_config(&runtime, id).unwrap();
        run(json!({"kind":"remove","id":"303"}));
        assert!(read().is_empty());
        let args = ark_config::build_launch_arguments(
            &instance,
            &runtime.get_config(id).unwrap(),
            &read(),
        );
        assert!(!args.iter().any(|arg| arg.starts_with("-mods=")));
        let ini =
            std::fs::read_to_string(ark_config::config_dir(&instance).join("GameUserSettings.ini"))
                .unwrap();
        assert!(ini.lines().any(|line| line == "ActiveMods="));
    }

    #[test]
    fn 批量参数隔离忙碌实例且保留各自端口凭据模组和待重启草稿() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = test_runtime(temp.path());
        let create = |name: &str| {
            let mut payload = test_payload(&temp.path().join(name));
            payload.name = name.to_string();
            payload.id = Some(name.to_string());
            payload.admin_password = format!("admin-{name}");
            payload.imported_config =
                Some(json!({"customServerSettings":format!("Test={name}"),"motdMessage":"old"}));
            payload.imported_mods = Some(
                serde_json::from_value(json!([{
                    "id":name,"name":name,"version":"1","size":"","enabled":true
                }]))
                .unwrap(),
            );
            runtime.create_instance(payload).unwrap()
        };
        let first = create("101");
        let second = create("102");
        let busy = create("103");
        let _operation = runtime.begin_lifecycle_operation(&busy.id).unwrap();
        runtime
            .update_instance_status(&second.id, ServerStatus::Running, None)
            .unwrap();
        let mut draft = editor_config(&runtime, &second.id).unwrap().draft;
        draft.config["adminPassword"] = json!("pending-password");
        draft.config["sessionName"] = json!("pending-name");
        draft.details.description = Some("待重启备注".into());
        save_editor_config(&runtime, &second.id, draft).unwrap();
        let ids = vec![first.id.clone(), busy.id.clone(), second.id.clone()];
        let patch = json!({"xpMultiplier":2.75,"pve":false,"motdMessage":null,"maxPlayers":37,"serverPlatform":"PC","activeEvent":"WinterWonderland"});
        let outcomes =
            apply_patch(&runtime, ids, patch.as_object().unwrap().clone(), |_| {}).unwrap();
        assert!(
            outcomes[0].ok && !outcomes[1].ok && outcomes[2].ok,
            "{outcomes:?}"
        );
        for instance in [&first, &second] {
            let editor = editor_config(&runtime, &instance.id).unwrap();
            let config = &editor.draft.config;
            assert_eq!(config["gamePort"], instance.game_port);
            assert_eq!(config["rconPort"], instance.rcon_port);
            assert_eq!(
                runtime.get_instance(&instance.id).unwrap().name,
                instance.name
            );
            assert_eq!(config["xpMultiplier"], 2.75);
            assert_eq!(config["pve"], false);
            assert_eq!(config["maxPlayers"], 37);
            assert!(config["motdMessage"].is_null());
            assert_eq!(editor.draft.mods[0].id, instance.id);
        }
        let ini =
            std::fs::read_to_string(ark_config::config_dir(&first).join("GameUserSettings.ini"))
                .unwrap();
        assert!(ini.contains("XPMultiplier=2.75") && ini.contains("Test=101"));
        assert!(!ini.contains("Message=old"));
        assert_eq!(
            runtime.get_config(&first.id).unwrap()["adminPassword"],
            "admin-101"
        );
        assert_eq!(
            runtime.get_config(&second.id).unwrap()["adminPassword"],
            "admin-102"
        );
        let pending = runtime.pending_config(&second.id).unwrap().unwrap();
        assert_eq!(pending.config["adminPassword"], "pending-password");
        assert_eq!(pending.config["sessionName"], "pending-name");
        assert_eq!(pending.details.description.as_deref(), Some("待重启备注"));
        assert_eq!(runtime.get_instance(&busy.id).unwrap().max_players, 42);
        runtime
            .set_instance_pid(&second.id, None, ServerStatus::Stopped)
            .unwrap();
        let patch = json!({"tamingSpeed":6.5});
        let results = apply_patch(
            &runtime,
            vec![second.id.clone()],
            patch.as_object().unwrap().clone(),
            |_| {},
        )
        .unwrap();
        assert!(results[0].ok);
        assert_eq!(runtime.get_instance(&second.id).unwrap().name, second.name);
        assert_eq!(
            runtime.pending_config(&second.id).unwrap().unwrap().config["tamingSpeed"],
            6.5
        );
    }
}
