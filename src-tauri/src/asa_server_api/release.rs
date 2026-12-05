use super::{archive, blocking};
use reqwest::{
    Client, Response,
    header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH},
};
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use tokio::io::AsyncWriteExt;

const MAX_DOWNLOAD: u64 = 256 * 1024 * 1024;

pub(super) struct Release {
    pub(super) version: String,
    length: Option<u64>,
}

impl Release {
    fn from_response(response: &Response) -> Result<Self, String> {
        // HEAD 没有响应体，reqwest 的 content_length() 在此可能是 0。
        let length = response
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|value| value.to_str().ok()?.parse().ok());
        if length.is_some_and(|n| n == 0 || n > MAX_DOWNLOAD) {
            return Err("官方 API 安装包大小异常".into());
        }
        let version = response
            .headers()
            .get(CONTENT_DISPOSITION)
            .and_then(|value| version_from_disposition(value.to_str().ok()?))
            .ok_or("官方下载响应缺少可识别的 ASA Server API 版本")?;
        Ok(Self { version, length })
    }

    fn path(&self, cache: &Path) -> PathBuf {
        cache.join(format!("AsaApi_{}.zip", self.version))
    }
}

fn version_from_disposition(value: &str) -> Option<String> {
    let filename = value.split(';').find_map(|part| {
        let (key, value) = part.trim().split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case("filename")
            .then(|| value.trim().trim_matches('"'))
    })?;
    version_from_filename(filename)
}

pub(super) fn version_from_filename(filename: &str) -> Option<String> {
    let stem = filename.to_ascii_lowercase();
    let version = stem
        .strip_prefix("asaapi")?
        .strip_suffix(".zip")?
        .trim_start_matches(['_', '-', ' '])
        .trim_start_matches('v');
    valid_version(version).then(|| version.to_owned())
}

pub(super) fn valid_version(version: &str) -> bool {
    version.len() <= 64
        && version.starts_with(|c: char| c.is_ascii_digit())
        && version.ends_with(|c: char| c.is_ascii_alphanumeric())
        && !version.contains("..")
        && version
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".-_".contains(&c))
}

pub(super) async fn latest(client: &Client, url: &str) -> Result<Release, String> {
    let response = client
        .head(url)
        .header(CACHE_CONTROL, "no-cache")
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(|e| format!("无法查询 ASA Server API 官方最新版本：{e}"))?;
    Release::from_response(&response)
}

pub(super) async fn get_package(
    client: &Client,
    url: &str,
    latest: Release,
    cache: &Path,
    report: &impl Fn(&str),
) -> Result<(PathBuf, Release, bool), String> {
    let path = latest.path(cache);
    if path.is_file() {
        let cached_path = path.clone();
        let length = latest.length;
        let valid = blocking(move || Ok(archive::verify(&cached_path, length).is_ok())).await?;
        if valid {
            report(&format!(
                "使用共享缓存中的 ASA Server API {}",
                latest.version
            ));
            return Ok((path, latest, true));
        }
        report("API 缓存包校验失败，正在重新下载");
    }
    report(&format!("正在从官方下载 ASA Server API {}", latest.version));
    let mut response = client
        .get(url)
        .header(CACHE_CONTROL, "no-cache")
        .send()
        .await
        .and_then(Response::error_for_status)
        .map_err(|e| format!("下载 ASA Server API 失败：{e}"))?;
    // 查询与下载之间可能发生新发布，按实际响应版本入库。
    let release = Release::from_response(&response)?;
    fs::create_dir_all(cache).map_err(|e| format!("无法创建 API 缓存目录：{e}"))?;
    let temp =
        NamedTempFile::new_in(cache).map_err(|e| format!("无法创建 API 下载临时文件：{e}"))?;
    let mut file = tokio::fs::File::from_std(
        temp.reopen()
            .map_err(|e| format!("无法打开下载文件：{e}"))?,
    );
    let mut bytes = 0;
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("API 下载中断：{e}"))?
    {
        bytes += chunk.len() as u64;
        if bytes > MAX_DOWNLOAD {
            return Err("API 下载大小超出限制".into());
        }
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("无法写入 API 下载文件：{e}"))?;
    }
    file.flush()
        .await
        .map_err(|e| format!("无法完成 API 下载：{e}"))?;
    drop(file);
    let length = release.length;
    let temp = blocking(move || {
        archive::verify(temp.path(), length)?;
        Ok(temp)
    })
    .await?;
    let path = release.path(cache);
    temp.persist(&path)
        .map_err(|e| format!("无法保存 API 版本缓存：{e}"))?;
    Ok((path, release, false))
}
