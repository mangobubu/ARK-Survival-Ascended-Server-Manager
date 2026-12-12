use crate::models::ASA_DEDICATED_SERVER_APP_ID;
use regex::Regex;
use std::{collections::HashMap, num::NonZeroU32, sync::LazyLock};

// SteamCMD 输出与安装清单都是 KeyValues。只提取指定层级的标量，跳过日志前缀和其他分支。
fn fields_at<'a>(text: &'a str, path: &[&str]) -> Option<HashMap<String, &'a str>> {
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#""(?:\\.|[^"\\])*"|[{}]"#).unwrap());
    let mut tokens = TOKEN.find_iter(text).map(|m| m.as_str());
    let root = format!("\"{}\"", path[0]);
    tokens.find(|token| token.eq_ignore_ascii_case(&root))?;
    if tokens.next()? != "{" {
        return None;
    }
    let mut sections = vec![path[0]];
    let mut fields = HashMap::new();
    while let Some(token) = tokens.next() {
        if token == "}" {
            sections.pop()?;
            if sections.is_empty() {
                return Some(fields);
            }
            continue;
        }
        let key = token.strip_prefix('"')?.strip_suffix('"')?;
        let value = tokens.next()?;
        if value == "{" {
            sections.push(key);
        } else {
            let value = value.strip_prefix('"')?.strip_suffix('"')?.trim();
            if sections == path {
                fields.insert(key.to_ascii_lowercase(), value);
            }
        }
    }
    None
}

pub(super) fn public_build(text: &str) -> Option<NonZeroU32> {
    let fields = fields_at(
        text,
        &[ASA_DEDICATED_SERVER_APP_ID, "depots", "branches", "public"],
    )?;
    fields.get("buildid")?.parse().ok()
}

pub(super) fn app_state(text: &str) -> Option<HashMap<String, &str>> {
    fields_at(text, &["AppState"])
}

pub(super) fn installed_build(text: &str) -> Option<NonZeroU32> {
    let fields = app_state(text)?;
    if fields.get("appid")? != &ASA_DEDICATED_SERVER_APP_ID
        || fields.get("stateflags").is_some_and(|flags| *flags != "4")
    {
        return None;
    }
    fields.get("buildid")?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 只认飞升专服公开分支且不依赖分支顺序() {
        let info = r#"AppID : 2430930, change number : 42127385/42127385
            "2430930" {
                "common" { "name" "ARK: Survival Ascended Dedicated Server" }
                "depots" {
                    "2430931" { "manifests" { "public" { "gid" "8434956305411319099" } } }
                    "branches" {
                        "public_test_realm" { "buildid" "26164521" "description" "try \"{test}\"" }
                        "public" { "timeupdated" "1796962136" "buildid" "27306884" }
                    }
                }
            }
            Unloading Steam API...OK"#;
        assert_eq!(public_build(info), NonZeroU32::new(27306884));
        for invalid in [
            info.replace("2430930", "2399830"),
            info.replace("\"public\"", "\"beta\""),
            info.replace("27306884", "0"),
            info.replace("27306884", "v101.17"),
            info.split_at(info.rfind('}').unwrap()).0.to_string(),
        ] {
            assert_eq!(public_build(&invalid), None);
        }
    }

    #[test]
    fn 不采用目标构建或未完成的安装记录() {
        let acf = r#""AppState" { "appid" "2430930" "StateFlags" "4"
            "TargetBuildID" "123" "buildid" "456" "UserConfig" { "buildid" "789" } }"#;
        assert_eq!(installed_build(acf), NonZeroU32::new(456));
        assert_eq!(
            installed_build(&acf.to_ascii_uppercase()),
            NonZeroU32::new(456)
        );
        for invalid in [
            acf.replace("2430930", "2399830"),
            acf.replace("\"4\"", "\"6\""),
            acf.replace("\"buildid\" \"456\"", ""),
            acf.replace("456", "0"),
            acf.replace("456", "invalid"),
        ] {
            assert_eq!(installed_build(&invalid), None);
        }
    }
}
