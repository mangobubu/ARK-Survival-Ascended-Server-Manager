mod catalog;
mod installed;
mod package;
#[cfg(test)]
mod tests;

use super::{
    ApiInstallation, CORE, DEPLOY_LOCK, archive::checked_path, blocking, installed_server_dir,
};
use crate::{
    app_state::AppRuntime,
    command_events::emit_instance_log,
    models::{BatchOutcome, validate_batch_ids},
};
use base64ct::{Base64, Encoding};
use serde::{Deserialize, Serialize};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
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
pub(crate) enum Operation {
    Download {
        resource_id: u64,
    },
    Import {
        resource_id: Option<u64>,
        source: ImportSource,
    },
    Uninstall {},
    Associate {
        resource_id: u64,
    },
}

#[derive(Deserialize)]
pub(crate) struct Action {
    folder: Option<String>,
    #[serde(flatten)]
    operation: Operation,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Target {
    instance_id: String,
    folder: Option<String>,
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

impl ImportSource {
    fn prepare(self) -> Result<package::Package, String> {
        match self {
            Self::DesktopPath(path) => {
                if !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
                {
                    return Err("请选择 ZIP 安装包".into());
                }
                package::prepare(package::open_package(&path)?)
            }
            Self::ZipBase64(data) => {
                const MAX_UPLOAD: usize = 11 * 1024 * 1024;
                if data.len() > MAX_UPLOAD.div_ceil(3) * 4 {
                    return Err("Web 导入支持最大 11 MiB 的 ZIP，更大的包可在桌面端导入".into());
                }
                let bytes = Base64::decode_vec(&data).map_err(|_| "插件 ZIP 上传数据无效")?;
                if bytes.len() > MAX_UPLOAD {
                    return Err("插件 ZIP 超过 Web 上传限制".into());
                }
                package::prepare(Cursor::new(bytes))
            }
        }
    }
}

enum Prepared {
    Install {
        package: package::Package,
        resource_id: Option<u64>,
        version: Option<String>,
        update_matching: bool,
    },
    Uninstall,
    Associate(u64),
}

impl Prepared {
    fn apply(
        &mut self,
        root: &Path,
        folder: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String, String> {
        package::check_cancel(cancel)?;
        match self {
            Self::Install {
                package,
                resource_id,
                version,
                update_matching,
            } => package::install_prepared(
                package,
                root,
                folder,
                *resource_id,
                version.as_deref(),
                *update_matching,
                cancel,
            ),
            Self::Uninstall => package::uninstall(root, folder.ok_or("请选择已安装的插件")?),
            Self::Associate(id) => {
                let folder = folder.ok_or("请选择已安装的插件")?;
                let dir = installed::existing(root, folder)?;
                installed::check_association(root, *id, folder)?;
                let mut record: installed::Record =
                    installed::read_json(&dir, installed::RECORD)?.unwrap_or_default();
                if record.resource_id != Some(*id) {
                    record.release = None;
                }
                record.resource_id = Some(*id);
                installed::write_record(&dir, &record)?;
                Ok(format!("已关联 {folder} 的官网资源"))
            }
        }
    }
}

pub(crate) async fn distribute(
    runtime: &AppRuntime,
    targets: Vec<Target>,
    action: Operation,
    desktop: bool,
    batch: bool,
) -> Result<Vec<BatchOutcome>, String> {
    if !desktop
        && matches!(
            action,
            Operation::Import {
                source: ImportSource::DesktopPath(_),
                ..
            }
        )
    {
        return Err("Web 端请上传所选 ZIP 文件".into());
    }
    validate_batch_ids(targets.iter().map(|target| target.instance_id.as_str()))?;
    let mut outcomes = Vec::new();
    let mut jobs = Vec::new();
    for target in targets {
        let begin = || {
            let (instance, guard) = runtime.begin_instance_update(&target.instance_id)?;
            let (root, ready) = location(Path::new(&instance.install_path))?;
            if !ready {
                return Err("请先在实例的更多菜单中完成 ASA Server API 部署".to_owned());
            }
            Ok((instance.install_path, root, guard))
        };
        match begin() {
            Ok(job) => jobs.push((target, job)),
            Err(error) => outcomes.push(BatchOutcome::new(target.instance_id, Err(error))),
        }
    }
    if jobs.is_empty() {
        return Ok(outcomes);
    }

    // 官网校验和下载只做一次，文件操作与框架部署串行执行。
    let downloaded = match &action {
        Operation::Download { resource_id } => {
            Some(catalog::download(&catalog::find(*resource_id).await?).await?)
        }
        Operation::Associate { resource_id }
        | Operation::Import {
            resource_id: Some(resource_id),
            ..
        } => {
            catalog::find(*resource_id).await?;
            None
        }
        _ => None,
    };
    let guard = DEPLOY_LOCK.lock().await;
    blocking(move || {
        let _guard = guard;
        let mut prepared = match action {
            Operation::Download { resource_id } => {
                let download = downloaded.ok_or("未取得插件 ZIP")?;
                Prepared::Install {
                    package: package::prepare(package::open_package(download.zip.path())?)?,
                    resource_id: Some(resource_id),
                    version: Some(download.version),
                    update_matching: false,
                }
            }
            Operation::Import {
                resource_id,
                source,
            } => Prepared::Install {
                package: source.prepare()?,
                resource_id,
                version: None,
                update_matching: batch && resource_id.is_none(),
            },
            Operation::Uninstall {} => Prepared::Uninstall,
            Operation::Associate { resource_id } => Prepared::Associate(resource_id),
        };
        for (target, (install_path, root, operation)) in jobs {
            let result = location(Path::new(&install_path)).and_then(|(current, ready)| {
                if current != root || !ready {
                    return Err("实例的 API 目录已变化，请刷新后重试".into());
                }
                prepared.apply(&root, target.folder.as_deref(), &operation.cancel_token())
            });
            outcomes.push(BatchOutcome::new(target.instance_id, result));
        }
        Ok(outcomes)
    })
    .await
}

pub(crate) async fn manage_batch(
    app: &AppHandle,
    runtime: &AppRuntime,
    targets: Vec<Target>,
    action: Operation,
    desktop: bool,
    batch: bool,
) -> Result<Vec<BatchOutcome>, String> {
    let outcomes = distribute(runtime, targets, action, desktop, batch).await?;
    for outcome in &outcomes {
        if outcome.ok
            && let Ok(instance) = runtime.get_instance(&outcome.instance_id)
        {
            let _ = emit_instance_log(app, runtime, &instance.name, "info", &outcome.message);
        }
    }
    Ok(outcomes)
}

pub(crate) async fn manage(
    app: &AppHandle,
    runtime: &AppRuntime,
    id: &str,
    action: Action,
    desktop: bool,
) -> Result<String, String> {
    let target = Target {
        instance_id: id.to_owned(),
        folder: action.folder,
    };
    let result = manage_batch(app, runtime, vec![target], action.operation, desktop, false)
        .await?
        .remove(0);
    if result.ok {
        Ok(result.message)
    } else {
        Err(result.message)
    }
}

#[tauri::command]
pub(crate) async fn batch_manage_api_plugin(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    targets: Vec<Target>,
    action: Operation,
) -> Result<Vec<BatchOutcome>, String> {
    manage_batch(&app, runtime.inner(), targets, action, true, true).await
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
