use serde_json::Value;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::broadcast;

pub const ADD_INSTANCE_CREATED_EVENT: &str = "asa-instance-created";
pub const SETTINGS_CHANGED_EVENT: &str = "asa-global-settings-changed";
pub const LOG_LINE_EVENT: &str = "asa:log-line";
pub const LOGS_CLEARED_EVENT: &str = "asa:logs-cleared";
pub const LOGS_RESET_EVENT: &str = "asa:logs-reset";
pub const INSTANCE_STATUS_EVENT: &str = "asa:instance-status";
pub const INSTANCE_METRICS_EVENT: &str = "asa:instance-metrics";
pub const JOB_PROGRESS_EVENT: &str = "asa:job-progress";
pub const MANAGER_UPDATE_PROGRESS_EVENT: &str = "asa:manager-update-progress";
pub const INSTANCE_CONFIG_CHANGED_EVENT: &str = "asa:instance-config-changed";
pub const INSTANCE_DELETED_EVENT: &str = "asa:instance-deleted";
pub const INSTANCES_CHANGED_EVENT: &str = "asa:instances-changed";

#[derive(Clone)]
pub struct SyncEventBus {
    sender: broadcast::Sender<Arc<str>>,
    next_id: Arc<AtomicU64>,
}

impl Default for SyncEventBus {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(512);
        Self {
            sender,
            next_id: Arc::new(AtomicU64::new(1)),
        }
    }
}

impl SyncEventBus {
    pub fn publish(&self, name: &str, payload: Value) {
        if self.sender.receiver_count() == 0 {
            return;
        }
        // 每条事件只生成一次紧凑 JSON 和 SSE 帧，所有 Web 客户端共享同一块内存。
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let frame = format!("id: {id}\nevent: {name}\ndata: {payload}\n\n");
        let _ = self.sender.send(frame.into());
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<str>> {
        self.sender.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 多个客户端共用事件内容且断开后释放() {
        let bus = SyncEventBus::default();
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        bus.publish(
            LOG_LINE_EVENT,
            serde_json::json!({"message": "测试\n第二行"}),
        );
        let first = a.try_recv().unwrap();
        assert_eq!(
            &*first,
            "id: 1\nevent: asa:log-line\ndata: {\"message\":\"测试\\n第二行\"}\n\n"
        );
        assert!(Arc::ptr_eq(&first, &b.try_recv().unwrap()));
        let weak = Arc::downgrade(&first);
        drop(first);
        assert!(weak.upgrade().is_none());
        drop((a, b));
        assert_eq!(bus.sender.receiver_count(), 0);
    }
}
