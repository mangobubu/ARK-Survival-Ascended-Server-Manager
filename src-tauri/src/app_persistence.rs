mod settings_config;
mod state_file;

pub(crate) use settings_config::{
    settings_config_contains_unprotected_secret, settings_config_path, write_settings_config,
};

use crate::{app_state::ManagerData, web_auth};
use std::{fs, path::Path};

pub(crate) const STATE_FILE_NAME: &str = "manager-state.json";
pub(crate) const SETTINGS_FILE_NAME: &str = "config.toml";

pub(crate) fn read_data(data_dir: &Path) -> Result<ManagerData, String> {
    let mut state = state_file::read_state_file(data_dir)?;
    for config in state.configs.values_mut() {
        crate::ark_config_values::discard_legacy_config_fields(std::sync::Arc::make_mut(config));
    }
    let settings = if settings_config::settings_config_path(data_dir).exists() {
        settings_config::read_settings_config(data_dir)?
    } else {
        let mut settings = state.settings.unwrap_or_default();
        settings_config::restore_settings_from_storage(&mut settings)?;
        settings
    };

    Ok(ManagerData {
        settings,
        instances: state.instances,
        configs: state.configs.into(),
        pending_configs: state.pending_configs.into(),
        mods: state.mods.into(),
        logs: state
            .logs
            .into_iter()
            .rev()
            .take(crate::app_logs::MAX_LOG_LINES)
            .rev()
            .map(Into::into)
            .collect(),
        server_sessions: state.server_sessions,
        online_players: state.online_players,
    })
}

pub(crate) fn write_data(data_dir: &Path, data: &ManagerData) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|error| format!("无法创建应用数据目录 {}：{error}", data_dir.display()))?;
    settings_config::write_settings_config(data_dir, &data.settings)?;
    state_file::write_state_file(data_dir, data)
}

pub(crate) fn write_runtime_state(data_dir: &Path, data: &ManagerData) -> Result<(), String> {
    if !settings_config_path(data_dir).exists() {
        return write_data(data_dir, data);
    }
    state_file::write_state_file(data_dir, data)
}

pub(crate) fn migrate_manager_data_secrets(data: &mut ManagerData) -> Result<bool, String> {
    web_auth::migrate_web_admin_password_hash(&mut data.settings.web_admin_password)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::GlobalSettings;

    #[test]
    fn 加载超长历史后仅保留最近日志并可继续追加() {
        use crate::app_logs::MAX_LOG_LINES;

        let temp = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(temp.path());
        let mut line = runtime.add_log("测试", "info", "旧日志").unwrap();
        let legacy = state_file::ManagerStateFile {
            logs: (0..MAX_LOG_LINES + 3)
                .map(|id| {
                    line.id = id as u64;
                    line.clone()
                })
                .collect(),
            ..Default::default()
        };
        fs::write(
            temp.path().join(STATE_FILE_NAME),
            serde_json::to_vec(&legacy).unwrap(),
        )
        .unwrap();
        let loaded = crate::app_state::AppRuntime::load_directory(temp.path().into()).unwrap();
        let history = loaded.query_logs(None).unwrap();
        assert_eq!(history.len(), MAX_LOG_LINES);
        assert_eq!(history[0].id, 3);
        assert_eq!(history.last().unwrap().id, (MAX_LOG_LINES + 2) as u64);
        loaded.add_log("测试", "info", "新日志").unwrap();
        let saved = state_file::read_state_file(temp.path()).unwrap();
        assert_eq!(saved.logs.len(), MAX_LOG_LINES);
        assert_eq!(saved.logs[0].id, 4);
        assert_eq!(saved.logs.last().unwrap().message, "新日志");
    }

    #[test]
    fn 仅更新运行状态时保留全局设置文件并隔离全局凭据() {
        let temp = tempfile::tempdir().unwrap();
        let runtime = crate::app_state::tests::test_runtime(temp.path());
        runtime.persist_change(|_| Ok(())).unwrap();
        let path = settings_config_path(temp.path());
        let original = fs::read_to_string(&path).unwrap() + "\n# 用于识别重写\n";
        fs::write(&path, &original).unwrap();
        runtime
            .add_console_batch("模拟服", "info", &["a".into(), "b".into()])
            .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(temp.path().join(STATE_FILE_NAME)).unwrap()).unwrap();
        assert!(state.get("settings").is_none());
        assert_eq!(state["logs"][1]["message"], "b");
    }

    #[test]
    fn 自动迁移_web_管理员明文密码为哈希() {
        let mut data = ManagerData::default();
        data.settings.web_admin_username = "admin".to_string();
        data.settings.web_admin_password = "plain-secret".to_string();

        assert!(migrate_manager_data_secrets(&mut data).expect("迁移明文 Web 密码"));
        assert_ne!(data.settings.web_admin_password, "plain-secret");
        assert!(web_auth::is_web_admin_password_hash(
            &data.settings.web_admin_password
        ));
        assert!(
            web_auth::verify_web_admin_password("plain-secret", &data.settings.web_admin_password)
                .expect("校验迁移后的 Web 密码")
        );
    }

    #[test]
    fn 全局设置写入_config_toml_且状态文件不再重复保存() {
        let temp = tempfile::tempdir().expect("创建临时目录");
        let mut data = ManagerData::default();
        data.settings.theme = "light".to_string();
        data.settings.language = "en-US".to_string();

        write_data(temp.path(), &data).expect("写入拆分后的管理器数据");

        let config_toml =
            fs::read_to_string(temp.path().join(SETTINGS_FILE_NAME)).expect("读取 config.toml");
        assert!(config_toml.contains("theme = \"light\""));
        assert!(config_toml.contains("language = \"en-US\""));

        let state_json =
            fs::read_to_string(temp.path().join(STATE_FILE_NAME)).expect("读取状态文件");
        assert!(!state_json.contains("\"settings\""));

        let loaded = read_data(temp.path()).expect("重新读取拆分后的管理器数据");
        assert_eq!(loaded.settings.theme, "light");
        assert_eq!(loaded.settings.language, "en-US");
    }

    #[cfg(windows)]
    #[test]
    fn 腾讯云_secret_key_写入_config_toml_前会使用_dpapi_保护() {
        let temp = tempfile::tempdir().expect("创建临时目录");
        let mut data = ManagerData::default();
        data.settings.web_acme_tencent_secret_id = "AKIDTEST".to_string();
        data.settings.web_acme_tencent_secret_key = "very-secret-key-123".to_string();

        write_data(temp.path(), &data).expect("写入配置");

        let config_toml =
            fs::read_to_string(temp.path().join(SETTINGS_FILE_NAME)).expect("读取 config.toml");
        assert!(!config_toml.contains("very-secret-key-123"));
        assert!(config_toml.contains("webAcmeTencentSecretKey = \"asa-dpapi-v1$"));
        assert!(!settings_config_contains_unprotected_secret(temp.path()).expect("检查明文凭据"));

        let loaded = read_data(temp.path()).expect("读取加密配置");
        assert_eq!(
            loaded.settings.web_acme_tencent_secret_key,
            "very-secret-key-123"
        );
    }

    #[cfg(windows)]
    #[test]
    fn curseforge_api_key_写入_config_toml_前会使用_dpapi_保护() {
        let temp = tempfile::tempdir().expect("创建临时目录");
        let mut data = ManagerData::default();
        data.settings.curseforge_api_key = "curseforge-secret-key-123".to_string();

        write_data(temp.path(), &data).expect("写入配置");

        let config_toml =
            fs::read_to_string(temp.path().join(SETTINGS_FILE_NAME)).expect("读取 config.toml");
        assert!(!config_toml.contains("curseforge-secret-key-123"));
        assert!(config_toml.contains("curseforgeApiKey = \"asa-dpapi-v1$"));
        assert!(!settings_config_contains_unprotected_secret(temp.path()).expect("检查明文凭据"));

        let loaded = read_data(temp.path()).expect("读取加密配置");
        assert_eq!(
            loaded.settings.curseforge_api_key,
            "curseforge-secret-key-123"
        );
    }

    #[test]
    fn 能识别旧版明文腾讯云_secret_key_需要重写保护() {
        let temp = tempfile::tempdir().expect("创建临时目录");
        let settings = GlobalSettings {
            web_acme_tencent_secret_id: "AKIDTEST".to_string(),
            web_acme_tencent_secret_key: "legacy-secret-key".to_string(),
            ..GlobalSettings::default()
        };
        let content = toml::to_string_pretty(&settings).expect("序列化旧版明文配置");
        fs::write(temp.path().join(SETTINGS_FILE_NAME), content).expect("写入旧版明文配置");

        assert!(
            settings_config_contains_unprotected_secret(temp.path()).expect("检查旧版明文凭据")
        );
    }

    #[test]
    fn 旧状态文件中的_settings_可迁移到_config_toml() {
        let temp = tempfile::tempdir().expect("创建临时目录");
        let settings = GlobalSettings {
            theme: "light".to_string(),
            ..Default::default()
        };
        let legacy = state_file::ManagerStateFile {
            settings: Some(settings),
            ..Default::default()
        };
        fs::write(
            temp.path().join(STATE_FILE_NAME),
            serde_json::to_string_pretty(&legacy).expect("序列化旧状态文件"),
        )
        .expect("写入旧状态文件");

        let loaded = read_data(temp.path()).expect("读取旧状态文件");
        assert_eq!(loaded.settings.theme, "light");

        write_data(temp.path(), &loaded).expect("写入迁移后的配置文件");
        let config_toml =
            fs::read_to_string(temp.path().join(SETTINGS_FILE_NAME)).expect("读取 config.toml");
        assert!(config_toml.contains("theme = \"light\""));
    }
}
