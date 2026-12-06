#[cfg(windows)]
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, OwnedHandle};
use std::{io, path::Path, process::ExitStatus, time::SystemTime};
use tokio::process::Child;

pub(crate) enum ProcessHandle {
    Spawned(Box<Child>),
    #[cfg(windows)]
    Recovered {
        pid: u32,
        handle: OwnedHandle,
    },
}

impl ProcessHandle {
    pub(crate) fn id(&self) -> Option<u32> {
        match self {
            Self::Spawned(child) => child.id(),
            #[cfg(windows)]
            Self::Recovered { pid, .. } => Some(*pid),
        }
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        match self {
            Self::Spawned(child) => child.try_wait(),
            #[cfg(windows)]
            Self::Recovered { handle, .. } => {
                super::windows_query::exit_status(handle.as_raw_handle())
            }
        }
    }
}

pub(crate) struct TrackedServerProcess {
    pub(crate) handle: ProcessHandle,
    pub(crate) started_at: SystemTime,
    #[cfg(windows)]
    loader_game: Option<loader::GameProcess>,
}

impl TrackedServerProcess {
    pub(crate) fn creation_time(child: &Child) -> io::Result<SystemTime> {
        #[cfg(windows)]
        {
            super::windows_query::creation_time(
                child
                    .raw_handle()
                    .ok_or_else(|| io::Error::other("服务端进程句柄不可用"))?,
            )
        }
        #[cfg(not(windows))]
        {
            let _ = child;
            Ok(SystemTime::now())
        }
    }

    #[cfg(windows)]
    pub(crate) fn find_pending(
        server: &Path,
        since: Option<SystemTime>,
    ) -> Result<Option<Self>, String> {
        let launcher = crate::asa_server_api::ApiInstallation::ExeLoader.executable(server);
        let entries = super::windows_query::candidate_pids(&[server, &launcher])
            .map_err(|e| e.to_string())?;
        let mut candidates = Vec::new();
        for (pid, parent) in entries {
            if let Some(mut process) = Self::recover(pid, server, None)?
                && since.is_none_or(|time| process.started_at >= time)
                && process.try_wait().map_err(|e| e.to_string())?.is_none()
            {
                candidates.push((pid, parent, process));
            }
        }
        let loaders: Vec<_> = candidates
            .iter()
            .filter(|(_, _, p)| p.loader_game.is_some())
            .map(|(pid, _, _)| *pid)
            .collect();
        candidates.retain(|(_, parent, _)| !loaders.contains(parent));
        if candidates.len() > 1 {
            return Err("同一安装目录存在多个独立服务端进程，无法唯一识别实例".into());
        }
        Ok(candidates.pop().map(|(_, _, p)| p))
    }

    #[cfg(windows)]
    pub(crate) fn recover(
        pid: u32,
        server: &Path,
        expected_start: Option<SystemTime>,
    ) -> Result<Option<Self>, String> {
        use crate::{asa_server_api::ApiInstallation, steamcmd_process::open_matching_process};
        let (handle, mut loader_game) = if let Some(game) = open_matching_process(pid, server)? {
            (game, None)
        } else {
            let launcher = ApiInstallation::ExeLoader.executable(server);
            let Some(handle) = open_matching_process(pid, &launcher)? else {
                return Ok(None);
            };
            (handle, Some(loader::GameProcess::new(pid, server)))
        };
        let started_at = super::windows_query::creation_time(handle.as_raw_handle())
            .map_err(|error| format!("读取 PID {pid} 创建时间失败：{error}"))?;
        if expected_start.is_some_and(|expected| expected != started_at) {
            return Ok(None);
        }
        if let Some(game) = &mut loader_game {
            game.observe();
        }
        Ok(Some(Self {
            handle: ProcessHandle::Recovered { pid, handle },
            started_at,
            loader_game,
        }))
    }

    #[cfg(windows)]
    fn game_handle(&self) -> Option<BorrowedHandle<'_>> {
        match &self.loader_game {
            Some(game) => game.handle.as_ref().map(AsHandle::as_handle),
            None => match &self.handle {
                ProcessHandle::Spawned(child) => {
                    Some(unsafe { BorrowedHandle::borrow_raw(child.raw_handle()?) })
                }
                ProcessHandle::Recovered { handle, .. } => Some(handle.as_handle()),
            },
        }
    }

    #[cfg(windows)]
    pub(crate) fn working_set_bytes(&self) -> Option<u64> {
        super::windows_query::working_set_bytes(self.game_handle()?.as_raw_handle())
    }

    pub(crate) async fn attach(
        child: Child,
        game_behind_loader: Option<&Path>,
        started_at: SystemTime,
    ) -> Self {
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
            handle: ProcessHandle::Spawned(Box::new(child)),
            started_at,
            #[cfg(windows)]
            loader_game,
        }
    }

    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        #[cfg(windows)]
        if let Some(game) = &mut self.loader_game {
            game.observe();
        }
        let status = self.handle.try_wait()?;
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

    /// 实例监控每轮检查退出状态，并补隐藏游戏运行期间显示的控制台。
    pub(crate) fn poll_supervised(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.try_wait()?;
        #[cfg(windows)]
        if status.is_none()
            && let Some(handle) = self.game_handle()
        {
            super::hide_game_console(handle);
        }
        Ok(status)
    }
}

#[cfg(windows)]
mod loader {
    use crate::asa_server_process::{
        hide_native_console_after_spawn, windows_query::find_game_child,
    };
    use std::{
        os::windows::{
            io::{AsHandle, AsRawHandle, OwnedHandle},
            process::ExitStatusExt,
        },
        path::{Path, PathBuf},
        process::ExitStatus,
    };
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;

    pub(super) struct GameProcess {
        parent: u32,
        executable: PathBuf,
        pub(super) handle: Option<OwnedHandle>,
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
            if self.handle.is_none()
                && let Some(game) = find_game_child(self.parent, &self.executable)
            {
                hide_native_console_after_spawn(game.as_handle());
                self.handle = Some(game);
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
        let mut process = TrackedServerProcess::attach(child, Some(&game), SystemTime::now()).await;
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
        assert!(process.handle.try_wait().unwrap().unwrap().success());
    }
}
