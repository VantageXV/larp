//! Buffer views the title writes into a shader-visible view heap, made for
//! draws ahead of the frame that first reads them (`LARP_HEAP_AHEAD`;
//! on by default since c8, `=0` off).
//!
//! A buffer view the title writes is left for a draw (`descriptor::host`'s
//! `make_from`: `later`), and the pass over the heap's buffer views for
//! shaders that pick them by index (`crate::draw`'s `heap_buffers`) makes
//! every such slot at the next frame that runs one. At the world hand-off
//! that is some 42,000 views and 5,600 host copies inside one frame
//! (s29-pre3, s29-pre4). Here each slot the title writes with a buffer view
//! is queued, and a kept thread makes it soon after, as that pass would
//! (`descriptor::mirror_for_draw`: the slot's making under its own lock,
//! from the record there then, its host copy found or made as any thread
//! finds it), on `crate::prestage`'s pool when that is on. The pass still
//! looks at every slot it would: one made here from the record it holds
//! is found made, and one written since is made again there. Nothing it
//! reads differs; only the thread and the moment of the making do.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Whether written buffer views are made ahead (`LARP_HEAP_AHEAD`, on unless `0`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_HEAP_AHEAD")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        tracing::info!(on, "heap ahead: buffer views the title writes made for draws ahead of their frame (LARP_HEAP_AHEAD)");
        on
    })
}

/// Slots written, by their handles, not made yet.
static QUEUE: Mutex<Vec<u64>> = Mutex::new(Vec::new());
static MORE: Condvar = Condvar::new();

/// Handles queued, made (distinct), batches, µs of the maker; since the
/// last line.
static COUNTS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];
const QUEUED: usize = 0;
const MADE: usize = 1;
const BATCHES: usize = 2;
const US: usize = 3;

/// How long the maker gathers writes after the first of a batch, and the
/// most it takes in one.
const GATHER: Duration = Duration::from_millis(2);
const MOST: usize = 1 << 16;

/// The title wrote a buffer view at `handle` (left for a draw).
pub(crate) fn push(handle: u64) {
    if !on() {
        return;
    }
    started();
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    queue.push(handle);
    if queue.len() == 1 {
        MORE.notify_one();
    }
    COUNTS[QUEUED].fetch_add(1, Relaxed);
}

fn started() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("larp-heap-ahead".to_owned()).spawn(maker);
    });
}

fn maker() {
    loop {
        let mut batch = {
            let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            while queue.is_empty() {
                queue = MORE.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
            // Writes come in runs (a heap's slots, one after another):
            // gathered a moment, so one batch takes the run.
            let until = Instant::now() + GATHER;
            loop {
                let now = Instant::now();
                if now >= until || queue.len() >= MOST {
                    break;
                }
                queue = MORE.wait_timeout(queue, until - now).unwrap_or_else(|e| e.into_inner()).0;
            }
            std::mem::take(&mut *queue)
        };
        batch.sort_unstable();
        batch.dedup();
        let began = Instant::now();
        if crate::prestage::on() {
            crate::prestage::map(batch.len(), &|i| crate::descriptor::mirror_for_draw(batch[i]));
        } else {
            for &handle in &batch {
                crate::descriptor::mirror_for_draw(handle);
            }
        }
        COUNTS[MADE].fetch_add(batch.len() as u64, Relaxed);
        COUNTS[BATCHES].fetch_add(1, Relaxed);
        COUNTS[US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
        batch.clear();
    }
}

/// The window's line, when anything was queued or made.
pub(crate) fn line() {
    let c: [u64; 4] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if c.iter().all(|&x| x == 0) {
        return;
    }
    tracing::info!(
        "heap ahead (LARP_HEAP_AHEAD=1): buffer views written {}, made ahead {} (distinct) in {} batches, {:.1} ms on the \
         maker{}",
        c[QUEUED],
        c[MADE],
        c[BATCHES],
        c[US] as f64 / 1e3,
        if crate::prestage::on() { " and the prestage pool" } else { "" },
    );
}
