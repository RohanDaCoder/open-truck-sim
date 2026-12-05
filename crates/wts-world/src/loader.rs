//! The streamer's loader: sector packages built or read as background jobs.
//!
//! [`WorldLoader`] implements `wts_stream::SectorLoader`. `begin_load` only
//! queues a job and returns. The job runs in the loader's priority class
//! ([`Priority::Background`] unless told otherwise) and so does every job it
//! spawns, so frame-critical jobs are always taken first and never wait
//! behind a sector (see the `wts-jobs` priority policy; a running job is not
//! preempted). When the sector has a cache file the job only starts an
//! asynchronous read (`wts_jobs::io::Io`) and the package is decoded in a
//! follow-up job, so no worker waits on the disk.
//!
//! `poll` hands finished packages over under one short lock. The frame
//! thread never builds, reads, or frees a package: unloading passes the
//! package to a background job that drops it.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use wts_jobs::io::{Io, IoBuf};
use wts_jobs::{Jobs, Priority};
use wts_stream::{LoaderEvent, SectorId, SectorLoader};

use crate::sector::{SectorBuilder, SectorPackage};

/// The size reported for a sector that has no cache file yet, bytes. An
/// upper bound: the largest package on the gate route measured 2026-12-05 is
/// well under it (see `docs/process.md`).
pub const DEFAULT_SIZE_HINT: u64 = 256 << 20;

/// One finished load, for reports.
#[derive(Debug, Clone, Copy)]
pub struct LoadRecord {
    pub id: SectorId,
    pub cached: bool,
    /// Job start to package ready, milliseconds (not counting queue time).
    pub ms: f32,
    pub bytes: u64,
    pub items: u32,
}

struct Shared {
    builder: SectorBuilder,
    io: Option<Io>,
    done: Mutex<Vec<(SectorId, Option<Arc<SectorPackage>>)>>,
}

impl Shared {
    fn finish(&self, id: SectorId, pkg: anyhow::Result<SectorPackage>) {
        let pkg = match pkg {
            Ok(p) => Some(Arc::new(p)),
            Err(e) => {
                eprintln!("sector {id:?}: {e:#}");
                None
            }
        };
        self.done.lock().unwrap_or_else(|e| e.into_inner()).push((id, pkg));
    }

    fn load(self: &Arc<Self>, id: SectorId, class: Priority) {
        let started = Instant::now();
        let Some(io) = &self.io else {
            return self.finish(id, self.builder.build(id));
        };
        let key = self.builder.key(id);
        let file = io.open(&self.builder.cache_path(id)).ok();
        let len = file.as_ref().and_then(|f| f.file().metadata().ok()).map_or(0, |m| m.len() as usize);
        let Some(file) = file.filter(|_| len > 0) else {
            return self.finish(id, self.builder.build_and_store(id, key, started));
        };
        let me = self.clone();
        io.read_then(&file, 0, len, IoBuf::new(len), class, "sector cached", move |done| {
            let run = || {
                let read = matches!(done.result, Ok(n) if n == len);
                let cached = if read { me.builder.decode(&done.buf.as_slice()[..len], key, started) } else { None };
                match cached {
                    Some(p) => Ok(p),
                    None => me.builder.build_and_store(id, key, started),
                }
            };
            let pkg = catch_unwind(AssertUnwindSafe(run)).unwrap_or_else(|_| Err(anyhow::anyhow!("the build panicked")));
            me.finish(id, pkg);
        });
    }
}

/// Loads sectors for `wts_stream::Streamer` with a [`SectorBuilder`].
pub struct WorldLoader {
    shared: Arc<Shared>,
    jobs: Jobs,
    class: Priority,
    hint: u64,
    /// Cache file sizes found when the loader was made.
    sizes: HashMap<SectorId, u64>,
    ready: HashMap<SectorId, Arc<SectorPackage>>,
    fresh: Vec<SectorId>,
    unloaded: Vec<SectorId>,
    log: Vec<LoadRecord>,
}

impl WorldLoader {
    /// `io` reads cache files without blocking a worker; without it the
    /// load job reads the file itself.
    pub fn new(builder: SectorBuilder, jobs: &Jobs, io: Option<Io>) -> Self {
        let mut sizes = HashMap::new();
        if let Ok(dir) = std::fs::read_dir(builder.cache_dir()) {
            for e in dir.flatten() {
                let name = e.file_name();
                let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".wsec")).and_then(SectorId::parse) else { continue };
                if let Ok(m) = e.metadata() {
                    sizes.insert(id, m.len());
                }
            }
        }
        WorldLoader {
            shared: Arc::new(Shared { builder, io, done: Mutex::new(Vec::with_capacity(64)) }),
            jobs: jobs.clone(),
            class: Priority::Background,
            hint: DEFAULT_SIZE_HINT,
            sizes,
            ready: HashMap::with_capacity(256),
            fresh: Vec::with_capacity(64),
            unloaded: Vec::with_capacity(64),
            log: Vec::with_capacity(1024),
        }
    }

    /// The class the load jobs run in (default background).
    pub fn with_priority(mut self, class: Priority) -> Self {
        self.class = class;
        self
    }

    /// The size reported for sectors with no cache file (an upper bound).
    pub fn with_size_hint(mut self, bytes: u64) -> Self {
        self.hint = bytes;
        self
    }

    /// A loaded sector's package.
    pub fn package(&self, id: SectorId) -> Option<&Arc<SectorPackage>> {
        self.ready.get(&id)
    }

    /// Sectors that became ready since the last call (for GPU upload).
    pub fn take_fresh(&mut self) -> std::vec::Drain<'_, SectorId> {
        self.fresh.drain(..)
    }

    /// Every load finished so far.
    pub fn log(&self) -> &[LoadRecord] {
        &self.log
    }
}

impl SectorLoader for WorldLoader {
    fn size_hint(&self, id: SectorId) -> u64 {
        // A package in memory is the size of its cache file give or take
        // the string bookkeeping; an eighth and a megabyte cover that.
        self.sizes.get(&id).map_or(self.hint, |s| s + s / 8 + (1 << 20))
    }

    fn begin_load(&mut self, id: SectorId) {
        let (shared, class) = (self.shared.clone(), self.class);
        self.jobs.spawn_at(class, "sector load", move || {
            if catch_unwind(AssertUnwindSafe(|| shared.load(id, class))).is_err() {
                shared.finish(id, Err(anyhow::anyhow!("the build panicked")));
            }
        });
    }

    fn begin_unload(&mut self, id: SectorId) {
        if let Some(p) = self.ready.remove(&id) {
            self.jobs.spawn_at(Priority::Background, "sector drop", move || drop(p));
        }
        self.unloaded.push(id);
    }

    fn poll(&mut self, _now: f64, sink: &mut dyn FnMut(LoaderEvent)) {
        for id in self.unloaded.drain(..) {
            sink(LoaderEvent::Unloaded { id });
        }
        let mut done = self.shared.done.lock().unwrap_or_else(|e| e.into_inner());
        for (id, pkg) in done.drain(..) {
            let Some(p) = pkg else {
                sink(LoaderEvent::Failed { id });
                continue;
            };
            let bytes = p.bytes();
            self.log.push(LoadRecord { id, cached: p.info.cached, ms: p.info.ms, bytes, items: p.info.items });
            self.ready.insert(id, p);
            self.fresh.push(id);
            sink(LoaderEvent::Loaded { id, bytes });
        }
    }
}
