#[cfg(windows)]
mod recovery;
#[cfg(windows)]
pub(crate) use recovery::recover_running_instances;

use crate::{
    app_state::{AppRuntime, normalize_required_rcon_config},
    ark_config,
    asa_server_api::ApiInstallation,
    asa_server_process::{
        TrackedServerProcess, configure_asa_server_hidden_process, spawn_asa_server,
    },
    command_events::{emit_instance_log, emit_status},
    instance_config_commands,
    server_lifecycle_monitor::supervise_instance,
    server_log_cleanup::clear_instance_server_logs_before_start,
    server_log_reader::{LogFileCursors, open_console_output},
    server_rcon,
};
use std::{path::Path, process::Stdio, time::SystemTime};
use tauri::AppHandle;
use tokio::process::Command;

use crate::models::{InstanceConfigDraft, ServerInstance, ServerStatus};

pub(crate) use crate::server_lifecycle_stop::{
    apply_instance_config_and_restart_for_runtime, restart_instance_for_runtime,
    stop_instance_for_runtime,
};

pub(crate) async fn start_instance_for_runtime(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
) -> Result<ServerInstance, String> {
    let _operation = runtime.begin_lifecycle_operation(&instance_id)?;
    start_instance_task(app, runtime, instance_id).await
}

pub(crate) async fn start_instance_task(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
) -> Result<ServerInstance, String> {
    start_instance_task_with_config_state(app, runtime, instance_id, true).await
}

pub(crate) async fn start_instance_after_config_saved(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
) -> Result<ServerInstance, String> {
    start_instance_task_with_config_state(app, runtime, instance_id, false).await
}

async fn start_instance_task_with_config_state(
    app: AppHandle,
    runtime: AppRuntime,
    instance_id: String,
    save_current_config: bool,
) -> Result<ServerInstance, String> {
    let instance = runtime.get_instance(&instance_id)?;
    if matches!(
        instance.status,
        ServerStatus::Running | ServerStatus::Starting
    ) {
        return Ok(runtime.with_instance_details(instance));
    }
    if matches!(
        instance.status,
        ServerStatus::Stopping
            | ServerStatus::Queued
            | ServerStatus::Updating
            | ServerStatus::BackingUp
    ) {
        return Err(format!(
            "{} 正在执行其他生命周期任务，当前不能启动",
            instance.name
        ));
    }
    if runtime.lock_processes()?.contains_key(&instance_id)
        || instance
            .pid
            .map(crate::steamcmd_process::process_is_running)
            .transpose()?
            .unwrap_or(false)
    {
        return Err(format!("{} 仍有关联进程，无法重复启动", instance.name));
    }
    let instance = if save_current_config {
        let draft = match runtime.pending_config(&instance_id)? {
            Some(draft) => draft,
            None => InstanceConfigDraft::new(
                runtime.get_config(&instance_id)?,
                runtime.get_mods(&instance_id)?,
                None,
            ),
        };
        instance_config_commands::save_config_for_runtime(
            &app,
            &runtime,
            &instance_id,
            draft,
            None,
            emit_instance_log,
        )?
    } else {
        instance
    };
    let config = normalize_required_rcon_config(runtime.get_config(&instance_id)?)?;
    let mods = runtime.get_mods(&instance_id)?;
    let server = ark_config::server_executable(&instance).ok_or_else(|| {
        format!(
            "未找到 ASA 服务端可执行文件，请先安装/更新实例：{}",
            instance.install_path
        )
    })?;
    let api = ApiInstallation::detect(&server);
    let executable = api.executable(&server);

    clear_instance_server_logs_before_start(&app, &runtime, &instance).await;
    runtime.clear_online_players(&instance_id)?;

    let (stdout, stderr) = open_console_output(&runtime, &instance_id)
        .map_err(|error| format!("无法创建服务端控制台日志：{error}"))?;
    let mut session = crate::app_state::ServerSession {
        started_at: SystemTime::now(),
        capture_console: true,
        cursors: LogFileCursors::before_game_start(&instance),
        recent_lines: Default::default(),
        recent_activity: Default::default(),
    };
    runtime.save_server_session(&instance_id, None, ServerStatus::Starting, &session)?;
    emit_status(&app, &runtime, &instance_id)?;
    let args = ark_config::build_launch_arguments(&instance, &config, &mods);

    let mut command = Command::new(&executable);
    command
        .current_dir(
            executable
                .parent()
                .unwrap_or_else(|| Path::new(&instance.install_path)),
        )
        .args(&args)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .kill_on_drop(false);

    configure_asa_server_hidden_process(&mut command);

    let mut child = match spawn_asa_server(&mut command) {
        Ok(child) => child,
        Err(error) => {
            let error = format!("启动 ASA 服务端失败：{error}");
            let _ = runtime.set_instance_pid(&instance_id, None, ServerStatus::Error);
            let _ = runtime.update_instance_status(
                &instance_id,
                ServerStatus::Error,
                Some(error.clone()),
            );
            let _ = emit_status(&app, &runtime, &instance_id);
            return Err(error);
        }
    };
    let pid = child.id();
    let save_identity = TrackedServerProcess::creation_time(&child)
        .map_err(|e| format!("无法读取新服务端进程的创建时间：{e}"))
        .and_then(|created| {
            session.started_at = created;
            runtime.save_server_session(&instance_id, pid, ServerStatus::Starting, &session)
        });
    if let Err(error) = save_identity {
        if let Some(pid) = pid {
            let _ = crate::steamcmd_process::kill_process_tree(pid).await;
        }
        let _ = child.kill().await;
        let _ = runtime.set_instance_pid(&instance_id, None, ServerStatus::Error);
        let _ =
            runtime.update_instance_status(&instance_id, ServerStatus::Error, Some(error.clone()));
        let _ = emit_status(&app, &runtime, &instance_id);
        return Err(error);
    }

    let tracked = TrackedServerProcess::attach(
        child,
        (executable != server).then_some(server.as_path()),
        session.started_at,
    )
    .await;
    {
        let mut processes = runtime.lock_processes()?;
        processes.insert(instance_id.clone(), tracked);
    }

    let api_note = match api {
        ApiInstallation::VersionDll => "，通过 version.dll 加载 ASA Server API",
        ApiInstallation::Incomplete => "，API 文件不完整，可在实例菜单中更新 ASA Server API",
        _ => "",
    };
    let _ = emit_instance_log(
        &app,
        &runtime,
        &instance.name,
        "info",
        &format!(
            "实例启动命令已执行（{}{api_note}），PID：{}",
            executable.file_name().unwrap_or_default().to_string_lossy(),
            pid.unwrap_or_default()
        ),
    );
    let _ = emit_status(&app, &runtime, &instance_id);
    supervise_instance(&app, &runtime, &instance, session);
    Ok(runtime.with_instance_details(runtime.get_instance(&instance_id)?))
}

pub(crate) async fn refresh_status_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
) -> Result<ServerInstance, String> {
    let instance = runtime.get_instance(instance_id)?;
    server_rcon::refresh_instance_players(app, runtime, instance)
        .await
        .map(|instance| runtime.with_instance_details(instance))
}
