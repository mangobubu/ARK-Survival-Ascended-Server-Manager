use super::TrackedServerProcess;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    time::{Duration, Instant, SystemTime},
};
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, IsWindowVisible, MSG,
            PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE, ShowWindow, WNDCLASSW,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP, WS_VISIBLE,
        },
    },
    core::{PCWSTR, w},
};

struct TestWindow(HWND);

impl TestWindow {
    fn game_console() -> Self {
        let class = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: unsafe { GetModuleHandleW(null()) },
            lpszClassName: w!("FConsoleWindow"),
            ..Default::default()
        };
        assert_ne!(unsafe { RegisterClassW(&class) }, 0);
        Self::new(class.lpszClassName)
    }

    fn new(class: PCWSTR) -> Self {
        let handle = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                null(),
                WS_POPUP | WS_VISIBLE,
                -32000,
                -32000,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        assert!(
            !handle.is_null(),
            "创建测试窗口失败：{}",
            std::io::Error::last_os_error()
        );
        Self(handle)
    }

    fn visible(&self) -> bool {
        // ShowWindowAsync 由窗口所属线程的消息队列处理。
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            IsWindowVisible(self.0) != 0
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.0) };
    }
}

#[test]
fn monitor_hides_reshown_console_only_for_recovered_game() {
    let pid = std::process::id();
    let mut game = TrackedServerProcess::recover(pid, &std::env::current_exe().unwrap(), None)
        .unwrap()
        .unwrap();
    assert!(game.poll_supervised().unwrap().is_none());
    let console = TestWindow::game_console();
    let other_window = TestWindow::new(w!("STATIC"));

    assert!(console.visible());
    assert!(game.poll_supervised().unwrap().is_none());
    assert!(!console.visible(), "监控应隐藏延迟创建的控制台");
    assert!(other_window.visible(), "同一 PID 的其他窗口应保持可见");

    unsafe { ShowWindow(console.0, SW_SHOWNOACTIVATE) };
    assert!(console.visible());
    assert!(game.poll_supervised().unwrap().is_none());
    assert!(!console.visible(), "监控应再次隐藏重新显示的控制台");
    assert!(other_window.visible());
}

const FIXTURE: &str = "asa_server_process::console_tests::late_console_fixture";
const STAGE: &str = "ASA_MANAGER_TEST_CONSOLE_STAGE";

fn fixture_command(stage: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", FIXTURE, "--nocapture"])
        .env(STAGE, stage)
        .creation_flags(super::CREATE_NO_WINDOW);
    command
}

#[test]
fn late_console_fixture() {
    match std::env::var(STAGE).as_deref() {
        Ok("loader") => {
            let loader_window = TestWindow::game_console();
            assert!(fixture_command("game").status().unwrap().success());
            assert!(loader_window.visible(), "其他 PID 的同类窗口应保持可见");
        }
        Ok("game") => {
            // 窗口在旧的五秒启动检查结束后才创建。
            std::thread::sleep(Duration::from_secs(6));
            let console = TestWindow::game_console();
            let timeout = Instant::now() + Duration::from_secs(8);
            while console.visible() {
                assert!(Instant::now() < timeout, "加载器下的游戏窗口仍然可见");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn monitor_hides_delayed_console_in_loader_child() {
    let executable = std::env::current_exe().unwrap();
    let mut command = tokio::process::Command::from(fixture_command("loader"));
    command.stdout(Stdio::null()).kill_on_drop(true);
    super::configure_asa_server_hidden_process(&mut command);
    let child = super::spawn_asa_server(&mut command).unwrap();
    let mut process =
        TrackedServerProcess::attach(child, Some(&executable), SystemTime::now()).await;
    let exit = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(exit) = process.poll_supervised().unwrap() {
                break exit;
            }
            tokio::time::sleep(crate::server_log_reader::SERVER_LOG_POLL_INTERVAL).await;
        }
    })
    .await
    .unwrap();
    assert!(exit.success(), "模拟游戏确认窗口已隐藏后应正常退出");
}
