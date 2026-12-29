//! Ordered nonblocking queues, bounded both by item count and shared byte
//! leases. Saturation closes only this connection; producers never wait for a
//! slow consumer or spawn a task to hide its backlog. Output that comes faster
//! than a consumer takes it avoids that: its producer waits for `room` or
//! leaves out what an `offer` refuses.
use crate::budget::{Charged, ConnectionBudget, Underway, ROOM_ITEMS};
use std::{io, sync::Arc, time::Duration};
use tokio::sync::{mpsc, watch};

pub const QUEUE_ITEMS: usize = 1024;
/// The rest of every queue stays free for what cannot wait for room.
const _: () = assert!(ROOM_ITEMS == QUEUE_ITEMS / 2);
/// Longer than any process runs, and short enough to add to the time of day.
const FOREVER: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

#[derive(Clone, Debug)]
pub struct Context {
    pub budget: ConnectionBudget,
    closed: watch::Sender<bool>,
    parent: Option<Arc<Context>>,
    is_local: bool,
    is_watched: bool,
    silent: watch::Sender<bool>,
    underway: Arc<Underway>,
}
impl Default for Context {
    fn default() -> Self {
        Self::new(ConnectionBudget::default())
    }
}
impl Context {
    pub fn new(budget: ConnectionBudget) -> Self {
        Self {
            budget,
            closed: watch::channel(false).0,
            parent: None,
            is_local: false,
            is_watched: false,
            silent: watch::channel(false).0,
            underway: Arc::default(),
        }
    }
    /// For a link between two processes of one machine. It cannot die
    /// unnoticed: where one end goes, the system closes it for the other. An
    /// end that is silent stands still, for example while the machine is out of
    /// memory, and goes on later. So the link has no deadline for an answer.
    pub fn local(self) -> Self {
        Self {
            is_local: true,
            ..self
        }
    }
    /// For a connection whose user is told when the other end is silent. The
    /// link asks it more often for that.
    pub fn watched(self) -> Self {
        Self {
            is_watched: true,
            ..self
        }
    }
    pub fn is_watched(&self) -> bool {
        self.is_watched
    }
    /// Whether the other end is silent, as far as anybody watches it.
    pub fn is_silent(&self) -> bool {
        *self.silent.borrow()
    }
    /// Changes with `is_silent`.
    pub fn silence(&self) -> watch::Receiver<bool> {
        self.silent.subscribe()
    }
    pub(crate) fn set_silent(&self, silent: bool) {
        self.silent
            .send_if_modified(|old| std::mem::replace(old, silent) != silent);
    }
    /// How long the other end has for something it must do within `limit` on a
    /// link that can die unnoticed.
    pub fn patience(&self, limit: Duration) -> Duration {
        if self.is_local {
            FOREVER
        } else {
            limit
        }
    }
    /// A backend hop has independent failure state, with the owner's byte
    /// budget and synchronous rejection of work after owner revocation. It is
    /// not `local`, since it can lead to another machine. Its
    /// owner must also forward the parent's close notification to `close` so
    /// already blocked IO wakes; closing this hop never closes the parent.
    pub fn child(&self) -> Self {
        Self {
            budget: self.budget.clone(),
            closed: watch::channel(false).0,
            parent: Some(Arc::new(self.clone())),
            is_local: false,
            is_watched: false,
            silent: watch::channel(false).0,
            underway: Arc::default(),
        }
    }
    pub fn close(&self) {
        self.closed.send_replace(true);
    }
    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
            || self
                .parent
                .as_ref()
                .is_some_and(|parent| parent.is_closed())
    }
    pub fn closing(&self) -> watch::Receiver<bool> {
        self.closed.subscribe()
    }
    pub fn channel<T>(&self, capacity: usize) -> (Sender<T>, Receiver<T>) {
        let (tx, rx) = mpsc::channel(capacity);
        (
            Sender {
                tx,
                context: self.clone(),
                outbound: false,
            },
            Receiver {
                rx,
                context: self.clone(),
            },
        )
    }
    /// A queue on the way to the other end. What it takes fills the `room` of
    /// this connection until its lease is released, usually by the receipt.
    pub fn outbound<T>(&self, capacity: usize) -> (Sender<T>, Receiver<T>) {
        let (mut sender, receiver) = self.channel(capacity);
        sender.outbound = true;
        (sender, receiver)
    }
    /// Resolves once output has room on the way to the other end, or the
    /// connection has closed. It reserves nothing: several producers may each
    /// send one more frame.
    pub async fn room(&self) {
        let mut closing = self.closing();
        loop {
            let arrived = self.underway.arrived.notified();
            tokio::pin!(arrived);
            // Registered before the check, so that no receipt is missed.
            arrived.as_mut().enable();
            if self.is_closed() || self.underway.has_room() {
                return;
            }
            tokio::select! { biased;
                _ = closing.wait_for(|closed| *closed) => return,
                _ = arrived => {}
            }
        }
    }
}

/// What became of something that may be left out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Offer {
    Taken,
    /// Left out. The queue stays open.
    Full,
    /// Nobody takes from this queue any more.
    Gone,
}

pub struct Sender<T> {
    tx: mpsc::Sender<Charged<T>>,
    context: Context,
    outbound: bool,
}
impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            tx: self.tx.clone(),
            context: self.context.clone(),
            outbound: self.outbound,
        }
    }
}
impl<T> Sender<T> {
    pub fn send(&self, bytes: usize, control: bool, make: impl FnOnce() -> T) -> io::Result<()> {
        self.try_build(bytes, control, || Ok(make()))
    }
    pub fn try_build(
        &self,
        bytes: usize,
        control: bool,
        make: impl FnOnce() -> io::Result<T>,
    ) -> io::Result<()> {
        if self.context.is_closed() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "connection closed",
            ));
        }
        let slot = self.tx.try_reserve().map_err(|error| {
            if matches!(error, mpsc::error::TrySendError::Full(_)) {
                self.context.close();
                io::Error::new(io::ErrorKind::WouldBlock, "connection queue exhausted")
            } else {
                // A normal detach drops one PTY subscription. Its next producer
                // send must forget that subscriber, not close the whole client.
                io::Error::new(io::ErrorKind::BrokenPipe, "receiver detached")
            }
        })?;
        let mut lease = self
            .context
            .budget
            .reserve(bytes.max(1), control)
            .map_err(|error| {
                self.context.close();
                io::Error::new(io::ErrorKind::OutOfMemory, error)
            })?;
        if self.outbound {
            lease.depart(&self.context.underway);
        }
        slot.send(lease.charge(make()?));
        Ok(())
    }
    /// For what can be left out. A full queue refuses it, and so does a
    /// connection that holds too much, since a part of its allowance belongs
    /// to what cannot be left out. Unlike `send`, a refusal closes nothing.
    pub fn offer(&self, bytes: usize, make: impl FnOnce() -> T) -> Offer {
        let bytes = bytes.max(1);
        if self.context.budget.is_strained(bytes) && !self.is_closed() {
            return Offer::Full;
        }
        match self.context.budget.reserve(bytes, false) {
            Ok(lease) => self.offer_with(|| lease.charge(make())),
            Err(_) => Offer::Full,
        }
    }
    /// [`Self::offer`] for something that is already counted.
    pub fn offer_charged(&self, value: Charged<T>) -> Offer {
        self.offer_with(|| value)
    }
    fn offer_with(&self, value: impl FnOnce() -> Charged<T>) -> Offer {
        if self.context.is_closed() {
            return Offer::Gone;
        }
        match self.tx.try_reserve() {
            Ok(slot) => {
                let mut value = value();
                if self.outbound {
                    value.depart(&self.context.underway);
                }
                slot.send(value);
                Offer::Taken
            }
            Err(mpsc::error::TrySendError::Full(())) => Offer::Full,
            Err(mpsc::error::TrySendError::Closed(())) => Offer::Gone,
        }
    }
    pub fn is_closed(&self) -> bool {
        self.context.is_closed() || self.tx.is_closed()
    }
    pub(crate) async fn receiver_closed(&self) {
        self.tx.closed().await;
    }
    /// Transfer an already counted reassembly buffer without releasing its
    /// lease or charging it twice. Cross-connection charges are never accepted.
    pub fn forward(&self, mut value: Charged<T>) -> io::Result<()> {
        if !value.belongs_to(&self.context.budget) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "foreign queue transfer",
            ));
        }
        if self.context.is_closed() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "connection closed",
            ));
        }
        if self.outbound {
            value.depart(&self.context.underway);
        }
        self.tx.try_send(value).map_err(|error| {
            if matches!(error, mpsc::error::TrySendError::Full(_)) {
                self.context.close();
                io::Error::new(io::ErrorKind::WouldBlock, "connection queue exhausted")
            } else {
                io::Error::new(io::ErrorKind::BrokenPipe, "receiver detached")
            }
        })
    }
}

pub struct Receiver<T> {
    rx: mpsc::Receiver<Charged<T>>,
    context: Context,
}
impl<T> Receiver<T> {
    fn discard(&mut self) {
        self.rx.close();
        while self.rx.try_recv().is_ok() {}
    }
    pub async fn recv(&mut self) -> Option<Charged<T>> {
        if self.context.is_closed() {
            self.discard();
            return None;
        }
        let mut closing = self.context.closing();
        let value = tokio::select! { biased;
            _ = closing.wait_for(|closed| *closed) => { self.discard(); None }
            value = self.rx.recv() => value,
        };
        // A parent may have closed while this receive was pending, before
        // the owner's watcher forwards its wakeup to the child's watch.
        if self.context.is_closed() {
            self.discard();
            None
        } else {
            value
        }
    }
    pub fn try_recv(&mut self) -> Result<Charged<T>, mpsc::error::TryRecvError> {
        if self.context.is_closed() {
            self.discard();
            return Err(mpsc::error::TryRecvError::Disconnected);
        }
        self.rx.try_recv()
    }
    pub fn is_empty(&self) -> bool {
        self.rx.is_empty()
    }
    pub fn context(&self) -> &Context {
        &self.context
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::budget::{FAIR_BYTES, ROOM_BYTES};
    #[test]
    fn foreign_queue_lease_is_invalid_with_open_or_closed_target() {
        for closed in [false, true] {
            let target = Context::default();
            let source = Context::default();
            let (sender, _receiver) = target.channel::<u8>(1);
            let foreign = source.budget.reserve(8, false).unwrap().charge(7);
            if closed {
                target.close();
            }
            assert_eq!(
                sender.forward(foreign).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
            assert_eq!(source.budget.used(), 0);
            assert_eq!(target.budget.used(), 0);
        }
    }
    #[tokio::test]
    async fn child_context_inherits_revocation_without_closing_its_owner() {
        let owner = Context::default();
        let failed = owner.child();
        failed.close();
        assert!(
            !owner.is_closed(),
            "backend failure is not owner cancellation"
        );
        let child = owner.child();
        let (sender, mut receiver) = child.channel(1);
        sender.send(4, false, || 7).unwrap();
        assert_eq!(owner.budget.used(), 4);
        owner.close();
        assert!(child.is_closed());
        assert!(
            sender.send(1, false, || 8).is_err(),
            "no scheduling gap for new work"
        );
        assert!(receiver.recv().await.is_none());
        assert_eq!(owner.budget.used(), 0);
    }
    #[tokio::test]
    async fn pending_child_receive_discards_queued_input_after_parent_revocation() {
        use std::{future::Future, task::Poll};
        let owner = Context::default();
        let child = owner.child();
        let (sender, mut receiver) = child.channel(2);
        let mut receive = Box::pin(receiver.recv());
        std::future::poll_fn(|cx| {
            assert!(receive.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        sender.send(4, false, || 7).unwrap();
        sender.send(4, false, || 8).unwrap();
        owner.close();
        assert!(
            receive.await.is_none(),
            "already pending receives must recheck the parent"
        );
        assert_eq!(
            owner.budget.used(),
            0,
            "the selected value and remaining queue are discarded"
        );
    }
    use crate::budget::ProcessBudget;
    #[tokio::test]
    async fn slow_consumer_closes_independently_and_keeps_in_flight_bytes_charged() {
        let process = ProcessBudget::new(100, 10);
        let a = Context::new(ConnectionBudget::new(process.clone(), 60, 5));
        let b = Context::new(ConnectionBudget::new(process.clone(), 60, 5));
        let (tx, mut rx) = a.channel(2);
        let (other, mut good) = b.channel(2);
        tx.send(20, false, || vec![1; 20]).unwrap();
        let delivered = rx.recv().await.unwrap();
        assert_eq!(a.budget.used(), 20, "dequeue is not consumption");
        tx.send(20, false, || vec![2; 20]).unwrap();
        assert!(tx
            .send(20, false, || panic!("reject before allocation"))
            .is_err());
        assert!(a.is_closed());
        assert!(!b.is_closed());
        other.send(20, false, || vec![3; 20]).unwrap();
        assert_eq!(good.recv().await.unwrap().value, vec![3; 20]);
        assert!(rx.recv().await.is_none());
        drop(delivered);
        drop(rx);
        assert_eq!(process.used(), 0);
    }
    #[tokio::test]
    async fn output_has_room_again_once_what_is_underway_has_arrived() {
        async fn waits(room: &mut (impl std::future::Future<Output = ()> + Unpin)) -> bool {
            std::future::poll_fn(|cx| {
                std::task::Poll::Ready(std::pin::Pin::new(&mut *room).poll(cx).is_pending())
            })
            .await
        }
        let context = Context::default();
        let (tx, mut rx) = context.outbound(QUEUE_ITEMS);
        let (inward, _inner) = context.channel(QUEUE_ITEMS);
        for _ in 0..ROOM_ITEMS {
            context.room().await;
            tx.send(1, false, || ()).unwrap();
            inward.send(1, false, || ()).unwrap();
        }
        let mut room = Box::pin(context.room());
        let taken = rx.recv().await.unwrap();
        assert!(waits(&mut room).await, "taken is not consumed");
        drop(taken);
        room.await;
        drop((tx, rx));

        let (tx, mut rx) = context.outbound(QUEUE_ITEMS);
        for part in [ROOM_BYTES / 2, 1] {
            context.room().await;
            let part = context.budget.charge(part, false, || ()).unwrap();
            tx.forward(part).unwrap();
        }
        tx.send(ROOM_BYTES / 2, false, || ()).unwrap();
        let mut room = Box::pin(context.room());
        assert!(waits(&mut room).await, "few frames, but many bytes");
        drop(rx.recv().await.unwrap());
        room.await;

        tx.send(ROOM_BYTES, false, || ()).unwrap();
        let mut room = Box::pin(context.room());
        assert!(waits(&mut room).await);
        context.close();
        room.await;
    }
    #[test]
    fn a_refused_offer_closes_nothing() {
        let process = ProcessBudget::new(100, 10);
        let context = Context::new(ConnectionBudget::new(process, 60, 10));
        let (tx, rx) = context.channel(2);
        assert_eq!(tx.offer(20, || 1), Offer::Taken);
        assert_eq!(
            tx.offer(6, || panic!("no allocation")),
            Offer::Full,
            "half of the allowance is for what cannot be left out"
        );
        assert_eq!(tx.offer(5, || 2), Offer::Taken);
        let charged = context.budget.charge(1, false, || 3).unwrap();
        assert_eq!(tx.offer_charged(charged), Offer::Full, "two of two items");
        assert!(!context.is_closed());
        assert_eq!(context.budget.used(), 25);
        drop(rx);
        assert_eq!(tx.offer(1, || 4), Offer::Gone);
        assert_eq!(context.budget.used(), 0);
    }
    #[test]
    fn connections_that_stand_still_take_nothing_from_one_that_keeps_pace() {
        let process = ProcessBudget::new(4 * FAIR_BYTES, 0);
        let connection = || {
            let budget = ConnectionBudget::new(process.clone(), 4 * FAIR_BYTES, 0);
            Context::new(budget).channel::<()>(8)
        };
        let still = [connection(), connection()];
        for (tx, _rx) in &still {
            assert_eq!(tx.offer(FAIR_BYTES + 1, || ()), Offer::Taken);
        }
        assert_eq!(still[0].0.offer(1, || ()), Offer::Full);
        let (fast, _rx) = connection();
        assert_eq!(fast.offer(FAIR_BYTES, || ()), Offer::Taken);
        assert_eq!(fast.offer(1, || ()), Offer::Full, "more than its part");
    }
    #[tokio::test]
    async fn empty_message_flood_is_also_bounded_without_waiters() {
        let context = Context::default();
        let (tx, mut rx) = context.channel(2);
        tx.send(0, false, || ()).unwrap();
        tx.send(0, false, || ()).unwrap();
        assert!(tx.send(0, false, || ()).is_err());
        assert!(rx.recv().await.is_none());
        drop(rx);
        assert_eq!(context.budget.used(), 0);
    }
    #[test]
    fn synchronous_drain_never_delivers_after_revocation() {
        let context = Context::default();
        let (tx, mut rx) = context.channel(2);
        tx.send(20, false, || "stale input").unwrap();
        context.close();
        assert!(matches!(
            rx.try_recv(),
            Err(mpsc::error::TryRecvError::Disconnected)
        ));
        assert_eq!(context.budget.used(), 0);
    }
    #[test]
    fn detaching_one_subscription_does_not_close_other_queues_of_the_client() {
        let context = Context::default();
        let (old, detached) = context.channel::<u8>(2);
        let (active, mut receiver) = context.channel(2);
        drop(detached);
        assert_eq!(
            old.send(1, false, || 1).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        assert!(!context.is_closed());
        active.send(1, false, || 2).unwrap();
        assert_eq!(receiver.try_recv().unwrap().value, 2);
    }
}
