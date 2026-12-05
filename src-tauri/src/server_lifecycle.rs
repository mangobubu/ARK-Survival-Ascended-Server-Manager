use crate::{
    app_state::{AppRuntime, normalize_required_rcon_config},
    ark_config,
    asa_server_api::ApiInstallation,
    asa_server_process::{
        TrackedServerProcess, configure_asa_server_hidden_process,
        hide_asa_server_windows_after_spawn, spawn_asa_server,
    },
    command_events::{emit_instance_log, emit_status},
    instance_config_commands,
    server_lifecycle_monitor::{
        apply_exited_instance_status, monitor_starting_process, should_auto_restart_after_exit,
        take_exited_instance_process,
    },
    server_log::new_server_log_deduper,
    server_log_cleanup::clear_instance_server_logs_before_start,
    server_log_reader::{LogFileCursors, attach_process_log_reader, attach_server_log_file_reader},
    server_rcon,
};
use std::{path::Path, process::Stdio, time::SystemTime};
use tauri::AppHandle;
use tokio::process::Command;

use crate::models::{ServerInstance, ServerStatus};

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
        ServerStatus::Stopping | ServerStatus::Updating | ServerStatus::BackingUp
    ) {
        return Err(format!(
            "{} 正在执行其他生命周期任务，当前不能启动",
            instance.name
        ));
    }
    let config = normalize_required_rcon_config(runtime.get_config(&instance_id)?)?;
    let mods = runtime.get_mods(&instance_id)?;
    let instance = if save_current_config {
        instance_config_commands::save_config_for_runtime(
            &app,
            &runtime,
            &instance_id,
            config.clone(),
            mods.clone(),
            None,
            emit_instance_log,
        )?
    } else {
        instance
    };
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

    runtime.update_instance_status(&instance_id, ServerStatus::Starting, None)?;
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
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(false);

    configure_asa_server_hidden_process(&mut command);

    let game_logs = LogFileCursors::before_game_start(&instance);
    let started_at = SystemTime::now();
    let mut child = match spawn_asa_server(&mut command) {
        Ok(child) => child,
        Err(error) => {
            let error = format!("启动 ASA 服务端失败：{error}");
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
    #[cfg(windows)]
    if let Some(pid) = pid {
        hide_asa_server_windows_after_spawn(pid);
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let tracked = TrackedServerProcess::attach(
        child,
        (executable != server).then_some(server.as_path()),
        started_at,
    )
    .await;
    {
        let mut processes = runtime.lock_processes()?;
        processes.insert(instance_id.clone(), tracked);
        runtime.set_instance_pid(&instance_id, pid, ServerStatus::Starting)?;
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
    let server_log_deduper = new_server_log_deduper();
    attach_process_log_reader(
        &app,
        &runtime,
        &instance,
        stdout,
        "info",
        server_log_deduper.clone(),
        started_at,
    );
    attach_process_log_reader(
        &app,
        &runtime,
        &instance,
        stderr,
        "error",
        server_log_deduper.clone(),
        started_at,
    );
    attach_server_log_file_reader(
        &app,
        &runtime,
        &instance,
        server_log_deduper,
        started_at,
        game_logs,
    );
    tokio::spawn(monitor_starting_process(
        app.clone(),
        runtime.clone(),
        instance_id.clone(),
        started_at,
    ));
    Ok(runtime.with_instance_details(runtime.get_instance(&instance_id)?))
}

pub(crate) async fn refresh_status_for_runtime(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
) -> Result<ServerInstance, String> {
    if let Some((exit_status, started_at)) =
        take_exited_instance_process(runtime, instance_id, None)?
    {
        let should_restart = should_auto_restart_after_exit(runtime, instance_id, &exit_status);
        let updated =
            apply_exited_instance_status(app, runtime, instance_id, exit_status, started_at)?;
        if should_restart {
            emit_instance_log(
                app,
                runtime,
                &updated.name,
                "warn",
                "已根据全局设置和实例配置触发崩溃后自动重启",
            )?;
            return start_instance_for_runtime(
                app.clone(),
                runtime.clone(),
                instance_id.to_string(),
            )
            .await;
        }
        return Ok(updated);
    }
    let instance = runtime.get_instance(instance_id)?;
    server_rcon::refresh_instance_players(app, runtime, instance)
        .await
        .map(|instance| runtime.with_instance_details(instance))
}
