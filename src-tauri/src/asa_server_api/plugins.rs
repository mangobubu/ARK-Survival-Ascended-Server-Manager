mod catalog;
mod installed;
mod package;
#[cfg(test)]
mod tests;

use super::{
    ApiInstallation, CORE, DEPLOY_LOCK, archive::checked_path, blocking, installed_server_dir,
};
use crate::{app_state::AppRuntime, command_events::emit_instance_log};
use base64ct::{Base64, Encoding};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};
use tauri::{AppHandle, State};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Inventory {
    api_ready: bool,
    plugins: Vec<installed::Installed>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Action {
    Download {
        resource_id: u64,
        folder: Option<String>,
    },
    Import {
        resource_id: Option<u64>,
        folder: Option<String>,
        source: ImportSource,
    },
    Uninstall {
        folder: String,
    },
    Associate {
        resource_id: u64,
        folder: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImportSource {
    DesktopPath(PathBuf),
    ZipBase64(String),
}

fn location(install: &Path) -> Result<(PathBuf, bool), String> {
    let server = installed_server_dir(install)?;
    checked_path(&server, Path::new(CORE))?;
    let api = ApiInstallation::detect(&server.join("ArkAscendedServer.exe"));
    if api == ApiInstallation::Missing {
        return Err("此实例未安装 ASA Server API".into());
    }
    Ok((
        checked_path(&server, Path::new("ArkApi/Plugins"))?,
        api.ready(),
    ))
}

pub(crate) async fn inventory(runtime: &AppRuntime, id: &str) -> Result<Inventory, String> {
    let instance = runtime.get_instance(id)?;
    blocking(move || {
        let (root, api_ready) = location(Path::new(&instance.install_path))?;
        Ok(Inventory {
            api_ready,
            plugins: installed::list(&root)?,
        })
    })
    .await
}

pub(crate) async fn manage(
    app: &AppHandle,
    runtime: &AppRuntime,
    id: &str,
    action: Action,
    desktop: bool,
) -> Result<String, String> {
    if !desktop
        && matches!(
            action,
            Action::Import {
                source: ImportSource::DesktopPath(_),
                ..
            }
        )
    {
        return Err("Web 端请上传所选 ZIP 文件".into());
    }
    let (instance, operation) = runtime.begin_instance_update(id)?;
    let (root, ready) = location(Path::new(&instance.install_path))?;
    if !ready {
        return Err("请先在实例的更多菜单中完成 ASA Server API 部署".into());
    }
    let cancel = operation.cancel_token();
    // 下载前验证资源站分类和授权。写入阶段与 API 框架部署共用同一把锁。
    let downloaded = match &action {
        Action::Download { resource_id, .. } => {
            Some(catalog::download(&catalog::find(*resource_id).await?).await?)
        }
        Action::Associate { resource_id, .. }
        | Action::Import {
            resource_id: Some(resource_id),
            ..
        } => {
            catalog::find(*resource_id).await?;
            None
        }
        _ => None,
    };
    let guard = DEPLOY_LOCK.lock().await;
    let result = blocking(move || {
        let (_guard, _operation) = (guard, operation);
        package::check_cancel(&cancel)?;
        // 等待网络和部署锁期间，实例路径可能已被外部工具修改。
        let (current, ready) = location(Path::new(&instance.install_path))?;
        if current != root || !ready {
            return Err("实例的 API 目录已变化，请刷新后重试".into());
        }
        match action {
            Action::Download {
                resource_id,
                folder,
            } => {
                let package = downloaded.ok_or("未取得插件 ZIP")?;
                package::install(
                    package::open_package(package.zip.path())?,
                    &root,
                    folder.as_deref(),
                    Some(resource_id),
                    Some(&package.version),
                    &cancel,
                )
            }
            Action::Import {
                resource_id,
                folder,
                source,
            } => match source {
                ImportSource::DesktopPath(path) => {
                    if !path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                    {
                        return Err("请选择 ZIP 安装包".into());
                    }
                    package::install(
                        package::open_package(&path)?,
                        &root,
                        folder.as_deref(),
                        resource_id,
                        None,
                        &cancel,
                    )
                }
                ImportSource::ZipBase64(data) => {
                    const MAX_UPLOAD: usize = 11 * 1024 * 1024;
                    if data.len() > MAX_UPLOAD.div_ceil(3) * 4 {
                        return Err("Web 导入支持最大 11 MiB 的 ZIP，更大的包可在桌面端导入".into());
                    }
                    let bytes = Base64::decode_vec(&data).map_err(|_| "插件 ZIP 上传数据无效")?;
                    if bytes.len() > MAX_UPLOAD {
                        return Err("插件 ZIP 超过 Web 上传限制".into());
                    }
                    package::install(
                        Cursor::new(bytes),
                        &root,
                        folder.as_deref(),
                        resource_id,
                        None,
                        &cancel,
                    )
                }
            },
            Action::Uninstall { folder } => package::uninstall(&root, &folder),
            Action::Associate {
                resource_id,
                folder,
            } => {
                let dir = installed::existing(&root, &folder)?;
                installed::check_association(&root, resource_id, &folder)?;
                let mut record: installed::Record =
                    installed::read_json(&dir, installed::RECORD)?.unwrap_or_default();
                if record.resource_id != Some(resource_id) {
                    record.release = None;
                }
                record.resource_id = Some(resource_id);
                installed::write_record(&dir, &record)?;
                Ok(format!("已关联 {folder} 的官网资源"))
            }
        }
    })
    .await;
    if let Ok(ref message) = result {
        let _ = emit_instance_log(app, runtime, &instance.name, "info", message);
    }
    result
}

#[tauri::command]
pub(crate) async fn list_api_plugin_catalog(refresh: bool) -> Result<catalog::Catalog, String> {
    catalog::list(refresh).await
}

#[tauri::command]
pub(crate) async fn list_installed_api_plugins(
    runtime: State<'_, AppRuntime>,
    instance_id: String,
) -> Result<Inventory, String> {
    inventory(runtime.inner(), &instance_id).await
}

#[tauri::command]
pub(crate) async fn manage_api_plugin(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    instance_id: String,
    action: Action,
) -> Result<String, String> {
    manage(&app, runtime.inner(), &instance_id, action, true).await
}
