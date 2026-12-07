//! A bind's views made on a pool before its own walk (`LARP_PRESTAGE`;
//! on by default since c8, `=0` off).
//!
//! The world hand-off frame (s29-sub) had one `ExecuteIndirect` of 132 ms:
//! its draw's first bind of a table built the table's list anew
//! (`crate::draw`'s `stand`), and the walk over its entries made 42,349
//! staged views one after another on the recording thread, 99.6 ms of
//! makings (38 ms of copies' buffers, 12 ms of first uploads, 5 ms of the
//! host's view-writing calls, the rest the layer's lookups). Each making is
//! a table entry's kept view (`crate::descriptor::stage`'s `take_kept`),
//! made once under the entry's own lock by whichever thread asks first and
//! found by every later ask: so the views such a walk will make are made
//! here first, by the same function, on [`threads`] kept threads and the
//! binding thread itself, and the walk then finds them. Nothing else
//! changes: a view made here is the one the walk would have made (the same
//! record, the same making, under the same lock), and one that a change
//! met while it was made is let go and made again by the walk, as when
//! two recording threads race for it.
//!
//! Only lists of at least [`least`] entries go through the pool, and only
//! table entries' views (`stage::prestage`): placed views may be of
//! per-frame memory, whose views lie in the binding thread's own set.
//!
//! s29-pre2 showed the hand-off's 42,000 views were none of those: they
//! are the pass over the view heap's buffer views for shaders that pick
//! them by index (`crate::draw`'s `heap_buffers`), which after the
//! hand-off looks at every buffer slot once, making each slot's view and
//! its memory's host copy one after another. With [`heap_pass`] such a
//! pass of at least [`least`] slots looks at them on the pool ([`map`]),
//! each by the same making, and the pass takes the looks in order.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::descriptor::Record;

/// Whether binds' views are made on the pool (`LARP_PRESTAGE`, on unless `0`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_PRESTAGE")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        tracing::info!(on, threads = threads(), least = least(), "prestage: a bind's views made on a pool before its walk (LARP_PRESTAGE)");
        on
    })
}

/// The pool's kept threads (`LARP_PRESTAGE_THREADS`, 8 by default).
fn threads() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("LARP_PRESTAGE_THREADS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8).clamp(1, 32)
    })
}

/// The fewest entries of a list built anew that go through the pool
/// (`LARP_PRESTAGE_LEAST`, 256 by default).
pub(crate) fn least() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("LARP_PRESTAGE_LEAST").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(256).max(1))
}

/// Jobs taken from a batch at a time.
const PIECE: usize = 32;

/// One job: a record whose view is made, or the range of title memory
/// whose host copy is made (`crate::shadow::find`, as the view's making
/// asks it).
#[derive(Clone, Copy)]
enum Job {
    View(Record),
    Copy(u64, u64),
}

/// A borrowed function of an index ([`map`]), its lifetime erased: it is
/// called only for indices taken before every one is done, and [`map`]
/// returns only once every one is.
#[derive(Clone, Copy)]
struct Each(*const (dyn Fn(usize) + Sync + 'static));
// SAFETY: the function is `Sync`, and outlives every call (above).
unsafe impl Send for Each {}
// SAFETY: as above.
unsafe impl Sync for Each {}

/// What a batch does: jobs, or a function for each index below a count.
enum Work {
    Jobs(Vec<Job>),
    Each(usize, Each),
}

impl Work {
    fn len(&self) -> usize {
        match self {
            Work::Jobs(jobs) => jobs.len(),
            Work::Each(n, _) => *n,
        }
    }
}

struct Batch {
    work: Work,
    next: AtomicUsize,
    /// Jobs done, and the word when all are.
    done: Mutex<usize>,
    all: Condvar,
    /// An index whose function panicked ([`map`] panics on its caller).
    panicked: std::sync::atomic::AtomicBool,
}

impl Batch {
    fn new(work: Work) -> Self {
        Batch {
            work,
            next: AtomicUsize::new(0),
            done: Mutex::new(0),
            all: Condvar::new(),
            panicked: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Takes pieces until none is left.
    fn work(&self) {
        let _pooled = Pooled::enter();
        let len = self.work.len();
        loop {
            let from = self.next.fetch_add(PIECE, Relaxed);
            if from >= len {
                return;
            }
            let to = (from + PIECE).min(len);
            match &self.work {
                Work::Jobs(jobs) => {
                    for job in &jobs[from..to] {
                        match *job {
                            Job::View(r) => {
                                let got = crate::descriptor::stage::prestage(&r);
                                COUNTS[OUTCOME + got as usize].fetch_add(1, Relaxed);
                            }
                            Job::Copy(address, len) => {
                                let made = crate::shadow::find(address, len).is_some();
                                COUNTS[COPIES + usize::from(!made)].fetch_add(1, Relaxed);
                            }
                        }
                    }
                }
                &Work::Each(_, each) => {
                    // SAFETY: taken before all are done ([`Each`]).
                    let f = unsafe { &*each.0 };
                    for i in from..to {
                        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(i))).is_err() {
                            self.panicked.store(true, Relaxed);
                        }
                    }
                }
            }
            let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
            *done += to - from;
            if *done == len {
                self.all.notify_all();
            }
        }
    }

    /// Hands the batch to the pool (if it has more than a piece), works on
    /// it here too, and returns when every job is done.
    fn run_here(self: &Arc<Self>) {
        let n = self.work.len();
        if n > PIECE {
            let pool = pool();
            pool.batches.lock().unwrap_or_else(|e| e.into_inner()).push_back(self.clone());
            pool.more.notify_all();
        }
        self.work();
        let mut done = self.done.lock().unwrap_or_else(|e| e.into_inner());
        while *done < n {
            done = self.all.wait(done).unwrap_or_else(|e| e.into_inner());
        }
    }
}

thread_local! {
    /// Whether this thread works on a batch ([`create_gate`]).
    static POOLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The thread works on a batch while this lives.
struct Pooled(bool);

impl Pooled {
    fn enter() -> Self {
        Pooled(POOLED.with(|p| p.replace(true)))
    }
}

impl Drop for Pooled {
    fn drop(&mut self) {
        let was = self.0;
        POOLED.with(|p| p.set(was));
    }
}

/// The host buffers being made by threads working on batches, and the
/// word when one is done.
static CREATING: Mutex<usize> = Mutex::new(0);
static CREATED: Condvar = Condvar::new();

/// The most host buffers threads working on batches make at once
/// (`LARP_PRESTAGE_CREATES`, 0 by default: no bound; c8). s29-pre3: nine
/// threads making copies' buffers at once made each about 7 times slower
/// (the host makes resources one at a time), and the wait counted on all.
fn creates() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::env::var("LARP_PRESTAGE_CREATES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0))
}

/// Held while a thread working on a batch makes a host buffer
/// (`crate::copyahead`'s at first use): at most [`creates`] at once. None
/// on any other thread.
pub(crate) struct Gate(());

impl Drop for Gate {
    fn drop(&mut self) {
        *CREATING.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        CREATED.notify_one();
    }
}

/// A [`Gate`] if this thread works on a batch (waited for while
/// [`creates`] are being made); none otherwise.
pub(crate) fn create_gate() -> Option<Gate> {
    if !POOLED.with(std::cell::Cell::get) || creates() == 0 {
        return None;
    }
    let began = std::time::Instant::now();
    let mut creating = CREATING.lock().unwrap_or_else(|e| e.into_inner());
    while *creating >= creates() {
        creating = CREATED.wait(creating).unwrap_or_else(|e| e.into_inner());
    }
    *creating += 1;
    drop(creating);
    COUNTS[WAITS].fetch_add(1, Relaxed);
    COUNTS[WAITS + 1].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
    Some(Gate(()))
}

/// A wait of [`crate::shadow`]'s lookup for the table's write lock.
pub(crate) fn table_waited(took: std::time::Duration) {
    COUNTS[WAITS + 2].fetch_add(1, Relaxed);
    COUNTS[WAITS + 3].fetch_add(took.as_micros() as u64, Relaxed);
}

/// A first upload's try that found the queued uploads held, and the wait
/// for them with the table let go.
pub(crate) fn sends_busy(took: std::time::Duration) {
    COUNTS[WAITS + 4].fetch_add(1, Relaxed);
    COUNTS[WAITS + 5].fetch_add(took.as_micros() as u64, Relaxed);
}

/// A place results are written to, one index by one thread each.
struct Out<T>(*mut T);
// SAFETY: each index is written once, by one thread, and read only after
// every write (the batch's `done` lock orders them).
unsafe impl<T: Send> Send for Out<T> {}
// SAFETY: as above.
unsafe impl<T: Send> Sync for Out<T> {}

/// `f` of every index below `n`, on the pool's threads and this one, in
/// the indices' order; returns when all are made. (A panic in one is
/// raised here once all others are done.)
pub(crate) fn map<T: Send>(n: usize, f: &(dyn Fn(usize) -> T + Sync)) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(n);
    let place = Out(out.as_mut_ptr());
    let write = |i: usize| {
        let value = f(i);
        let place = &place;
        // SAFETY: `i < n`, within the capacity, written once.
        unsafe { place.0.add(i).write(value) };
    };
    let write: &(dyn Fn(usize) + Sync + '_) = &write;
    // SAFETY: the batch calls it only before `run_here` returns ([`Each`]).
    let each = Each(unsafe {
        std::mem::transmute::<*const (dyn Fn(usize) + Sync + '_), *const (dyn Fn(usize) + Sync + 'static)>(write)
    });
    let batch = Arc::new(Batch::new(Work::Each(n, each)));
    batch.run_here();
    if batch.panicked.load(Relaxed) {
        // (What was written is leaked.)
        std::mem::forget(out);
        panic!("prestage: a pooled function panicked");
    }
    // SAFETY: every index below `n` was written (none panicked).
    unsafe { out.set_len(n) };
    out
}

struct Pool {
    batches: Mutex<VecDeque<Arc<Batch>>>,
    more: Condvar,
}

fn pool() -> &'static Pool {
    static POOL: OnceLock<Pool> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    let pool = POOL.get_or_init(|| Pool { batches: Mutex::new(VecDeque::new()), more: Condvar::new() });
    STARTED.call_once(|| {
        for i in 0..threads() {
            let _ = std::thread::Builder::new().name(format!("larp-prestage-{i}")).spawn(|| {
                let pool = POOL.get().expect("made above");
                loop {
                    let batch = {
                        let mut batches = pool.batches.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            // Batches with nothing left to take go.
                            while batches.front().is_some_and(|b| b.next.load(Relaxed) >= b.work.len()) {
                                batches.pop_front();
                            }
                            if let Some(b) = batches.front() {
                                break b.clone();
                            }
                            batches = pool.more.wait(batches).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    batch.work();
                }
            });
        }
    });
    pool
}

/// Why an entry of a list walked went to the pool or not ([`Entry`]), the
/// outcomes of the views made there (`stage::Prestaged`), and more, since
/// the last line.
static COUNTS: [AtomicU64; COUNTED] = [const { AtomicU64::new(0) }; COUNTED];
/// Per [`Entry`].
const ENTRIES: usize = 0;
/// Per `stage::Prestaged`.
const OUTCOME: usize = ENTRIES + ENTRY_KINDS;
/// Copies asked of the pool: found or made, none.
const COPIES: usize = OUTCOME + 7;
/// Lists walked by path ([`Path`]): through the pool, and left out for
/// being short.
const PATHS: usize = COPIES + 2;
const SHORT: usize = PATHS + 2;
/// µs the binding threads spent in [`run`].
const US: usize = SHORT + 2;
/// Lists whose gathered jobs were fewer than [`FEWEST_JOBS`] (left to the
/// walk).
const FEW: usize = US + 1;
/// The heap's buffer-view passes ([`heap_pass`]): through the pool, left
/// on the binding thread for fewer than [`least`] slots; the slots of
/// each; µs of the pooled ones on the binding thread; the longest.
const HEAP: usize = FEW + 1;
/// Waits: for the gate of host buffers made on batches ([`create_gate`]),
/// count and µs; of the copies' table's write lock in lookups; first
/// uploads that found the queued uploads held ([`sends_busy`]).
const WAITS: usize = HEAP + 5;
const COUNTED: usize = WAITS + 6;

/// Jobs a list's gathering must reach to go through the pool.
const FEWEST_JOBS: usize = 16;

/// What a list's entry was to the pool.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Entry {
    /// Past the view heap: no record.
    Past,
    /// A record that names no view a slot is staged for (a constant view,
    /// a sampler, none).
    NoRecord,
    /// Its record carries the place of bytes of the fed heap (no view).
    Bytes,
    /// Its view is staged already.
    Staged,
    /// Its view went to the pool.
    Pooled,
    /// The binding view heap has no staging region: views are the list's
    /// own single slots, made by the walk.
    NotStagedHere,
}
const ENTRY_KINDS: usize = 6;
const ENTRY_NAMES: [&str; ENTRY_KINDS] =
    ["past the heap", "no staged record (constants, samplers, none)", "fed-heap bytes", "staged already", "to the pool", "heap not staged (single slots)"];
const OUTCOME_NAMES: [&str; 7] =
    ["staged", "past the table (direct)", "constants or sampler", "refused", "gone", "placed by set or words (left to the bind)", "mip handle (left)"];

/// The walk a list's entries were gathered for.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Path {
    /// A list built anew.
    Built,
    /// A standing list taken again (a staged slot moved).
    Retaken,
}

/// Counts an entry of a list gathered for the pool.
pub(crate) fn entry(why: Entry) {
    COUNTS[ENTRIES + why as usize].fetch_add(1, Relaxed);
}

/// A list of `entries` walked by `path`: whether it goes to the pool
/// (counted either way).
pub(crate) fn takes(path: Path, entries: usize) -> bool {
    if !on() {
        return false;
    }
    let takes = entries >= least();
    COUNTS[if takes { PATHS } else { SHORT } + path as usize].fetch_add(1, Relaxed);
    takes
}

/// Makes the views of `records` and the copies of `ranges` on the pool and
/// this thread (copies first: the views' makings then find them), and
/// returns when every one is done.
pub(crate) fn run(records: Vec<Record>, ranges: Vec<(u64, u64)>) {
    let mut jobs: Vec<Job> = ranges.into_iter().map(|(a, n)| Job::Copy(a, n)).collect();
    jobs.extend(records.into_iter().map(Job::View));
    if jobs.is_empty() {
        return;
    }
    // Too few to be worth the pool: the walk makes them as it would.
    if jobs.len() < FEWEST_JOBS {
        COUNTS[FEW].fetch_add(1, Relaxed);
        return;
    }
    let began = std::time::Instant::now();
    Arc::new(Batch::new(Work::Jobs(jobs))).run_here();
    COUNTS[US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
}

/// Whether a pass over `slots` of the heap's buffer views (`crate::draw`'s
/// `heap_buffers`) looks at them on the pool (`LARP_PRESTAGE=1` and
/// `LARP_PRESTAGE_HEAP` not 0, at least [`least`] slots); counted either
/// way.
pub(crate) fn heap_pass(slots: usize) -> bool {
    if !on() {
        return false;
    }
    static HEAP_ON: OnceLock<bool> = OnceLock::new();
    let heap_on = *HEAP_ON.get_or_init(|| {
        !std::env::var("LARP_PRESTAGE_HEAP").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"))
    });
    let pooled = heap_on && slots >= least();
    COUNTS[HEAP + usize::from(!pooled)].fetch_add(1, Relaxed);
    COUNTS[HEAP + 2 + usize::from(!pooled)].fetch_add(slots as u64, Relaxed);
    pooled
}

/// A pooled heap pass took `us` on its binding thread.
pub(crate) fn heap_pass_took(us: u64) {
    COUNTS[HEAP + 4].fetch_add(us, Relaxed);
    LONGEST_HEAP_US.fetch_max(us, Relaxed);
}

static LONGEST_HEAP_US: AtomicU64 = AtomicU64::new(0);

/// The window's line, when lists were walked (with `crate::copyahead`'s).
pub(crate) fn line() {
    let c: [u64; COUNTED] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    let longest_heap = LONGEST_HEAP_US.swap(0, Relaxed);
    if c[PATHS..US].iter().all(|&x| x == 0) && c[HEAP..HEAP + 4].iter().all(|&x| x == 0) {
        return;
    }
    let said = |names: &[&str], at: usize| -> String {
        names.iter().enumerate().map(|(i, n)| format!("{n} {}", c[at + i])).collect::<Vec<_>>().join(", ")
    };
    tracing::info!(
        "prestage (LARP_PRESTAGE=1): lists through the pool: built {}, retaken {}; left for fewer than {} entries: \
         built {}, retaken {}; their entries: {}; views on the pool: {}; copies on the pool: found or made {}, none {}; \
         {:.1} ms on the binding threads; lists left to the walk for fewer than {} jobs {}; passes over the heap's \
         buffer views (picked by index): through the pool {} ({} slots, {:.1} ms on the binding threads, the longest \
         {:.1} ms), left on the binding thread for fewer than {} slots {} ({} slots); waits: host buffers made on \
         batches (at most {} at once) {} in {:.1} ms, the copies' table's write lock {} in {:.1} ms, first uploads \
         that found the queued uploads held (the table let go) {} in {:.1} ms",
        c[PATHS],
        c[PATHS + 1],
        least(),
        c[SHORT],
        c[SHORT + 1],
        said(&ENTRY_NAMES, ENTRIES),
        said(&OUTCOME_NAMES, OUTCOME),
        c[COPIES],
        c[COPIES + 1],
        c[US] as f64 / 1e3,
        FEWEST_JOBS,
        c[FEW],
        c[HEAP],
        c[HEAP + 2],
        c[HEAP + 4] as f64 / 1e3,
        longest_heap as f64 / 1e3,
        least(),
        c[HEAP + 1],
        c[HEAP + 3],
        creates(),
        c[WAITS],
        c[WAITS + 1] as f64 / 1e3,
        c[WAITS + 2],
        c[WAITS + 3] as f64 / 1e3,
        c[WAITS + 4],
        c[WAITS + 5] as f64 / 1e3,
    );
}
