use super::install_instance_files;
use crate::{
    app_state::{AppRuntime, UpdateOperationGuard},
    ark_config,
    command_events::emit_instance_log,
    models::{ServerInstance, ServerStatus},
    server_lifecycle_monitor::bool_from_config,
    server_version::{official::get_official_server_version, read_installed_server_version},
    steamcmd::check_steamcmd,
};
use std::path::Path;
use tauri::{AppHandle, ipc::Channel};

pub(crate) async fn check_updates_on_start(app: AppHandle, runtime: AppRuntime) {
    if let Err(error) = update_instances_on_start(&app, &runtime).await {
        let _ = emit_instance_log(
            &app,
            &runtime,
            "管理器",
            "warn",
            &format!("启动时检查服务端更新失败：{error}"),
        );
    }
}

async fn update_instances_on_start(app: &AppHandle, runtime: &AppRuntime) -> Result<(), String> {
    let mut instances = runtime.list_instances()?;
    instances.retain(|item| matches!(item.status, ServerStatus::Stopped | ServerStatus::Error));
    if instances.is_empty() {
        return Ok(());
    }
    let steamcmd = check_steamcmd(runtime.settings()?.steam_cmd_path)?;
    if !steamcmd.valid {
        return Err(format!("SteamCMD 不可用（{}）", steamcmd.executable_path));
    }
    let official = match get_official_server_version().await {
        Ok(version) => Some(version),
        Err(error) => {
            emit_instance_log(
                app,
                runtime,
                "管理器",
                "warn",
                &format!("{error}。本次仅更新本机版本未识别的实例。"),
            )?;
            None
        }
    };
    for item in instances {
        match prepare_startup_update(runtime, &item.id, official.as_deref()) {
            Ok(Some((instance, operation))) => {
                // 安装流程负责记录成功、失败或取消，并向所有客户端广播进度与最终状态。
                let _ = install_instance_files(
                    app,
                    runtime,
                    &instance,
                    &Channel::new(|_| Ok(())),
                    operation.cancel_token(),
                )
                .await;
            }
            Ok(None) => {}
            Err(error) => {
                let _ = emit_instance_log(
                    app,
                    runtime,
                    &item.name,
                    "warn",
                    &format!("启动时未能检查服务端更新：{error}"),
                );
            }
        }
    }
    Ok(())
}

pub(super) fn prepare_startup_update(
    runtime: &AppRuntime,
    id: &str,
    official: Option<&str>,
) -> Result<Option<(ServerInstance, UpdateOperationGuard)>, String> {
    if !bool_from_config(&runtime.get_config(id)?, "autoUpdateServer", true) {
        return Ok(None);
    }
    let (instance, operation) = runtime.begin_instance_update(id)?;
    let root = Path::new(&instance.install_path);
    let installed = if ark_config::asa_server_executable(root).is_file() {
        read_installed_server_version(root)
    } else {
        None
    };
    if let Some(version) = &installed
        && instance.server_version != *version
    {
        runtime.update_instance_server_version(id, version.clone())?;
    }
    if installed.is_none() || official.is_some_and(|target| installed.as_deref() != Some(target)) {
        return Ok(Some((instance, operation)));
    }
    Ok(None)
}
