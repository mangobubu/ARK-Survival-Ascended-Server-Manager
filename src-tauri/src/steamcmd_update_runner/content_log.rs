use crate::{models::ASA_DEDICATED_SERVER_APP_ID, server_log::read_recent_file_text};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub(super) struct ContentLog {
    path: PathBuf,
    start: u64,
}

impl ContentLog {
    pub(super) fn before_launch(executable: &Path) -> Self {
        let path = executable.with_file_name("logs").join("content_log.txt");
        let start = fs::metadata(&path).map_or(0, |file| file.len());
        Self { path, start }
    }

    pub(super) fn explain(&self, error: String) -> String {
        let Ok(metadata) = fs::metadata(&self.path) else {
            return error;
        };
        let len = metadata.len();
        let appended = len.checked_sub(self.start).unwrap_or(len);
        let Ok(text) = read_recent_file_text(&self.path, appended.min(128 * 1024)) else {
            return error;
        };
        match cancellation_reason(&text) {
            Some(reason) => format!(
                "{error}\nSteamCMD 内容日志：{reason}（{}）",
                self.path.display()
            ),
            None => error,
        }
    }
}

fn cancellation_reason(text: &str) -> Option<String> {
    let cancelled = format!("AppID {ASA_DEDICATED_SERVER_APP_ID} update canceled : ");
    let mut lines = text.lines().rev();
    let reason = lines.find_map(|line| line.split_once(&cancelled).map(|(_, reason)| reason))?;
    if reason.contains("manifests") {
        let request = format!(
            "CDepotDownloadMgr::BYldRequestDepotManifest(App: {ASA_DEDICATED_SERVER_APP_ID}, "
        );
        if let Some((manifest, failure)) = lines
            .take_while(|line| !line.contains(&cancelled))
            .filter_map(|line| line.split_once(&request).map(|(_, detail)| detail))
            .filter_map(|detail| detail.split_once("): "))
            .find(|(_, failure)| failure.contains("Failed to get manifest request code"))
        {
            return Some(format!("{reason}。{failure}（{manifest}）"));
        }
    }
    Some(reason.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn 只解释本次_asa_任务的失败原因() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("logs");
        fs::create_dir(&dir).unwrap();
        let path = dir.join("content_log.txt");
        fs::write(
            &path,
            "[old] AppID 2430930 update canceled : Disk write failure\n",
        )
        .unwrap();
        let log = ContentLog::before_launch(&root.path().join("steamcmd.exe"));
        assert_eq!(log.explain("0x6".into()), "0x6");
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(file, "[now] CDepotDownloadMgr::BYldRequestDepotManifest(App: 2430930, Depot: 2430931, Manifest: 8001107087881347183, branch: public): Failed to get manifest request code, 'Access Denied'").unwrap();
        writeln!(
            file,
            "[now] AppID 2430930 update canceled : Failed downloading 1 manifests (No connection)"
        )
        .unwrap();
        writeln!(file, "[now] AppID 1007 update canceled : other app").unwrap();
        let detail = log.explain("0x6".into());
        assert!(detail.contains("8001107087881347183") && detail.contains("Access Denied"));
        assert!(!detail.contains("Disk write failure") && !detail.contains("other app"));
        writeln!(
            file,
            "[now] AppID 2430930 update canceled : insufficient disk space"
        )
        .unwrap();
        let detail = log.explain("0x6".into());
        assert!(detail.contains("insufficient disk space") && !detail.contains("Access Denied"));
    }
}
