use crate::{
    app_state::{AppRuntime, current_timestamp_text},
    models::{ServerInstance, ServerStatus},
};
use std::{sync::Arc, time::SystemTime};

impl AppRuntime {
    pub(crate) fn update_starting_instance(
        &self,
        instance_id: &str,
        started_at: SystemTime,
        update: impl FnOnce(&mut ServerInstance),
    ) -> Result<bool, String> {
        // 停服或重启后，旧日志读取任务仍可能送来上一轮启动的完成行。
        let mut processes = self.lock_processes()?;
        let Some(process) = processes
            .get_mut(instance_id)
            .filter(|process| process.started_at == started_at)
        else {
            return Ok(false);
        };
        if process
            .try_wait()
            .map_err(|error| format!("检查启动进程状态失败：{error}"))?
            .is_some()
        {
            return Ok(false);
        }
        self.update_state(|data| {
            let Some(index) = data
                .instances
                .iter()
                .position(|item| item.id == instance_id && item.status == ServerStatus::Starting)
            else {
                return Ok(false);
            };
            update(&mut Arc::make_mut(data).instances[index]);
            // 状态写入已串行化，后续序列化和磁盘操作无需占用进程句柄锁。
            drop(processes);
            Ok(true)
        })
    }

    pub fn update_instance_status(
        &self,
        instance_id: &str,
        status: ServerStatus,
        last_error: Option<String>,
    ) -> Result<ServerInstance, String> {
        self.persist_change(|data| {
            let instance = data
                .instances
                .iter_mut()
                .find(|item| item.id == instance_id)
                .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
            instance.status = status.clone();
            instance.last_error = last_error;
            if matches!(status, ServerStatus::Stopped | ServerStatus::Error) {
                instance.players = 0;
            }
            Ok(instance.clone())
        })
    }

    pub fn update_instance_players(
        &self,
        instance_id: &str,
        players: u32,
    ) -> Result<ServerInstance, String> {
        self.update_state(|data| {
            let index = data
                .instances
                .iter()
                .position(|item| item.id == instance_id)
                .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
            if data.instances[index].players != players {
                Arc::make_mut(data).instances[index].players = players;
            }
            Ok(data.instances[index].clone())
        })
    }

    pub fn update_instance_server_version(
        &self,
        instance_id: &str,
        server_version: String,
    ) -> Result<ServerInstance, String> {
        let server_version = server_version.trim().to_string();
        if server_version.is_empty() {
            return self.get_instance(instance_id);
        }

        self.update_state(|data| {
            let index = data
                .instances
                .iter()
                .position(|item| item.id == instance_id)
                .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
            if data.instances[index].server_version != server_version {
                Arc::make_mut(data).instances[index].server_version = server_version;
            }
            Ok(data.instances[index].clone())
        })
    }

    pub fn set_instance_pid(
        &self,
        instance_id: &str,
        pid: Option<u32>,
        status: ServerStatus,
    ) -> Result<ServerInstance, String> {
        self.persist_change(|data| {
            if pid.is_none() {
                data.server_sessions.remove(instance_id);
            }
            let instance = data
                .instances
                .iter_mut()
                .find(|item| item.id == instance_id)
                .ok_or_else(|| format!("未找到服务器实例：{instance_id}"))?;
            instance.pid = pid;
            instance.status = status.clone();
            if status == ServerStatus::Stopped {
                instance.last_stopped_at = Some(current_timestamp_text());
                instance.players = 0;
            }
            if status == ServerStatus::Error {
                instance.players = 0;
            }
            Ok(instance.clone())
        })
    }
}
