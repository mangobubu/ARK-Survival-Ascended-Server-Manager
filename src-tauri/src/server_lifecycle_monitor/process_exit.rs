use crate::{
    app_state::AppRuntime,
    command_events::{emit_instance_log, emit_status},
    models::{ServerInstance, ServerStatus},
};
use std::{process::ExitStatus, time::SystemTime};
use tauri::AppHandle;

pub(crate) fn take_exited_instance_process(
    runtime: &AppRuntime,
    instance_id: &str,
    expected_start: Option<SystemTime>,
) -> Result<Option<(ExitStatus, SystemTime)>, String> {
    let mut processes = runtime.lock_processes()?;
    let Some(process) = processes
        .get_mut(instance_id)
        .filter(|process| expected_start.is_none_or(|start| process.started_at == start))
    else {
        return Ok(None);
    };
    let exit_status = process
        .try_wait()
        .map_err(|error| format!("刷新进程状态失败：{error}"))?;
    let exit = exit_status.map(|status| (status, process.started_at));
    if exit.is_some() {
        processes.remove(instance_id);
    }
    Ok(exit)
}

pub(crate) fn apply_exited_instance_status(
    app: &AppHandle,
    runtime: &AppRuntime,
    instance_id: &str,
    exit_status: ExitStatus,
    started_at: SystemTime,
) -> Result<ServerInstance, String> {
    let instance = runtime.get_instance(instance_id)?;
    emit_instance_log(
        app,
        runtime,
        &instance.name,
        "warn",
        &format!("检测到服务端进程已退出：{exit_status}"),
    )?;

    let starting = instance.status == ServerStatus::Starting;
    let diagnosis = starting
        .then(|| super::mod_network::startup_diagnosis(&instance, started_at))
        .flatten();
    let updated = if !exit_status.success() || diagnosis.is_some() {
        let error = match diagnosis {
            Some(detail) => format!("服务端启动过程中退出：{exit_status}。{detail}"),
            None if starting => format!("服务端启动过程中退出：{exit_status}"),
            None => format!("服务端进程异常退出：{exit_status}"),
        };
        emit_instance_log(app, runtime, &instance.name, "error", &error)?;
        runtime.set_instance_pid(instance_id, None, ServerStatus::Error)?;
        runtime.update_instance_status(instance_id, ServerStatus::Error, Some(error))?
    } else {
        runtime.set_instance_pid(instance_id, None, ServerStatus::Stopped)?
    };
    emit_status(app, runtime, instance_id)?;
    Ok(runtime.with_instance_details(updated))
}
