use std::{io, path::Path, process::ExitStatus};
use tokio::process::Child;

pub(crate) struct TrackedServerProcess {
    pub(crate) child: Child,
    #[cfg(windows)]
    loader_game: Option<loader::GameProcess>,
}

impl TrackedServerProcess {
    pub(crate) async fn attach(child: Child, game_behind_loader: Option<&Path>) -> Self {
        #[cfg(windows)]
        let mut child = child;
        #[cfg(windows)]
        let loader_game = if let Some((game, parent)) = game_behind_loader.zip(child.id()) {
            let mut game = loader::GameProcess::new(parent, game);
            // 先取得游戏进程句柄，避免正常的数秒一次状态轮询漏掉启动阶段的崩溃。
            for _ in 0..20 {
                if game.observe() || child.try_wait().ok().flatten().is_some() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            Some(game)
        } else {
            None
        };
        #[cfg(not(windows))]
        let _ = game_behind_loader;
        Self {
            child,
            #[cfg(windows)]
            loader_game,
        }
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        #[cfg(windows)]
        if let Some(game) = &mut self.loader_game {
            game.observe();
        }
        let status = self.child.try_wait()?;
        // 官方加载器等待游戏退出后返回 0，崩溃重启需要游戏自己的退出码。
        #[cfg(windows)]
        if status.is_some_and(|exit| exit.success())
            && let Some(exit) = self
                .loader_game
                .as_ref()
                .and_then(loader::GameProcess::exit_status)
        {
            return Ok(Some(exit));
        }
        Ok(status)
    }
}

#[cfg(windows)]
mod loader {
    use crate::{
        asa_server_process::hide_asa_server_windows_after_spawn,
        steamcmd_process::process_matches_executable,
    };
    use std::{
        mem::size_of,
        os::windows::{
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
            process::ExitStatusExt,
        },
        path::{Path, PathBuf},
        process::ExitStatus,
    };
    use windows_sys::Win32::{
        Foundation::INVALID_HANDLE_VALUE,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };

    pub(super) struct GameProcess {
        parent: u32,
        executable: PathBuf,
        handle: Option<OwnedHandle>,
    }

    impl GameProcess {
        pub(super) fn new(parent: u32, executable: &Path) -> Self {
            Self {
                parent,
                executable: executable.to_owned(),
                handle: None,
            }
        }

        pub(super) fn observe(&mut self) -> bool {
            if self.handle.is_some() {
                return true;
            }
            unsafe {
                let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
                if raw == INVALID_HANDLE_VALUE {
                    return false;
                }
                let snapshot = OwnedHandle::from_raw_handle(raw);
                let mut entry = PROCESSENTRY32W {
                    dwSize: size_of::<PROCESSENTRY32W>() as u32,
                    ..Default::default()
                };
                let mut available = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
                while available != 0 {
                    let pid = entry.th32ProcessID;
                    if entry.th32ParentProcessID == self.parent
                        && process_matches_executable(pid, &self.executable).unwrap_or(false)
                    {
                        let raw = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                        if !raw.is_null() {
                            self.handle = Some(OwnedHandle::from_raw_handle(raw));
                            hide_asa_server_windows_after_spawn(pid);
                        }
                        break;
                    }
                    available = Process32NextW(snapshot.as_raw_handle(), &mut entry);
                }
            }
            self.handle.is_some()
        }

        pub(super) fn exit_status(&self) -> Option<ExitStatus> {
            let handle = self.handle.as_ref()?;
            let mut code = 0;
            (unsafe { GetExitCodeProcess(handle.as_raw_handle(), &mut code) } != 0)
                .then(|| ExitStatus::from_raw(code))
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::{process::Stdio, time::Duration};
    use tokio::{
        process::Command,
        time::{sleep, timeout},
    };

    const FIXTURE: &str = "asa_server_process::tracked::tests::loader_fixture";
    const STAGE: &str = "ASA_MANAGER_TEST_LOADER_STAGE";

    #[test]
    fn loader_fixture() {
        match std::env::var(STAGE).as_deref() {
            Ok("loader") => {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", FIXTURE])
                    .env(STAGE, "game")
                    .status()
                    .unwrap();
                assert_eq!(status.code(), Some(27));
            }
            Ok("game") => {
                std::thread::sleep(Duration::from_millis(600));
                std::process::exit(27);
            }
            _ => {}
        }
    }

    #[tokio::test]
    async fn reports_game_crash_when_loader_exits_successfully() {
        let game = std::env::current_exe().unwrap();
        let child = Command::new(&game)
            .args(["--exact", FIXTURE])
            .env(STAGE, "loader")
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut process = TrackedServerProcess::attach(child, Some(&game)).await;
        let status = timeout(Duration::from_secs(10), async {
            loop {
                if let Some(status) = process.try_wait().unwrap() {
                    break status;
                }
                sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(status.code(), Some(27));
        assert!(process.child.try_wait().unwrap().unwrap().success());
    }
}
