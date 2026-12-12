use std::{
    collections::{BTreeMap, VecDeque},
    num::NonZeroU16,
    sync::{Mutex, MutexGuard},
};
use tokio::sync::oneshot;

struct WaitingUpdate {
    id: String,
    install_path: String,
    grant: oneshot::Sender<usize>,
}

struct Slots {
    limit: usize,
    checking_build: bool,
    waiting: VecDeque<WaitingUpdate>,
    // 工作目录按槽位复用。导入的旧实例可能指向同一个服务端目录。
    running: BTreeMap<usize, (String, String)>,
}

impl Slots {
    fn dispatch(&mut self) {
        let first_slot = usize::from(self.checking_build);
        while self.running.len() + first_slot < self.limit {
            let Some(index) = self.waiting.iter().position(|job| {
                !self
                    .running
                    .values()
                    .any(|(_, path)| path == &job.install_path)
            }) else {
                break;
            };
            let job = self.waiting.remove(index).expect("已找到等待任务");
            let slot = (first_slot..self.limit)
                .find(|slot| !self.running.contains_key(slot))
                .expect("仍有空闲槽位");
            if job.grant.send(slot).is_ok() {
                self.running.insert(slot, (job.id, job.install_path));
            }
        }
    }
}

pub(super) struct UpdateQueue(Mutex<Slots>);

pub(crate) struct SteamQueryGuard<'a>(&'a UpdateQueue);

impl Drop for SteamQueryGuard<'_> {
    fn drop(&mut self) {
        let mut slots = self.0.slots();
        slots.checking_build = false;
        slots.dispatch();
    }
}

impl UpdateQueue {
    pub(super) fn new(limit: NonZeroU16) -> Self {
        Self(Mutex::new(Slots {
            limit: usize::from(limit.get()),
            checking_build: false,
            waiting: VecDeque::new(),
            running: BTreeMap::new(),
        }))
    }

    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    // 主客户端的 appcache、日志等由同一进程独占。查询不抢占正在运行的安装任务。
    pub(super) fn try_query(&self) -> Option<SteamQueryGuard<'_>> {
        let mut slots = self.slots();
        if slots.checking_build || slots.running.contains_key(&0) {
            return None;
        }
        slots.checking_build = true;
        Some(SteamQueryGuard(self))
    }

    pub(super) fn set_limit(&self, limit: NonZeroU16) {
        let mut slots = self.slots();
        slots.limit = usize::from(limit.get());
        slots.dispatch();
    }

    pub(super) fn enqueue(&self, id: &str, install_path: String) -> oneshot::Receiver<usize> {
        let (grant, receiver) = oneshot::channel();
        let mut slots = self.slots();
        slots.waiting.push_back(WaitingUpdate {
            id: id.into(),
            install_path,
            grant,
        });
        slots.dispatch();
        receiver
    }

    pub(super) fn cancel_waiting(&self, id: &str) {
        self.slots().waiting.retain(|job| job.id != id);
    }

    pub(super) fn finish(&self, id: &str) {
        let mut slots = self.slots();
        slots.waiting.retain(|job| job.id != id);
        slots.running.retain(|_, (running_id, _)| running_id != id);
        slots.dispatch();
    }
}
