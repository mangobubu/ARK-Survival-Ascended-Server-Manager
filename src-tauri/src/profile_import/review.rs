use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileFile {
    pub name: String,
    pub content: String,
    pub install_path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Decision {
    pub revision: String,
    pub answers: BTreeMap<String, Answer>,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum Answer {
    Choice { source: String },
    Manual { text: String },
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    pub file_name: String,
    pub name: String,
    pub revision: String,
    pub install_path: String,
    pub issues: Vec<Issue>,
    pub skipped: bool,
    pub error: Option<String>,
    pub needs_path: bool,
    pub api_setup: bool,
    pub legacy_wipe_schedule: bool,
}

#[derive(Serialize)]
pub(crate) struct Issue {
    pub key: &'static str,
    pub label: &'static str,
    pub reason: String,
    pub secret: bool,
    pub choices: Vec<Choice>,
}

#[derive(Serialize)]
pub(crate) struct Choice {
    pub source: &'static str,
    pub value: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Outcome {
    pub file_name: String,
    pub status: &'static str,
    pub message: String,
}

/// 预览仅返回可展示的候选值。提交时按来源重新取值，口令不会随预览发送到页面。
pub(super) struct Review<'a> {
    pub issues: Vec<Issue>,
    pub unresolved: bool,
    pub answers: Option<&'a BTreeMap<String, Answer>>,
}

impl Review<'_> {
    pub fn missing_ini(&mut self, missing: &[&str]) {
        if missing.is_empty() {
            return;
        }
        let source = "使用已有配置";
        self.issues.push(Issue {
            key: "missingIni",
            label: "缺少服务端配置文件",
            reason: missing.join("、"),
            secret: false,
            choices: vec![Choice {
                source,
                value: Some("缺少的 INI 将按导入值和默认值创建".into()),
            }],
        });
        if !matches!(self.answers.and_then(|a|a.get("missingIni")), Some(Answer::Choice {source: choice}) if choice==source)
        {
            self.unresolved = true;
        }
    }
    pub fn field<const N: usize>(
        &mut self,
        key: &'static str,
        label: &'static str,
        required: bool,
        sources: [(&'static str, Option<String>); N],
    ) -> String {
        let mut distinct: Vec<(&str, String)> = Vec::new();
        for (source, value) in sources {
            let Some(value) = value else { continue };
            if required && value.trim().is_empty() {
                continue;
            }
            if !distinct
                .iter()
                .any(|(_, other)| equivalent(key, other, &value))
            {
                distinct.push((source, value));
            }
        }
        if distinct.len() == 1 || (distinct.is_empty() && !required) {
            // 其他行可能被取消勾选，旧服也可能已停机。仍采用预览时明确选定的新名称或端口。
            if matches!(key, "name" | "gamePort" | "rconPort")
                && let Some(Answer::Manual { text }) = self.answers.and_then(|a| a.get(key))
            {
                return text.trim().into();
            }
            return distinct.pop().map(|(_, value)| value).unwrap_or_default();
        }
        let reason = if distinct.is_empty() {
            "缺少必填值"
        } else {
            "来源不一致"
        };
        let secret = crate::asa_config_metadata::is_sensitive_export_key(key);
        let choices = distinct
            .iter()
            .map(|(source, value)| Choice {
                source,
                value: (!secret).then(|| value.clone()),
            })
            .collect();
        self.issues.push(Issue {
            key,
            label,
            reason: reason.into(),
            secret,
            choices,
        });
        let selected = match self.answers.and_then(|a| a.get(key)) {
            Some(Answer::Choice { source }) => distinct
                .iter()
                .find(|(candidate, _)| candidate == source)
                .map(|(_, v)| v.clone()),
            Some(Answer::Manual { text }) if !required || !text.trim().is_empty() => {
                Some(text.trim().into())
            }
            _ => None,
        };
        if let Some(value) = selected {
            return value;
        }
        self.unresolved = true;
        distinct
            .into_iter()
            .next()
            .map(|(_, v)| v)
            .unwrap_or_default()
    }

    pub fn correction(
        &mut self,
        key: &'static str,
        label: &'static str,
        reason: String,
        current: &str,
    ) -> String {
        if let Some(issue) = self.issues.iter_mut().find(|issue| issue.key == key) {
            issue.reason = reason;
        } else {
            self.issues.push(Issue {
                key,
                label,
                reason,
                secret: false,
                choices: vec![],
            });
        }
        if let Some(Answer::Manual { text }) = self.answers.and_then(|a| a.get(key)) {
            return text.trim().to_owned();
        }
        self.unresolved = true;
        current.to_owned()
    }
}

fn equivalent(key: &str, left: &str, right: &str) -> bool {
    match key {
        #[cfg(windows)]
        "clusterDirOverride" => cluster_directory_key(left) == cluster_directory_key(right),
        "mapCode" | "mode" => left.eq_ignore_ascii_case(right),
        "gamePort" | "rconPort" | "maxPlayers" => {
            left == right
                || left
                    .parse::<u32>()
                    .ok()
                    .zip(right.parse::<u32>().ok())
                    .is_some_and(|(a, b)| a == b)
        }
        _ => left == right,
    }
}

#[cfg(windows)]
fn cluster_directory_key(value: &str) -> std::path::PathBuf {
    use crate::instance_runtime_config::{install_path_key, normalize_path_text};
    use std::path::{Component, Prefix};

    let path = normalize_path_text(value);
    // 本机绝对路径可能含 8.3 短名。相对路径以游戏目录为基准，UNC 路径只做文本比较。
    if path.is_absolute()
        && let Some(Component::Prefix(prefix)) = path.components().next()
        && matches!(prefix.kind(), Prefix::Disk(_))
    {
        return install_path_key(value).into();
    }
    path.to_string_lossy().to_lowercase().into()
}
