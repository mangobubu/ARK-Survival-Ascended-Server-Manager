use super::*;
use std::time::{Duration, Instant};

#[test]
fn 写入期间可读取上次快照且失败不会覆盖已保存数据() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    runtime
        .upsert_instance(test_instance("one", ServerStatus::Stopped))
        .unwrap();
    let old = runtime.read_state().unwrap();
    let (entered, waiting) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let target = runtime.clone();
        let writer = scope.spawn(move || {
            target.persist_change(|data| {
                data.instances[0].players = 12;
                entered.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(5)).unwrap();
                Ok(())
            })
        });
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(Arc::ptr_eq(&old, &runtime.read_state().unwrap()));
        release.send(()).unwrap();
        writer.join().unwrap().unwrap();
    });
    assert_eq!(old.instances[0].players, 3);
    assert_eq!(runtime.get_instance("one").unwrap().players, 12);
    fs::create_dir(dir.path().join("manager-state.json.tmp")).unwrap();
    assert!(runtime.update_instance_players("one", 20).is_err());
    assert_eq!(runtime.get_instance("one").unwrap().players, 12);
    assert_eq!(read_data(dir.path()).unwrap().instances[0].players, 12);
}

#[test]
fn 并行写入互不覆盖且日志沿用未修改的配置() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    runtime
        .persist_change(|data| {
            data.configs
                .insert("one".into(), json!({"test": true}).into());
            Ok(())
        })
        .unwrap();
    let old = runtime.read_state().unwrap();
    std::thread::scope(|scope| {
        for i in 0..4 {
            let target = runtime.clone();
            scope.spawn(move || {
                let lines = target
                    .add_console_batch(&format!("server-{i}"), "info", &["a".into(), "b".into()])
                    .unwrap();
                assert_eq!(lines.len(), 2);
                assert!(
                    lines
                        .iter()
                        .all(|line| line.instance == format!("server-{i}"))
                );
                assert_eq!(
                    [lines[0].message.as_str(), lines[1].message.as_str()],
                    ["a", "b"]
                );
            });
        }
    });
    let latest = runtime.read_state().unwrap();
    assert!(Arc::ptr_eq(&old.configs["one"], &latest.configs["one"]));
    assert!(old.logs.is_empty());
    assert_eq!(latest.logs.len(), 8);
    assert!(
        latest
            .logs
            .iter()
            .zip(latest.logs.iter().skip(1))
            .all(|(a, b)| a.id < b.id)
    );
    assert_eq!(read_data(dir.path()).unwrap().logs.len(), 8);
}

#[test]
fn 合并的日志批次失败时所有等待者均得到错误且下次可重试() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    let blocker = dir.path().join("manager-state.json.tmp");
    fs::create_dir(&blocker).unwrap();
    std::thread::scope(|scope| {
        let guard = runtime.lock_writer().unwrap();
        let workers: Vec<_> = (0..4)
            .map(|i| {
                let runtime = runtime.clone();
                scope.spawn(move || {
                    runtime.add_console_batch(&i.to_string(), "info", &["失败".into()])
                })
            })
            .collect();
        let start = Instant::now();
        while runtime.pending_console.lock().unwrap().len() != 4 {
            assert!(start.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        drop(guard);
        for worker in workers {
            assert!(worker.join().unwrap().unwrap_err().contains("临时状态文件"));
        }
    });
    assert!(runtime.pending_console.lock().unwrap().is_empty());
    assert!(runtime.read_state().unwrap().logs.is_empty());
    fs::remove_dir(blocker).unwrap();
    runtime
        .add_console_batch("one", "info", &["成功".into()])
        .unwrap();
    assert_eq!(read_data(dir.path()).unwrap().logs[0].message, "成功");
}

#[test]
#[ignore = "使用临时目录和四个并行日志写入线程测量读取等待时间"]
fn 并发日志写入期间的状态读取延迟() {
    let dir = tempfile::tempdir().unwrap();
    let runtime = test_runtime(dir.path());
    runtime
        .persist_change(|data| {
            for i in 0..100 {
                let id = format!("sample-{i}");
                data.instances
                    .push(test_instance(&id, ServerStatus::Running));
                data.configs
                    .insert(id, json!({"fields": vec!["测试"; 256]}).into());
            }
            Ok(())
        })
        .unwrap();
    let start = Instant::now();
    let mut times = Vec::new();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let probe = scope.spawn(|| {
            let mut blocked = 0;
            let mut samples = 0;
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                if runtime.data.try_lock().is_err() {
                    blocked += 1;
                }
                samples += 1;
                std::thread::sleep(Duration::from_micros(100));
            }
            (blocked, samples)
        });
        let writers: Vec<_> = (0..4)
            .map(|i| {
                let runtime = runtime.clone();
                scope.spawn(move || {
                    let lines = vec!["SteamCMD progress".to_string(); 64];
                    for _ in 0..12 {
                        runtime
                            .add_console_batch(&format!("sample-{i}"), "info", &lines)
                            .unwrap();
                        std::thread::sleep(Duration::from_millis(1));
                    }
                })
            })
            .collect();
        loop {
            let t = Instant::now();
            assert_eq!(runtime.list_instances().unwrap().len(), 100);
            times.push(t.elapsed());
            if writers.iter().all(|thread| thread.is_finished()) {
                break;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let (blocked, samples) = probe.join().unwrap();
        times.sort();
        println!(
            "写入总时长 {:?}，状态锁忙碌采样 {blocked}/{samples}，读取 {} 次，P95 {:?}，最长 {:?}",
            start.elapsed(),
            times.len(),
            times[times.len() * 95 / 100],
            times.last().unwrap()
        );
    });
    assert_eq!(
        read_data(dir.path()).unwrap().logs.len(),
        crate::app_logs::MAX_LOG_LINES
    );
}
