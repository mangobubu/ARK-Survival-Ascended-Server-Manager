use super::AppRuntime;
use crate::server_log::RecentServerLogs;
use crate::{models::ServerStatus, server_log_reader::LogFileCursors};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ServerSession {
    pub(crate) started_at: SystemTime,
    pub(crate) capture_console: bool,
    pub(crate) cursors: LogFileCursors,
    #[serde(default)]
    pub(crate) recent_lines: RecentServerLogs,
    #[serde(default)]
    pub(crate) recent_activity: crate::server_log_reader::RecentActivity,
}

impl AppRuntime {
    pub(crate) fn check_recovery(&self, id: &str) -> Result<(), String> {
        match self
            .recovery_errors
            .lock()
            .map_err(|_| "接管状态锁已损坏")?
            .get(id)
        {
            Some(error) => Err(format!("正在重新核验服务端身份：{error}")),
            None => Ok(()),
        }
    }

    #[cfg(windows)]
    pub(crate) fn set_recovery_error(&self, id: &str, error: Option<&str>) -> Result<(), String> {
        let mut errors = self
            .recovery_errors
            .lock()
            .map_err(|_| "接管状态锁已损坏")?;
        match error {
            Some(error) => {
                errors.insert(id.into(), error.into());
            }
            None => {
                errors.remove(id);
            }
        }
        Ok(())
    }

    pub(crate) fn server_session(&self, id: &str) -> Result<Option<ServerSession>, String> {
        Ok(self
            .read_state()?
            .server_sessions
            .get(id)
            .map(|s| s.as_ref().clone()))
    }

    pub(crate) fn save_server_session(
        &self,
        id: &str,
        pid: Option<u32>,
        status: ServerStatus,
        session: &ServerSession,
    ) -> Result<(), String> {
        self.persist_change(|data| {
            let instance = data
                .instances
                .iter_mut()
                .find(|instance| instance.id == id)
                .ok_or_else(|| format!("未找到服务器实例：{id}"))?;
            instance.pid = pid;
            instance.status = status;
            instance.last_error = None;
            data.server_sessions
                .insert(id.to_string(), session.clone().into());
            Ok(())
        })
    }
}
