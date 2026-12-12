use super::*;
use crate::app_logs::{MAX_LOG_LINES, push_log_line};
use std::time::{Duration, Instant};

fn loaded_runtime(path: &Path) -> AppRuntime {
    let runtime = test_runtime(path);
    runtime
        .persist_change(|data| {
            for i in 0..100 {
                let id = format!("sample-{i}");
                data.instances
                    .push(test_instance(&id, ServerStatus::Running));
                data.configs
                    .insert(id, json!({"fields": vec!["测试"; 256]}).into());
            }
            for _ in 0..MAX_LOG_LINES {
                push_log_line(
                    data,
                    LogSource::Server,
                    Some(ServerLogKind::Console),
                    "sample-1",
                    "info",
                    "SteamCMD progress",
                );
            }
            Ok(())
        })
        .unwrap();
    runtime
}

#[test]
#[ignore = "在临时目录中独立测量状态序列化及并发提交"]
fn 满载快照分段耗时和并发吞吐量() {
    const BATCHES: usize = 16;
    let temp = tempfile::tempdir().unwrap();
    let runtime = loaded_runtime(temp.path());
    let data = runtime.read_state().unwrap();
    let mut clone_time = Duration::ZERO;
    let mut encode_time = Duration::ZERO;
    let mut write_time = Duration::ZERO;
    let mut rename_time = Duration::ZERO;
    let tmp = temp.path().join("bench.tmp");
    let target = temp.path().join("bench.json");
    for _ in 0..BATCHES {
        let start = Instant::now();
        let snapshot = (*data).clone();
        let t1 = Instant::now();
        let buf = serde_json::to_vec(&snapshot).unwrap();
        let t2 = Instant::now();
        fs::write(&tmp, &buf).unwrap();
        let t3 = Instant::now();
        fs::rename(&tmp, &target).unwrap();
        clone_time += t1 - start;
        encode_time += t2 - t1;
        write_time += t3 - t2;
        rename_time += t3.elapsed();
    }
    println!(
        "完整快照 {} 字节，单次平均克隆 {:?}，JSON {:?}，写临时文件 {:?}，替换 {:?}",
        target.metadata().unwrap().len(),
        clone_time / BATCHES as u32,
        encode_time / BATCHES as u32,
        write_time / BATCHES as u32,
        rename_time / BATCHES as u32
    );
    drop(data);
    for threads in [1, 4] {
        let start = Instant::now();
        std::thread::scope(|scope| {
            for i in 0..threads {
                let runtime = runtime.clone();
                scope.spawn(move || {
                    let lines = vec!["SteamCMD progress".to_string(); 64];
                    for _ in 0..BATCHES {
                        runtime
                            .add_console_batch(&format!("sample-{i}"), "info", &lines)
                            .unwrap();
                    }
                });
            }
        });
        let elapsed = start.elapsed();
        println!(
            "{threads} 线程，{} 批，耗时 {:?}，每秒 {:.1} 批",
            threads * BATCHES,
            elapsed,
            (threads * BATCHES) as f64 / elapsed.as_secs_f64()
        );
        let recovered = read_data(temp.path()).unwrap();
        assert_eq!(recovered.logs.len(), MAX_LOG_LINES);
        assert_eq!(
            serde_json::to_value(recovered).unwrap(),
            serde_json::to_value(runtime.read_state().unwrap()).unwrap()
        );
    }
}

#[cfg(windows)]
fn process_memory() -> (usize, usize) {
    use windows_sys::Win32::System::{
        ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut info = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // EX 结构以基础计数器开头，传入完整结构大小才能读取私有提交量。
    let ok =
        unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut info).cast(), info.cb) };
    assert_ne!(ok, 0);
    (info.PrivateUsage / 1024, info.WorkingSetSize / 1024)
}

#[cfg(windows)]
#[test]
#[ignore = "独立运行并使用临时目录，按 ASA_SOAK_ROUNDS 指定轮次，每轮提交四批日志"]
fn 持续写入并检查内存及旧快照释放() {
    let rounds = std::env::var("ASA_SOAK_ROUNDS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(100)
        .clamp(1, 2000);
    let dir = tempfile::tempdir().unwrap();
    let runtime = loaded_runtime(dir.path());
    let started = Instant::now();
    let lines = vec!["模拟 SteamCMD 进度".to_owned(); 64];
    for round in 1..=rounds {
        let previous = Arc::downgrade(&runtime.read_state().unwrap());
        for id in ["sample-0", "sample-1", "sample-2", "sample-3"] {
            runtime.add_console_batch(id, "info", &lines).unwrap();
        }
        assert!(previous.upgrade().is_none(), "旧快照未释放");
        assert_eq!(runtime.read_state().unwrap().logs.len(), MAX_LOG_LINES);
        if round % 10 == 0 || round == 1 || round == rounds {
            let (private, working) = process_memory();
            println!(
                "round={round} elapsed_ms={} private_kib={private} working_kib={working}",
                started.elapsed().as_millis()
            );
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let restored = read_data(dir.path()).unwrap();
    assert_eq!(restored.logs.len(), MAX_LOG_LINES);
    assert_eq!(
        restored.logs.back().unwrap().id,
        runtime.read_state().unwrap().logs.back().unwrap().id
    );
}
