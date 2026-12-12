use super::*;
use std::num::NonZeroU16;
use tokio::sync::oneshot::error::TryRecvError;

#[test]
fn 查询公开构建独占主客户端且退出时唤醒队列() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let query = runtime.try_steam_query().unwrap();
    assert!(runtime.try_steam_query().is_none());
    let first = runtime.begin_update("a").unwrap();
    let mut a = first.request_slot("A");
    assert_eq!(a.try_recv(), Err(TryRecvError::Empty));
    runtime.update_queue.set_limit(NonZeroU16::new(2).unwrap());
    assert_eq!(a.try_recv(), Ok(1));
    let second = runtime.begin_update("b").unwrap();
    let mut b = second.request_slot("B");
    assert_eq!(b.try_recv(), Err(TryRecvError::Empty));
    drop(query);
    assert_eq!(b.try_recv(), Ok(0));
    assert!(runtime.try_steam_query().is_none());
    drop(second);
    assert!(runtime.try_steam_query().is_some());
}

#[test]
fn 自动和手动任务共享名额且调低上限不打断在途任务() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    let set_limit = |limit| {
        let mut settings = runtime.settings().unwrap();
        settings.max_concurrent_updates = NonZeroU16::new(limit).unwrap();
        runtime.save_settings(settings).unwrap();
    };
    let submit = |id, path| {
        let guard = runtime.begin_update(id).unwrap();
        let grant = guard.request_slot(path);
        (guard, grant)
    };
    let (first, mut a) = submit("first", "A");
    let (second, mut b) = submit("second", "B");
    let (_third, mut c) = submit("third", "C");
    assert_eq!(a.try_recv(), Ok(0));
    assert_eq!(b.try_recv(), Err(TryRecvError::Empty));
    assert!(runtime.begin_update("second").is_err());
    set_limit(2);
    assert_eq!(b.try_recv(), Ok(1));
    assert_eq!(c.try_recv(), Err(TryRecvError::Empty));
    set_limit(1);
    drop(first);
    assert_eq!(c.try_recv(), Err(TryRecvError::Empty));
    drop(second);
    assert_eq!(c.try_recv(), Ok(0));
}

#[test]
fn 相同安装目录互斥且可立即取消排队任务() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = test_runtime(temp.path());
    runtime.update_queue.set_limit(NonZeroU16::new(2).unwrap());
    let active = runtime.begin_update("a").unwrap();
    assert_eq!(active.request_slot("same").try_recv(), Ok(0));
    let waiting = runtime.begin_update("b").unwrap();
    let mut blocked = waiting.request_slot("same");
    let other = runtime.begin_update("c").unwrap();
    assert_eq!(other.request_slot("other").try_recv(), Ok(1));
    let next = runtime.begin_update("d").unwrap();
    let mut next_slot = next.request_slot("next");
    assert_eq!(blocked.try_recv(), Err(TryRecvError::Empty));
    assert!(runtime.cancel_update("b").unwrap());
    assert_eq!(blocked.try_recv(), Err(TryRecvError::Closed));
    drop(waiting);
    assert!(!runtime.is_update_running("b").unwrap());
    assert!(runtime.begin_lifecycle_operation("b").is_ok());
    drop(active);
    assert_eq!(next_slot.try_recv(), Ok(0));
    assert!(
        !other
            .cancel_token()
            .load(std::sync::atomic::Ordering::SeqCst)
    );
}

#[test]
fn 恢复排队状态并兼容旧版并发设置() {
    let mut data = ManagerData::default();
    data.instances
        .push(test_instance("queued", ServerStatus::Queued));
    assert!(recover_stale_update_statuses(&mut data));
    assert_eq!(data.instances[0].status, ServerStatus::Stopped);
    let mut old = serde_json::to_value(GlobalSettings::default()).unwrap();
    old.as_object_mut().unwrap().remove("maxConcurrentUpdates");
    assert_eq!(
        serde_json::from_value::<GlobalSettings>(old.clone())
            .unwrap()
            .max_concurrent_updates
            .get(),
        1
    );
    old["maxConcurrentUpdates"] = json!(0);
    assert!(serde_json::from_value::<GlobalSettings>(old).is_err());
}

#[test]
fn 保存失败不放行等待者且重启沿用已保存上限() {
    let temp = tempfile::tempdir().unwrap();
    let runtime = AppRuntime::load_directory(temp.path().to_owned()).unwrap();
    let first = runtime.begin_update("a").unwrap();
    assert_eq!(first.request_slot("a").try_recv(), Ok(0));
    let second = runtime.begin_update("b").unwrap();
    let mut grant = second.request_slot("b");
    let mut settings = runtime.settings().unwrap();
    settings.max_concurrent_updates = NonZeroU16::new(2).unwrap();

    let blocked = temp.path().join("config.toml.tmp");
    fs::create_dir(&blocked).unwrap();
    assert!(runtime.save_settings(settings.clone()).is_err());
    assert_eq!(grant.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(runtime.settings().unwrap().max_concurrent_updates.get(), 1);
    fs::remove_dir(blocked).unwrap();
    runtime.save_settings(settings).unwrap();
    assert_eq!(grant.try_recv(), Ok(1));
    drop((first, second, runtime));

    let runtime = AppRuntime::load_directory(temp.path().to_owned()).unwrap();
    let first = runtime.begin_update("c").unwrap();
    let second = runtime.begin_update("d").unwrap();
    assert_eq!(first.request_slot("c").try_recv(), Ok(0));
    assert_eq!(second.request_slot("d").try_recv(), Ok(1));
}
