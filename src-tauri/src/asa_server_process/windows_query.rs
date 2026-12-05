use crate::{asa_server_api::ApiInstallation, steamcmd_process::open_matching_process};
use std::{
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    path::Path,
};
use windows_sys::Win32::{
    Foundation::{INVALID_HANDLE_VALUE, STILL_ACTIVE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
        Threading::GetExitCodeProcess,
    },
};

pub(super) fn working_set_bytes(handle: RawHandle) -> Option<u64> {
    let mut exit_code = 0;
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    unsafe {
        if GetExitCodeProcess(handle, &mut exit_code) == 0 || exit_code != STILL_ACTIVE as u32 {
            return None;
        }
        (K32GetProcessMemoryInfo(handle, &mut counters, size) != 0)
            .then_some(counters.WorkingSetSize as u64)
    }
}

pub(super) fn find_game_child(parent: u32, executable: &Path) -> Option<(u32, OwnedHandle)> {
    unsafe {
        let raw = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if raw == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = OwnedHandle::from_raw_handle(raw);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut available = Process32FirstW(snapshot.as_raw_handle(), &mut entry);
        while available != 0 {
            let pid = entry.th32ProcessID;
            if entry.th32ParentProcessID == parent
                && let Ok(Some(game)) = open_matching_process(pid, executable)
            {
                return Some((pid, game));
            }
            available = Process32NextW(snapshot.as_raw_handle(), &mut entry);
        }
    }
    None
}

pub(crate) fn recovered_working_set_bytes(pid: u32, server: &Path) -> Option<u64> {
    if let Some(game) = open_matching_process(pid, server).ok()? {
        return working_set_bytes(game.as_raw_handle());
    }
    // 恢复时按正在运行的加载器核对身份，磁盘上的 API 安装方式可能已变化。
    let launcher = ApiInstallation::ExeLoader.executable(server);
    let _loader = open_matching_process(pid, &launcher).ok()??;
    let (_, game) = find_game_child(pid, server)?;
    working_set_bytes(game.as_raw_handle())
}
