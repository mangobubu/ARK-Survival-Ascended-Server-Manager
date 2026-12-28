use chrono::{DateTime, Local};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn current_time_text() -> String {
    local_time_text(SystemTime::now())
}

fn local_time_text(time: SystemTime) -> String {
    DateTime::<Local>::from(time).format("%H:%M:%S").to_string()
}

pub fn current_timestamp_text() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("{seconds}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::time::Duration;

    #[test]
    fn 日志时间与管理器所在机器的本地时钟一致() {
        let before = Local::now().format("%T").to_string();
        let text = current_time_text();
        let after = Local::now().format("%T").to_string();
        assert!(
            text == before || text == after,
            "{text} 与本地时间 {before}、{after} 不符"
        );
    }

    #[test]
    fn 日志按本地午夜跨日并保留两位时分秒() {
        let last_second: SystemTime = Local
            .with_ymd_and_hms(2026, 12, 28, 23, 59, 59)
            .unwrap()
            .into();
        assert_eq!(local_time_text(last_second), "23:59:59");
        assert_eq!(
            local_time_text(last_second + Duration::from_secs(1)),
            "00:00:00"
        );
    }
}
