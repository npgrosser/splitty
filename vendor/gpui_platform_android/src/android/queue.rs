//! A small priority queue. gpui 0.3.0 exports its own only on Linux,
//! Windows and the web. Items of one priority keep their order.

use std::{collections::VecDeque, sync::Arc};

use gpui::Priority;
use parking_lot::{Condvar, Mutex};

struct Shared<T> {
    queues: Mutex<[VecDeque<T>; 3]>,
    available: Condvar,
}

pub(super) struct PriorityQueueSender<T>(Arc<Shared<T>>);
pub(super) struct PriorityQueueReceiver<T>(Arc<Shared<T>>);

impl<T> Clone for PriorityQueueReceiver<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PriorityQueueReceiver<T> {
    pub(super) fn new() -> (PriorityQueueSender<T>, Self) {
        let shared = Arc::new(Shared {
            queues: Mutex::new(Default::default()),
            available: Condvar::new(),
        });
        (PriorityQueueSender(shared.clone()), Self(shared))
    }

    pub(super) fn try_pop(&mut self) -> Option<T> {
        self.0
            .queues
            .lock()
            .iter_mut()
            .find_map(VecDeque::pop_front)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.queues.lock().iter().all(VecDeque::is_empty)
    }

    /// Waits for the next item. The queue lives as long as the process.
    pub(super) fn pop(&self) -> T {
        let mut queues = self.0.queues.lock();
        loop {
            if let Some(item) = queues.iter_mut().find_map(VecDeque::pop_front) {
                return item;
            }
            self.0.available.wait(&mut queues);
        }
    }
}

impl<T> PriorityQueueSender<T> {
    pub(super) fn send(&self, priority: Priority, item: T) {
        let level = match priority {
            Priority::RealtimeAudio | Priority::High => 0,
            Priority::Medium => 1,
            Priority::Low => 2,
        };
        self.0.queues.lock()[level].push_back(item);
        self.0.available.notify_one();
    }
}
