//! Work-stealing job system.
//!
//! One worker thread per core (minus one for the main thread). Each worker
//! owns a Chase-Lev deque: jobs it spawns go to its own deque (LIFO, cache
//! warm), idle workers steal from the global injector first, then from the
//! other workers. The main thread never runs jobs: it spawns them and waits on
//! a [`Counter`] or a [`Handle`]. A worker that waits instead runs other jobs
//! until the wait is over, so nested waits never deadlock.
//!
//! [`Jobs::parallel_for`] and [`Jobs::map`] borrow from the caller's stack:
//! they always wait for every job they spawned before returning, also when a
//! job panics (the panic is then re-raised on the caller).

use std::any::Any;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_deque::{Injector, Steal, Stealer, Worker};

type Job = Box<dyn FnOnce() + Send + 'static>;

struct Shared {
    injector: Injector<Job>,
    stealers: Vec<Stealer<Job>>,
    /// Jobs queued and not yet taken.
    queued: AtomicUsize,
    sleepers: AtomicUsize,
    lock: Mutex<()>,
    wake: Condvar,
    stop: AtomicBool,
}

thread_local! {
    /// (shared pointer identity, this worker's deque, index) on worker threads.
    static LOCAL: std::cell::RefCell<Option<(usize, Worker<Job>, usize)>> = const { std::cell::RefCell::new(None) };
}

/// The job system. Cloning gives another handle to the same workers.
#[derive(Clone)]
pub struct Jobs {
    shared: Arc<Shared>,
    threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

impl Jobs {
    /// Starts `workers` threads (0 means one per core minus one, at least 1).
    pub fn new(workers: usize) -> Self {
        let n = if workers == 0 {
            std::thread::available_parallelism().map_or(4, |n| n.get()).saturating_sub(1).max(1)
        } else {
            workers
        };
        let deques: Vec<Worker<Job>> = (0..n).map(|_| Worker::new_lifo()).collect();
        let shared = Arc::new(Shared {
            injector: Injector::new(),
            stealers: deques.iter().map(Worker::stealer).collect(),
            queued: AtomicUsize::new(0),
            sleepers: AtomicUsize::new(0),
            lock: Mutex::new(()),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
        });
        let threads = deques
            .into_iter()
            .enumerate()
            .map(|(i, deque)| {
                let shared = shared.clone();
                std::thread::Builder::new()
                    .name(format!("wts-worker-{i}"))
                    .spawn(move || worker_main(shared, deque, i))
                    .expect("spawn worker")
            })
            .collect();
        Jobs { shared, threads: Arc::new(Mutex::new(threads)) }
    }

    pub fn worker_count(&self) -> usize {
        self.shared.stealers.len()
    }

    fn id(&self) -> usize {
        Arc::as_ptr(&self.shared) as usize
    }

    fn push(&self, job: Job) {
        self.shared.queued.fetch_add(1, Ordering::SeqCst);
        let mut job = Some(job);
        LOCAL.with(|l| {
            if let Some((id, deque, _)) = l.borrow().as_ref() {
                if *id == self.id() {
                    deque.push(job.take().expect("job"));
                }
            }
        });
        if let Some(job) = job {
            self.shared.injector.push(job);
        }
        if self.shared.sleepers.load(Ordering::SeqCst) > 0 {
            let _g = self.shared.lock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.wake.notify_one();
        }
    }

    /// Runs `f` on a worker. The handle gives its result.
    pub fn spawn<T: Send + 'static>(&self, f: impl FnOnce() -> T + Send + 'static) -> Handle<T> {
        let slot = Arc::new(Slot { value: Mutex::new(None), done: Counter::new(1) });
        let s = slot.clone();
        self.push(Box::new(move || {
            let r = catch_unwind(AssertUnwindSafe(f));
            *s.value.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
            s.done.decrement();
        }));
        Handle { slot, jobs: self.clone() }
    }

    /// Runs `f` on a worker and decrements `counter` when it ends.
    pub fn spawn_counted(&self, counter: &Counter, f: impl FnOnce() + Send + 'static) {
        counter.add(1);
        let c = counter.clone();
        self.push(Box::new(move || {
            let r = catch_unwind(AssertUnwindSafe(f));
            if let Err(p) = r {
                c.set_panic(p);
            }
            c.decrement();
        }));
    }

    /// Waits until `counter` reaches zero. On a worker this runs other jobs
    /// meanwhile; on any other thread it blocks.
    pub fn wait(&self, counter: &Counter) {
        let on_worker = LOCAL.with(|l| l.borrow().as_ref().is_some_and(|(id, _, _)| *id == self.id()));
        if on_worker {
            while !counter.is_done() {
                if !self.run_one() {
                    std::thread::yield_now();
                }
            }
        } else {
            counter.block();
        }
        if let Some(p) = counter.take_panic() {
            resume_unwind(p);
        }
    }

    /// Takes and runs one job from this worker's deque or by stealing.
    fn run_one(&self) -> bool {
        let job = LOCAL.with(|l| l.borrow().as_ref().and_then(|(_, d, i)| find(&self.shared, d, *i)));
        match job {
            Some(j) => {
                self.shared.queued.fetch_sub(1, Ordering::SeqCst);
                j();
                true
            }
            None => false,
        }
    }

    /// Calls `f` on chunks of `range` (at most `chunk` items each) across the
    /// workers and returns when all are done.
    pub fn parallel_for(&self, range: Range<usize>, chunk: usize, f: &(dyn Fn(Range<usize>) + Sync)) {
        let chunk = chunk.max(1);
        let counter = Counter::new(0);
        // SAFETY: `wait` below does not return until every job spawned here
        // has run (panics included), so the borrow of `f` outlives them all.
        let f: &'static (dyn Fn(Range<usize>) + Sync) = unsafe { std::mem::transmute(f) };
        let mut at = range.start;
        while at < range.end {
            let end = (at + chunk).min(range.end);
            self.spawn_counted(&counter, move || f(at..end));
            at = end;
        }
        self.wait(&counter);
    }

    /// `items.iter().map(f)` across the workers, keeping order.
    pub fn map<I: Sync, T: Send>(&self, items: &[I], chunk: usize, f: &(dyn Fn(&I) -> T + Sync)) -> Vec<T> {
        let out: Vec<Mutex<Option<T>>> = (0..items.len()).map(|_| Mutex::new(None)).collect();
        self.parallel_for(0..items.len(), chunk, &|r: Range<usize>| {
            for i in r {
                *out[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(f(&items[i]));
            }
        });
        out.into_iter().map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()).expect("job result")).collect()
    }

    /// Stops the workers once the queue is empty.
    pub fn shutdown(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        {
            let _g = self.shared.lock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.wake.notify_all();
        }
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for t in threads {
            let _ = t.join();
        }
    }
}

fn find(shared: &Shared, local: &Worker<Job>, me: usize) -> Option<Job> {
    if let Some(j) = local.pop() {
        return Some(j);
    }
    loop {
        match shared.injector.steal_batch_and_pop(local) {
            Steal::Success(j) => return Some(j),
            Steal::Retry => continue,
            Steal::Empty => break,
        }
    }
    let n = shared.stealers.len();
    for k in 1..n {
        let victim = (me + k) % n;
        loop {
            match shared.stealers[victim].steal() {
                Steal::Success(j) => return Some(j),
                Steal::Retry => continue,
                Steal::Empty => break,
            }
        }
    }
    None
}

fn worker_main(shared: Arc<Shared>, deque: Worker<Job>, index: usize) {
    wts_trace::thread_name(&format!("wts-worker-{index}"));
    let id = Arc::as_ptr(&shared) as usize;
    LOCAL.with(|l| *l.borrow_mut() = Some((id, deque, index)));
    loop {
        let job = LOCAL.with(|l| l.borrow().as_ref().and_then(|(_, d, i)| find(&shared, d, *i)));
        if let Some(job) = job {
            shared.queued.fetch_sub(1, Ordering::SeqCst);
            job();
            continue;
        }
        if shared.stop.load(Ordering::SeqCst) {
            break;
        }
        // Nothing found: sleep until a push wakes us (or briefly, in case a
        // job sits in another deque that a push to it did not announce).
        let g = shared.lock.lock().unwrap_or_else(|e| e.into_inner());
        shared.sleepers.fetch_add(1, Ordering::SeqCst);
        if shared.queued.load(Ordering::SeqCst) == 0 && !shared.stop.load(Ordering::SeqCst) {
            let _ = shared.wake.wait_timeout(g, Duration::from_millis(2));
        }
        shared.sleepers.fetch_sub(1, Ordering::SeqCst);
    }
    LOCAL.with(|l| *l.borrow_mut() = None);
}

struct CounterInner {
    count: AtomicUsize,
    lock: Mutex<()>,
    cv: Condvar,
    panic: Mutex<Option<Box<dyn Any + Send>>>,
}

/// Counts unfinished jobs; waiting on it waits for them all.
#[derive(Clone)]
pub struct Counter(Arc<CounterInner>);

impl Counter {
    pub fn new(n: usize) -> Self {
        Counter(Arc::new(CounterInner {
            count: AtomicUsize::new(n),
            lock: Mutex::new(()),
            cv: Condvar::new(),
            panic: Mutex::new(None),
        }))
    }

    pub fn add(&self, n: usize) {
        self.0.count.fetch_add(n, Ordering::SeqCst);
    }

    pub fn decrement(&self) {
        if self.0.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            let _g = self.0.lock.lock().unwrap_or_else(|e| e.into_inner());
            self.0.cv.notify_all();
        }
    }

    pub fn is_done(&self) -> bool {
        self.0.count.load(Ordering::SeqCst) == 0
    }

    fn block(&self) {
        let mut g = self.0.lock.lock().unwrap_or_else(|e| e.into_inner());
        while !self.is_done() {
            g = self.0.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    fn set_panic(&self, p: Box<dyn Any + Send>) {
        let mut slot = self.0.panic.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(p);
        }
    }

    fn take_panic(&self) -> Option<Box<dyn Any + Send>> {
        self.0.panic.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

struct Slot<T> {
    value: Mutex<Option<std::thread::Result<T>>>,
    done: Counter,
}

/// The result of a spawned job.
pub struct Handle<T> {
    slot: Arc<Slot<T>>,
    jobs: Jobs,
}

impl<T> Handle<T> {
    pub fn is_done(&self) -> bool {
        self.slot.done.is_done()
    }

    /// Waits for the job and returns its result (re-raising its panic).
    pub fn join(self) -> T {
        self.jobs.wait(&self.slot.done);
        match self.slot.value.lock().unwrap_or_else(|e| e.into_inner()).take().expect("job result") {
            Ok(v) => v,
            Err(p) => resume_unwind(p),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_and_join() {
        let j = Jobs::new(4);
        let hs: Vec<_> = (0..100u64).map(|i| j.spawn(move || i * 2)).collect();
        let sum: u64 = hs.into_iter().map(Handle::join).sum();
        assert_eq!(sum, 9900);
        j.shutdown();
    }

    #[test]
    fn parallel_for_borrows_and_nests() {
        let j = Jobs::new(3);
        let data: Vec<u64> = (0..10_000).collect();
        let total = AtomicUsize::new(0);
        let j2 = j.clone();
        j.parallel_for(0..data.len(), 100, &|r| {
            // Nested wait inside a job runs other jobs instead of blocking.
            let inner = j2.map(&data[r.clone()], 25, &|v| *v as usize);
            total.fetch_add(inner.iter().sum::<usize>(), Ordering::SeqCst);
        });
        assert_eq!(total.load(Ordering::SeqCst), (0..10_000).sum::<usize>());
        j.shutdown();
    }

    #[test]
    fn panic_reaches_caller() {
        let j = Jobs::new(2);
        let r = catch_unwind(AssertUnwindSafe(|| j.parallel_for(0..10, 1, &|r| assert!(r.start != 5, "boom"))));
        assert!(r.is_err());
        j.shutdown();
    }
}
