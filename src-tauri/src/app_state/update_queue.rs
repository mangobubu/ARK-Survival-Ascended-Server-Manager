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
    waiting: VecDeque<WaitingUpdate>,
    // 工作目录按槽位复用。导入的旧实例可能指向同一个服务端目录。
    running: BTreeMap<usize, (String, String)>,
}

impl Slots {
    fn dispatch(&mut self) {
        while self.running.len() < self.limit {
            let Some(index) = self.waiting.iter().position(|job| {
                !self
                    .running
                    .values()
                    .any(|(_, path)| path == &job.install_path)
            }) else {
                break;
            };
            let job = self.waiting.remove(index).expect("已找到等待任务");
            let slot = (0..self.limit)
                .find(|slot| !self.running.contains_key(slot))
                .expect("仍有空闲槽位");
            if job.grant.send(slot).is_ok() {
                self.running.insert(slot, (job.id, job.install_path));
            }
        }
    }
}

pub(super) struct UpdateQueue(Mutex<Slots>);

impl UpdateQueue {
    pub(super) fn new(limit: NonZeroU16) -> Self {
        Self(Mutex::new(Slots {
            limit: usize::from(limit.get()),
            waiting: VecDeque::new(),
            running: BTreeMap::new(),
        }))
    }

    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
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
