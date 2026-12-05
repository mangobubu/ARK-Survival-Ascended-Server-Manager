mod fields;
mod launch;
mod plan;
mod review;
mod settings;

use crate::{
    app_state::AppRuntime, command_events::publish_instances_changed,
    instance_runtime_config::install_path_key,
};
use plan::prepare;
pub(crate) use review::{Decision, Outcome, Preview, ProfileFile};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::Path,
};
use tauri::{AppHandle, State};

#[derive(Clone, Default)]
struct Reservations {
    ids: HashSet<String>,
    paths: HashSet<String>,
    names: HashSet<String>,
    ports: HashSet<u16>,
}

impl Reservations {
    fn load(runtime: &AppRuntime) -> Result<Self, String> {
        let mut used = Self::default();
        for item in runtime.list_instances()? {
            used.ids.insert(item.id);
            used.paths.insert(install_path_key(&item.install_path));
            used.names.insert(item.name.to_lowercase());
            used.ports.extend([item.game_port, item.rcon_port]);
        }
        Ok(used)
    }
}

// 校验实际将读取或写入的目标；缺少的 INI 也要检查其最近的现存父目录。
fn inside(root: &Path, path: &Path) -> Result<(), String> {
    for candidate in path.ancestors() {
        match fs::symlink_metadata(candidate) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.to_string()),
            Ok(_) => {
                let resolved = candidate.canonicalize().map_err(|e| e.to_string())?;
                if resolved.starts_with(root) {
                    return Ok(());
                }
                break;
            }
        }
    }
    Err("配置或日志路径位于所选实例目录之外".into())
}

fn validate_files(files: &[ProfileFile]) -> Result<(), String> {
    if files.is_empty() {
        return Err("请选择包含 .profile 文件的文件夹或文件".into());
    }
    if files.iter().map(|f| f.content.len()).sum::<usize>() > 8 * 1024 * 1024 {
        return Err("每次导入的 .profile 文件合计不能超过 8 MB".into());
    }
    let mut names = HashSet::new();
    for file in files {
        if !file.name.to_ascii_lowercase().ends_with(".profile")
            || file.name.contains(['/', '\\'])
            || !names.insert(file.name.to_lowercase())
        {
            return Err("请选择文件名互不重复的 .profile 文件".into());
        }
    }
    Ok(())
}

pub(crate) fn preview_batch(
    runtime: &AppRuntime,
    files: &[ProfileFile],
    desktop: bool,
) -> Result<Vec<Preview>, String> {
    validate_files(files)?;
    let mut used = Reservations::load(runtime)?;
    Ok(files
        .iter()
        .map(|file| prepare(runtime, file, desktop, &mut used, None).row)
        .collect())
}

pub(crate) fn apply_batch(
    runtime: &AppRuntime,
    files: &[ProfileFile],
    desktop: bool,
    decisions: &BTreeMap<String, Decision>,
) -> Result<Vec<Outcome>, String> {
    validate_files(files)?;
    if decisions.is_empty()
        || decisions
            .keys()
            .any(|name| !files.iter().any(|f| &f.name == name))
    {
        return Err("待导入文件与预览不一致，请重新预览".into());
    }
    let mut used = Reservations::load(runtime)?;
    let mut results = Vec::new();
    for file in files {
        let Some(decision) = decisions.get(&file.name) else {
            continue;
        };
        let mut next = used.clone();
        let plan = prepare(runtime, file, desktop, &mut next, Some(decision));
        let (status, message) = if plan.row.skipped {
            ("skipped", "此目录已登记".into())
        } else if let Some(payload) = plan.payload {
            match runtime.adopt_profile_instance(payload) {
                Ok(instance) => {
                    used = next;
                    ("imported", instance.name)
                }
                Err(e) => ("failed", e),
            }
        } else {
            (
                "failed",
                plan.row
                    .error
                    .unwrap_or_else(|| "仍有未解决的缺失项或冲突，请重新预览".into()),
            )
        };
        results.push(Outcome {
            file_name: file.name.clone(),
            status,
            message,
        });
    }
    Ok(results)
}

pub(crate) async fn preview_for_runtime(
    runtime: AppRuntime,
    files: Vec<ProfileFile>,
    desktop: bool,
) -> Result<Vec<Preview>, String> {
    tokio::task::spawn_blocking(move || preview_batch(&runtime, &files, desktop))
        .await
        .map_err(|e| e.to_string())?
}

pub(crate) async fn apply_for_runtime(
    app: AppHandle,
    runtime: AppRuntime,
    files: Vec<ProfileFile>,
    desktop: bool,
    decisions: BTreeMap<String, Decision>,
) -> Result<Vec<Outcome>, String> {
    let result =
        tokio::task::spawn_blocking(move || apply_batch(&runtime, &files, desktop, &decisions))
            .await
            .map_err(|e| e.to_string())??;
    if result.iter().any(|row| row.status == "imported") {
        publish_instances_changed(&app);
    }
    Ok(result)
}

#[tauri::command]
pub(crate) async fn preview_profile_import(
    runtime: State<'_, AppRuntime>,
    files: Vec<ProfileFile>,
) -> Result<Vec<Preview>, String> {
    preview_for_runtime(runtime.inner().clone(), files, true).await
}

#[tauri::command]
pub(crate) async fn import_profiles(
    app: AppHandle,
    runtime: State<'_, AppRuntime>,
    files: Vec<ProfileFile>,
    decisions: BTreeMap<String, Decision>,
) -> Result<Vec<Outcome>, String> {
    apply_for_runtime(app, runtime.inner().clone(), files, true, decisions).await
}
