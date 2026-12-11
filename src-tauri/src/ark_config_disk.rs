use crate::{
    ark_config_game_user_settings::{is_map_setting, render_game_user_settings},
    ark_config_ini::{overrides, render_engine_ini, render_game_ini},
    ark_config_ini_merge::merge_with_custom,
    instance_config_import_ini::{IniDocument, IniFile, PreservedIni, read_text, restore_text},
    instance_config_import_readers::read_config_file,
    models::{ModItem, ServerInstance},
};
use serde_json::{Map, Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

struct StagedIni {
    path: PathBuf,
    original: Option<String>,
    replacement: NamedTempFile,
    backup: Option<NamedTempFile>,
}

fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile, String> {
    let mut temp = NamedTempFile::new_in(path.parent().expect("INI 目录"))
        .map_err(|e| format!("无法创建配置临时文件 {}：{e}", path.display()))?;
    temp.write_all(bytes)
        .and_then(|_| temp.flush())
        .map_err(|e| format!("无法暂存配置文件 {}：{e}", path.display()))?;
    Ok(temp)
}

#[derive(Debug, Default)]
pub(crate) struct IniBackups(Vec<(PathBuf, Option<NamedTempFile>)>);

impl IniBackups {
    pub(crate) fn restore(self, mut message: String) -> String {
        for (path, backup) in self.0.into_iter().rev() {
            let result = match backup {
                Some(copy) => copy.persist(&path).map(|_| ()).map_err(|e| e.error),
                None => fs::remove_file(&path),
            };
            if let Err(e) = result {
                message.push_str(&format!("；无法恢复 {}：{e}", path.display()));
            }
        }
        message
    }
}

fn commit(files: Vec<StagedIni>) -> Result<IniBackups, String> {
    for file in &files {
        if read_text(&file.path)? != file.original {
            return Err(format!(
                "配置文件已被其他程序修改，请重新读取 {}",
                file.path.display()
            ));
        }
    }
    let mut committed = IniBackups::default();
    for file in files {
        if let Err(err) = file.replacement.persist(&file.path) {
            return Err(committed.restore(format!(
                "无法替换配置文件 {}：{}",
                file.path.display(),
                err.error
            )));
        }
        committed.0.push((file.path, file.backup));
    }
    Ok(committed)
}

pub(crate) fn apply_files(
    dir: &Path,
    base_dir: &Path,
    instance: &ServerInstance,
    config: &Value,
    mods: &[ModItem],
    previous: Option<&Value>,
) -> Result<(Value, IniBackups), String> {
    let mut saved = config.clone();
    let mut originals = Vec::new();
    for file in IniFile::ALL {
        let path = dir.join(file.name());
        let existing = read_text(&base_dir.join(file.name()))?;
        let key = file.custom().1;
        let disk_doc = IniDocument::parse(file, existing.as_deref().unwrap_or_default());
        let mut retain_disk_custom = false;
        if existing.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            let disk = disk_doc.custom.as_deref();
            let desired = config.get(key).and_then(Value::as_str);
            retain_disk_custom = match previous {
                Some(prior) => prior.get(key) == config.get(key),
                None => desired.is_none() || desired == disk,
            };
            if retain_disk_custom {
                saved[key] = Value::String(disk.unwrap_or_default().to_owned());
            }
        }
        originals.push((file, path, existing, disk_doc, retain_disk_custom));
    }
    let input = overrides::upgrade(&mut saved)?;
    let mut snapshot = PreservedIni::new();
    let mut files = Vec::new();
    for (file, path, existing, disk_doc, retain_disk_custom) in originals {
        let original = existing.as_deref().unwrap_or_default();
        let fallback;
        let (base, document) = if original.trim().is_empty() {
            fallback = restore_text(
                file,
                input.get(&file).map(Vec::as_slice).unwrap_or_default(),
            )?;
            (fallback.as_str(), IniDocument::parse(file, &fallback))
        } else {
            (original, disk_doc)
        };
        overrides::fill_missing(
            file,
            &document,
            &mut saved,
            (!original.trim().is_empty()).then_some(instance),
        );
        let retain_stack_operations = file == IniFile::Game
            && document
                .has_array_operations(&[file.custom().0, ""], "ConfigOverrideItemMaxQuantity")
            && match previous {
                Some(prior) => prior.get("itemStackOverrides") == config.get("itemStackOverrides"),
                None => config
                    .get("itemStackOverrides")
                    .and_then(Value::as_array)
                    .is_none_or(Vec::is_empty),
            };
        if retain_stack_operations {
            saved["itemStackOverrides"] = json!([]);
        }
        let generated = match file {
            IniFile::User => render_game_user_settings(instance, &saved, mods),
            IniFile::Game => render_game_ini(&saved),
            IniFile::Engine => render_engine_ini(&saved),
        };
        let mut managed = overrides::cleared_keys(file, &saved);
        if file == IniFile::User {
            managed.extend_from_slice(crate::ark_config_game_user_settings::LEGACY_QUERY_PORT_KEYS);
        }
        if file == IniFile::Game && !retain_stack_operations {
            managed.push((file.custom().0, "ConfigOverrideItemMaxQuantity"));
        }
        // 新目录也可恢复自定义块与块外同名行的相对顺序。显式编辑时，由渲染器接管该键。
        let retain_restored = original.trim().is_empty()
            && document.custom.as_deref().is_some_and(|text| {
                Some(text) == saved.get(file.custom().1).and_then(Value::as_str)
            });
        let merged = merge_with_custom(
            base,
            &generated,
            &managed,
            retain_disk_custom || retain_restored,
        );
        let mut parsed = Map::new();
        let remaining = read_config_file(
            file,
            &merged,
            &mut parsed,
            &mut Vec::new(),
            &mut Default::default(),
        );
        if !remaining.is_empty() {
            snapshot.insert(file, remaining);
        }
        if let Some(custom) = parsed.remove(file.custom().1) {
            saved[file.custom().1] = custom;
        }
        if file == IniFile::User {
            for (key, value) in parsed {
                if is_map_setting(&key.to_ascii_lowercase()) {
                    saved[key] = value;
                }
            }
        }
        // 复制时以源 INI 为合并基准，覆盖检查和回滚始终针对目标文件。
        let original = if base_dir == dir {
            existing
        } else {
            read_text(&path)?
        };
        if original.as_deref() != Some(&merged) {
            let backup = if original.is_some() {
                let old = fs::read(&path)
                    .map_err(|e| format!("无法读取配置文件 {}：{e}", path.display()))?;
                Some(stage(&path, &old)?)
            } else {
                None
            };
            files.push(StagedIni {
                replacement: stage(&path, merged.as_bytes())?,
                path,
                backup,
                original,
            });
        }
    }
    let backups = commit(files)?;
    saved["preservedIni"] = json!(snapshot);
    Ok((saved, backups))
}
