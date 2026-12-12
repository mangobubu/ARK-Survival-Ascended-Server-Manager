use super::{key_values::app_state, types::ManifestProgress};

pub(crate) fn parse_manifest_progress(content: &str) -> Option<ManifestProgress> {
    let fields = app_state(content)?;
    let bytes = |key: &str| {
        fields
            .get(key)
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0)
    };
    let bytes_to_download = bytes("bytestodownload");
    let bytes_downloaded = bytes("bytesdownloaded");
    let bytes_to_stage = bytes("bytestostage");
    let bytes_staged = bytes("bytesstaged");

    if bytes_to_download > 0 && bytes_downloaded < bytes_to_download {
        return Some(ManifestProgress {
            phase: "downloading".to_string(),
            downloaded_bytes: bytes_downloaded,
            total_bytes: Some(bytes_to_download),
        });
    }

    // SteamCMD 启动时旧清单可能仍保留上次已完成的字节数，不能显示为本次下载 100%。
    if bytes_to_stage > 0 && bytes_staged < bytes_to_stage {
        return Some(ManifestProgress {
            phase: "committing".to_string(),
            downloaded_bytes: bytes_staged,
            total_bytes: Some(bytes_to_stage),
        });
    }

    None
}
