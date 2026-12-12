use super::schedule_install;
use crate::{
    app_state::{AppRuntime, UpdateOperationGuard},
    command_events::emit_instance_log,
    models::{ServerInstance, ServerStatus},
    server_lifecycle_monitor::bool_from_config,
    server_version::{
        read_installed_server_version,
        steam::{BuildState, check_instance, public_build_id},
    },
    steamcmd::check_steamcmd,
};
use std::{num::NonZeroU32, path::Path};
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
    let public = match public_build_id(runtime, false).await {
        Ok(build) => Some(build),
        Err(error) => {
            emit_instance_log(
                app,
                runtime,
                "管理器",
                "warn",
                &format!("{error}。本次只安装缺少服务端程序的实例，跳过已安装实例。"),
            )?;
            None
        }
    };
    for item in instances {
        let result = prepare_startup_update(runtime, &item.id, public).and_then(|candidate| {
            if let Some((instance, operation)) = candidate {
                schedule_install(app, runtime, instance, operation, Channel::new(|_| Ok(())))?;
            }
            Ok(())
        });
        if let Err(error) = result {
            let _ = emit_instance_log(
                app,
                runtime,
                &item.name,
                "warn",
                &format!("启动时未能检查服务端更新：{error}"),
            );
        }
    }
    Ok(())
}

pub(super) fn prepare_startup_update(
    runtime: &AppRuntime,
    id: &str,
    public: Option<NonZeroU32>,
) -> Result<Option<(ServerInstance, UpdateOperationGuard)>, String> {
    let config = match runtime.pending_config(id)? {
        Some(draft) => draft.config,
        None => runtime.get_config(id)?,
    };
    if !bool_from_config(&config, "autoUpdateServer", true) {
        return Ok(None);
    }
    let (instance, operation) = runtime.begin_instance_update(id)?;
    let state = check_instance(&instance, public).state;
    if state != BuildState::NotInstalled
        && let Some(version) = read_installed_server_version(Path::new(&instance.install_path))
        && instance.server_version != version
    {
        runtime.update_instance_server_version(id, version)?;
    }
    match state {
        BuildState::NotInstalled | BuildState::Unverified | BuildState::UpdateAvailable => {
            Ok(Some((instance, operation)))
        }
        BuildState::Current | BuildState::Unavailable => Ok(None),
    }
}
