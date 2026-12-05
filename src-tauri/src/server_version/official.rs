use super::parser::parse_official_server_status;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

const STATUS_URL: &str = "https://cdn2.arkdedicated.com/asa/officialserverstatus.ini";
const VERSION_TTL: Duration = Duration::from_secs(5 * 60);
const RETRY_DELAY: Duration = Duration::from_secs(30);

struct CachedVersion {
    result: Result<String, String>,
    expires_at: Instant,
}

static CACHE: Mutex<Option<CachedVersion>> = Mutex::const_new(None);

#[tauri::command]
pub(crate) async fn get_official_server_version() -> Result<String, String> {
    // 桌面和 Web 端共享此查询，同时刷新时只向官方发送一次请求。
    let mut cache = CACHE.lock().await;
    if let Some(cached) = cache.as_ref()
        && Instant::now() < cached.expires_at
    {
        return cached.result.clone();
    }

    let result = fetch_status()
        .await
        .map_err(|error| format!("读取 ASA 官方服务端状态失败：{error}"))
        .and_then(|body| {
            parse_official_server_status(&body)
                .ok_or_else(|| "ASA 官方状态未提供服务端版本号".to_string())
        });
    let ttl = if result.is_ok() {
        VERSION_TTL
    } else {
        RETRY_DELAY
    };
    *cache = Some(CachedVersion {
        result: result.clone(),
        expires_at: Instant::now() + ttl,
    });
    result
}

async fn fetch_status() -> reqwest::Result<String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()?
        .get(STATUS_URL)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await
}

#[cfg(test)]
mod tests {
    use super::{get_official_server_version, parse_official_server_status};

    #[tokio::test]
    #[ignore = "需要联网访问 ASA 官方状态接口"]
    async fn reads_live_official_server_version() {
        let version = get_official_server_version().await.expect("读取官方版本");
        println!("ASA 官方服务端版本：{version}");
        assert!(version.starts_with('v'));
    }

    #[test]
    fn reads_game_version_only_from_the_official_network_status() {
        let status = r#"ARK Official Server Network Status: <RichColor Color="0, 1, 0, 1">Online (v98.28)</>
Event v2.0"#;
        assert_eq!(
            parse_official_server_status(status).as_deref(),
            Some("v98.28")
        );
        for missing in [
            r#"ARK Official Server Network Status: <RichColor Color="0.5, 1, 0, 1">Online</>
Event v2.0"#,
            "ARK Official Server Network Status: Online (27074209)",
            "<html>Service unavailable v1.2</html>",
        ] {
            assert_eq!(parse_official_server_status(missing), None);
        }
    }
}
