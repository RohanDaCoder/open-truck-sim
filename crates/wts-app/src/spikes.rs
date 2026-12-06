//! Which frames of a run were the longest, and what each spent its time on.
//!
//! The frame loop names its steps with [`section`] (which also feeds the thread report) and
//! slow suspects inside a step with [`part!`](crate::part). [`frame`] closes the frame and keeps
//! the three longest of the run and the three longest after the first second, each with its
//! steps; [`print`] writes them after the run. Fixed tables, no allocation; a few clock reads
//! per frame.

use std::cell::RefCell;
use std::time::Instant;

const MAX: usize = 48;
const KEEP: usize = 3;

type Entry = (&'static str, f32, bool);

#[derive(Clone, Copy)]
struct Frame {
    n: u64,
    at: f64,
    ms: f32,
    used: usize,
    parts: [Entry; MAX],
}

const NONE: Frame = Frame { n: 0, at: 0.0, ms: 0.0, used: 0, parts: [("", 0.0, false); MAX] };

struct State {
    cur: [Entry; MAX],
    used: usize,
    open: Option<(&'static str, Instant)>,
    all: [Frame; KEEP],
    late: [Frame; KEEP],
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State { cur: [("", 0.0, false); MAX], used: 0, open: None, all: [NONE; KEEP], late: [NONE; KEEP] }) };
}

impl State {
    fn add(&mut self, name: &'static str, ms: f32, part: bool) {
        if let Some(e) = self.cur[..self.used].iter_mut().find(|e| e.0 == name) {
            e.1 += ms;
        } else if self.used < MAX {
            self.cur[self.used] = (name, ms, part);
            self.used += 1;
        }
    }

    fn close(&mut self) {
        if let Some((name, t)) = self.open.take() {
            self.add(name, t.elapsed().as_secs_f32() * 1e3, false);
        }
    }
}

/// Starts a step of the frame on the frame thread and ends the step before it.
pub fn section(name: &'static str) {
    wts_trace::threads::section(name);
    STATE.with_borrow_mut(|s| {
        s.close();
        s.open = Some((name, Instant::now()));
    });
}

/// A suspect inside a step, timed until dropped. Made by [`part!`](crate::part).
pub struct Part(&'static str, Instant);

impl Part {
    pub fn new(name: &'static str) -> Part {
        Part(name, Instant::now())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        let ms = self.1.elapsed().as_secs_f32() * 1e3;
        let _ = STATE.try_with(|s| s.borrow_mut().add(self.0, ms, true));
    }
}

/// Times the rest of the block as a named suspect: a trace zone and a line in the longest
/// frames' lists.
#[macro_export]
macro_rules! part {
    ($name:literal) => {
        wts_trace::zone!($name);
        let _spike_part = $crate::spikes::Part::new($name);
    };
}

/// Ends frame `n`, which began `at` seconds into the run and took `ms`. A frame that is not
/// `counted` (a picture was saved, a log line printed) is not kept.
pub fn frame(n: u64, at: f64, ms: f32, counted: bool) {
    STATE.with_borrow_mut(|s| {
        s.close();
        if counted {
            let f = Frame { n, at, ms, used: s.used, parts: s.cur };
            for list in [Some(&mut s.all), (at >= 1.0).then_some(&mut s.late)].into_iter().flatten() {
                let least = (0..KEEP).min_by(|a, b| list[*a].ms.total_cmp(&list[*b].ms)).unwrap_or(0);
                if ms > list[least].ms {
                    list[least] = f;
                }
            }
        }
        s.used = 0;
    });
}

/// The longest frames of the run, and the longest after its first second.
pub fn print() {
    STATE.with_borrow(|s| {
        for (title, list) in [("longest frames", s.all), ("longest frames after the first second", s.late)] {
            let mut list = list;
            list.sort_by(|a, b| b.ms.total_cmp(&a.ms));
            println!("{title}:");
            for f in list.iter().filter(|f| f.ms > 0.0) {
                let mut line = format!("  frame {} at {:.2} s, {:.2} ms:", f.n, f.at, f.ms);
                for part in [false, true] {
                    let mut any = false;
                    for e in f.parts[..f.used].iter().filter(|e| e.2 == part && e.1 >= 0.3) {
                        line += &format!("{} {} {:.1}", if any { "," } else if part { "; inside:" } else { "" }, e.0.trim_start_matches("play: "), e.1);
                        any = true;
                    }
                }
                println!("{line}");
            }
        }
        let late = s.late.iter().map(|f| f.ms).fold(0.0f32, f32::max);
        println!("worst frame after the first second: {late:.2} ms");
    });
}

/// Before the first frame: what was timed during start-up is not the first frame's.
pub fn start() {
    STATE.with_borrow_mut(|s| (s.used, s.open) = (0, None));
}
