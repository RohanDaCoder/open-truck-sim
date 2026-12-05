//! Check (f): random-read microbench on a temp file (tech plan 2.2).
//!
//! `cargo run --release -p wts-jobs --example read_bench -- [FILE] [SIZE_MB] [SECONDS_PER_ROW] [IO_THREADS]`
//!
//! Defaults: `A:/dev/wts-targets/wts-jobs/read_bench.tmp`, 2048 MB, 1.0 s,
//! 8 I/O threads. The file is written, read and deleted by this program.
//!
//! Rows: 4 KB and 256 KB reads at 4 KB-aligned random offsets, queue depth
//! 1, 8 and 32, for
//! - `std::fs`: positional reads on the calling thread (queue depth 1 only);
//! - `io`: [`wts_jobs::io::Io`] with the `ThreadedReads` backend, each read
//!   followed by a streaming-class job that returns the buffer.
//! Each for the OS cache (the file was just written, so it is warm) and for
//! unbuffered reads that hit the disk. With a thread-per-read backend the
//! disk sees at most IO_THREADS reads at once, whatever the queue depth.
//!
//! CPU % is process CPU time over wall time: 100 is one core kept busy.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use wts_jobs::io::{FileHandle, Io, IoBuf, ThreadedReads, read_full};
use wts_jobs::{Jobs, Priority, process_cpu_seconds};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

struct Gate {
    state: Mutex<(usize, Vec<IoBuf>)>,
    cv: Condvar,
    ops: AtomicU64,
    bytes: AtomicU64,
    errors: AtomicU64,
}

fn row(what: &str, mode: &str, size: usize, qd: usize, secs: f64, cpu: f64, ops: u64, bytes: u64) {
    println!(
        "| {what} | {mode} | {} KB | {qd} | {:.0} | {:.0} | {:.0} |",
        size / 1024,
        bytes as f64 / secs / (1 << 20) as f64,
        ops as f64 / secs,
        cpu / secs * 100.0
    );
}

fn bench_std(file: &FileHandle, mode: &str, size: usize, slots: u64, run: Duration, rng: &mut Rng) {
    let mut buf = IoBuf::new(size);
    let (t, cpu) = (Instant::now(), process_cpu_seconds());
    let (mut ops, mut bytes) = (0u64, 0u64);
    while t.elapsed() < run {
        let offset = rng.next() % slots * 4096;
        let n = read_full(file.file(), offset, &mut buf.whole_mut()[..size]).expect("read");
        ops += 1;
        bytes += n as u64;
    }
    row("std::fs", mode, size, 1, t.elapsed().as_secs_f64(), process_cpu_seconds() - cpu, ops, bytes);
}

fn bench_io(io: &Io, file: &FileHandle, mode: &str, size: usize, qd: usize, slots: u64, run: Duration, rng: &mut Rng) {
    let gate = Arc::new(Gate {
        state: Mutex::new((0, (0..qd).map(|_| IoBuf::new(size)).collect())),
        cv: Condvar::new(),
        ops: AtomicU64::new(0),
        bytes: AtomicU64::new(0),
        errors: AtomicU64::new(0),
    });
    let (t, cpu) = (Instant::now(), process_cpu_seconds());
    while t.elapsed() < run {
        let buf = {
            let mut g = gate.state.lock().unwrap();
            while g.0 >= qd {
                g = gate.cv.wait(g).unwrap();
            }
            g.0 += 1;
            g.1.pop().expect("free buffer")
        };
        let offset = rng.next() % slots * 4096;
        let g2 = gate.clone();
        io.read_then(file, offset, size, buf, Priority::Streaming, "bench read", move |r| {
            match r.result {
                Ok(n) => {
                    g2.ops.fetch_add(1, Ordering::Relaxed);
                    g2.bytes.fetch_add(n as u64, Ordering::Relaxed);
                }
                Err(_) => {
                    g2.errors.fetch_add(1, Ordering::Relaxed);
                }
            }
            let mut g = g2.state.lock().unwrap();
            g.0 -= 1;
            g.1.push(r.buf);
            g2.cv.notify_one();
        });
    }
    let mut g = gate.state.lock().unwrap();
    while g.0 > 0 {
        g = gate.cv.wait(g).unwrap();
    }
    drop(g);
    let secs = t.elapsed().as_secs_f64();
    assert_eq!(gate.errors.load(Ordering::Relaxed), 0, "read errors");
    row("io", mode, size, qd, secs, process_cpu_seconds() - cpu, gate.ops.load(Ordering::Relaxed), gate.bytes.load(Ordering::Relaxed));
}

fn write_file(path: &Path, mb: u64) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("create dir");
    }
    let mut f = std::fs::File::create(path).expect("create file");
    let mut rng = Rng(0x1234_5678_9ABC_DEF1);
    let mut chunk = vec![0u8; 1 << 20];
    for _ in 0..mb {
        for w in chunk.chunks_exact_mut(8) {
            w.copy_from_slice(&rng.next().to_le_bytes());
        }
        f.write_all(&chunk).expect("write");
    }
    f.sync_all().expect("sync");
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let path = PathBuf::from(a.first().map_or("A:/dev/wts-targets/wts-jobs/read_bench.tmp", |s| s.as_str()));
    let mb: u64 = a.get(1).map_or(2048, |s| s.parse().expect("SIZE_MB"));
    let run = Duration::from_secs_f64(a.get(2).map_or(1.0, |s| s.parse().expect("SECONDS")));
    let threads: usize = a.get(3).map_or(8, |s| s.parse().expect("IO_THREADS"));

    let t = Instant::now();
    write_file(&path, mb);
    println!("file {} ({mb} MB, written in {:.1} s), {threads} I/O threads, {:.1} s per row", path.display(), t.elapsed().as_secs_f64(), run.as_secs_f64());

    let jobs = Jobs::new(4);
    let io = Io::with_backend(&jobs, threads, true, Arc::new(ThreadedReads));
    println!("backend: {}", io.backend_name());
    println!("| path | cache | read | queue depth | MB/s | reads/s | CPU % |");
    println!("|---|---|---|---|---|---|---|");
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    for mode in ["OS cache", "unbuffered"] {
        let file = if mode == "OS cache" { io.open(&path) } else { io.open_unbuffered(&path) }.expect("open");
        for size in [4096usize, 256 * 1024] {
            let slots = (mb << 20) / 4096 - (size as u64 / 4096);
            bench_std(&file, mode, size, slots, run, &mut rng);
            for qd in [1usize, 8, 32] {
                bench_io(&io, &file, mode, size, qd, slots, run, &mut rng);
            }
        }
    }
    io.shutdown();
    jobs.shutdown();
    std::fs::remove_file(&path).expect("remove file");
}
