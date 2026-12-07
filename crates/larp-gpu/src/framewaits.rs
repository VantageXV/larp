//! Where the title's frame stands in the layer, with the card's time
//! summed (`LARP_CARD_TIMES`; nothing otherwise): what the frame line
//! cannot say when no thread and not the card is at its limit.
//!
//! The title's frame is a chain of its own threads:
//! its update thread
//! waits for its render thread, which waits for its submit thread's
//! present and for the card's fence to reach the frame before's value,
//! while the submit thread runs the calls it is posted and waits for the
//! flip event before each present. The layer answers three of those: how
//! long each call of the title's takes ([`call`]), how long the wait for a
//! frame event sleeps ([`slept`]), and how long after the title's signal
//! of a fence the fence has its value ([`signalled`], [`reached`]), which
//! is what the render thread reads from the fence's memory.
//!
//! The title's own waits are semaphores between its threads, and polls
//! with `Sleep`: a spin with `Sleep(0)` on the fence's memory where its
//! render thread ends a frame, and `Sleep(1)` loops where a pool has run
//! out (its transient pages, its command lists, its job slots).
//! The `Sleep` calls are counted by the place in the
//! title that made them ([`title_sleep`]), with the time of the loop
//! around each: how long the render thread stands at the fence, and
//! whether a pool runs out in a frame at all.
//!
//! When in the frame its threads work is told by what they call: the draws
//! they record and the submissions they make, by the millisecond since the
//! present before ([`happened`]). A stretch of the frame with neither is
//! one in which the title records nothing and submits nothing. What its
//! threads do otherwise is theirs, and is in the sampled profile's shares
//! of a processor by thread.

use std::cell::Cell;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// A call of the title's into the layer that its frame's threads make.
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Call {
    /// `ExecuteCommandLists` of a queue.
    Execute,
    /// A queue's `Signal` of a fence.
    Signal,
    /// A queue's `Wait` for a fence.
    Wait,
    /// The present.
    Present,
    /// A wait for a frame event that may not block for a whole interval
    /// (the poll of the origin event that takes the frame's token).
    EventPoll,
    /// A wait for a frame event that blocks (the flip event before each
    /// present).
    EventWait,
}

const CALLS: usize = 6;
const NAMES: [&str; CALLS] = [
    "ExecuteCommandLists",
    "a queue's Signal",
    "a queue's Wait",
    "the present",
    "polls of a frame event",
    "blocking waits for a frame event",
];

/// Something the title's threads do in a frame, placed in the frame by
/// when it happens ([`happened`]).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Then {
    /// A draw or dispatch recorded.
    Draw,
    /// An `ExecuteCommandLists` begun.
    Execute,
}

/// The milliseconds after a present that have a count of their own; what
/// happens later is counted in the last.
const SLICES: usize = 48;

/// Per [`Then`] and per millisecond since the present before: how many
/// since the last report.
static AFTER_PRESENT: [[AtomicU64; SLICES]; 2] = [const { [const { AtomicU64::new(0) }; SLICES] }; 2];

/// When the title's last present began, in [`now`]'s nanoseconds.
static PRESENT_AT: AtomicU64 = AtomicU64::new(0);

/// Nanoseconds since the first look at the clock here.
fn now() -> u64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// `what` happens now.
pub(crate) fn happened(what: Then) {
    if !timing() {
        return;
    }
    let ms = now().saturating_sub(PRESENT_AT.load(Relaxed)) / 1_000_000;
    AFTER_PRESENT[what as usize][(ms as usize).min(SLICES - 1)].fetch_add(1, Relaxed);
    if slow_on() {
        THIS_FRAME_THEN[what as usize][((ms / SLOW_SLICE_MS) as usize).min(SLOW_SLICES - 1)].fetch_add(1, Relaxed);
    }
}

/// `LARP_RECORD_TIMES=1` (reported with `LARP_CARD_TIMES`): the time the
/// title's threads spend inside the layer where they record and announce,
/// so that the frame's CPU floor can be split between the title's own
/// work and the layer's on the same threads.
fn record_times() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_RECORD_TIMES")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
        if on {
            tracing::info!("record times: the title threads' time inside the layer's list calls and fed-heap announcements is summed (LARP_RECORD_TIMES)");
        }
        on
    })
}

/// What the title's thread is inside ([`inside_layer`]).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Inside {
    /// A list call that records (`crate::list::with_state`).
    Record,
    /// A fed-heap announcement (`crate::heapfeed::written`): its bytes
    /// taken into upload memory on the caller's thread.
    Announce,
}

const INSIDES: usize = 2;
const INSIDE_NAMES: [&str; INSIDES] = ["list calls that record", "fed-heap announcements"];

/// Threads counted apart at most; later ones share the last slot.
const THREAD_SLOTS: usize = 64;

/// Per thread slot and [`Inside`]: calls and nanoseconds since the last
/// report.
static BY_THREAD: [[[AtomicU64; 2]; INSIDES]; THREAD_SLOTS] =
    [const { [const { [const { AtomicU64::new(0) }; 2] }; INSIDES] }; THREAD_SLOTS];
/// Thread slots handed out.
static SLOTS: AtomicUsize = AtomicUsize::new(0);
/// Per [`Inside`] and millisecond since the present before: nanoseconds,
/// threads added up.
static INSIDE_AFTER_PRESENT: [[AtomicU64; SLICES]; INSIDES] =
    [const { [const { AtomicU64::new(0) }; SLICES] }; INSIDES];

thread_local! {
    static SLOT: Cell<Option<usize>> = const { Cell::new(None) };
}

/// The title's thread enters the layer for `what`: timed until what this
/// returns is dropped (nothing unless `LARP_RECORD_TIMES` and
/// `LARP_CARD_TIMES` are both on). The caller's place (`#[track_caller]`
/// through `crate::list::with_state`: the list method) is kept for the
/// slow-frame line's longest list call.
#[track_caller]
pub(crate) fn inside_layer(what: Inside) -> InsideTimed {
    if !((crate::cardzones::times() && record_times()) || slow_on()) {
        return InsideTimed(None);
    }
    let made = if slow_on() { CALL_MADE.with(|m| std::array::from_fn(|i| m[i].get())) } else { [0; MADES * 2] };
    InsideTimed(Some((what, now(), std::panic::Location::caller(), made)))
}

/// A stretch inside the layer being timed ([`inside_layer`]): what, when
/// it began, the caller's place, and the thread's made-in-call sums then
/// ([`CALL_MADE`]).
pub(crate) struct InsideTimed(Option<(Inside, u64, &'static std::panic::Location<'static>, [u64; MADES * 2])>);

/// The longest list call of the frame so far (slow-frame lines): its
/// nanoseconds, the place it was called from, the ms after the present
/// before it began, and what was made inside it (count and ns per
/// [`Made`]).
struct Longest {
    ns: u64,
    at: &'static std::panic::Location<'static>,
    began_ms: u64,
    made: [u64; MADES * 2],
}

static LONGEST: Mutex<Option<Longest>> = Mutex::new(None);

thread_local! {
    /// Per [`Made`], this thread's count and ns of things made, ever (the
    /// longest list call's share is the difference across it).
    static CALL_MADE: [Cell<u64>; MADES * 2] = const { [const { Cell::new(0) }; MADES * 2] };
    /// Views being made on this thread: a view's making inside another's
    /// (a placed view made as the view it stands for) is not timed again.
    static VIEW_DEPTH: Cell<u32> = const { Cell::new(0) };
}

impl Drop for InsideTimed {
    fn drop(&mut self) {
        let Some((what, began, at, made_before)) = self.0 else { return };
        let ns = now().saturating_sub(began);
        let slot = SLOT.get().unwrap_or_else(|| {
            let s = SLOTS.fetch_add(1, Relaxed).min(THREAD_SLOTS - 1);
            SLOT.set(Some(s));
            s
        });
        let sums = &BY_THREAD[slot][what as usize];
        sums[0].fetch_add(1, Relaxed);
        sums[1].fetch_add(ns, Relaxed);
        let ms = began.saturating_sub(PRESENT_AT.load(Relaxed)) / 1_000_000;
        INSIDE_AFTER_PRESENT[what as usize][(ms as usize).min(SLICES - 1)].fetch_add(ns, Relaxed);
        if slow_on() {
            let w = what as usize;
            THIS_FRAME_INSIDE[w][0].fetch_add(1, Relaxed);
            THIS_FRAME_INSIDE[w][1].fetch_add(ns, Relaxed);
            let longest_before = THIS_FRAME_INSIDE[w][2].fetch_max(ns, Relaxed);
            if matches!(what, Inside::Record) && ns > longest_before {
                let made_now: [u64; MADES * 2] = CALL_MADE.with(|m| std::array::from_fn(|i| m[i].get()));
                let made: [u64; MADES * 2] = std::array::from_fn(|i| made_now[i].saturating_sub(made_before[i]));
                let mut longest = LONGEST.lock().unwrap_or_else(|e| e.into_inner());
                if longest.as_ref().is_none_or(|l| l.ns < ns) {
                    *longest = Some(Longest { ns, at, began_ms: ms, made });
                }
            }
            THIS_FRAME_INSIDE_BY[w][((ms / SLOW_SLICE_MS) as usize).min(SLOW_SLICES - 1)].fetch_add(ns, Relaxed);
            THIS_FRAME_SLOT[slot][w].fetch_add(ns, Relaxed);
        }
    }
}

/// What else is reported with [`inside_layer`]'s sums, from crates this
/// one cannot see (the loader's emulated console instructions).
static WITH_INSIDE: OnceLock<fn(f64)> = OnceLock::new();

/// Sets what is reported with the title threads' time inside the layer
/// (`LARP_RECORD_TIMES`), given the frames of the report.
pub fn on_inside_report(report: fn(f64)) {
    let _ = WITH_INSIDE.set(report);
}

/// The report's line for [`inside_layer`]'s sums.
fn inside_report(frames: f64) {
    if !record_times() {
        return;
    }
    if let Some(report) = WITH_INSIDE.get() {
        report(frames);
    }
    let slots = SLOTS.load(Relaxed).min(THREAD_SLOTS);
    for what in [Inside::Record, Inside::Announce] {
        let w = what as usize;
        // Per thread: calls, ns.
        let per: Vec<[u64; 2]> =
            (0..slots).map(|s| BY_THREAD[s][w].each_ref().map(|c| c.swap(0, Relaxed))).collect();
        let calls: u64 = per.iter().map(|p| p[0]).sum();
        let ns: u64 = per.iter().map(|p| p[1]).sum();
        let mut busiest: Vec<[u64; 2]> = per.iter().copied().filter(|p| p[0] > 0).collect();
        busiest.sort_by_key(|p| std::cmp::Reverse(p[1]));
        let threads = busiest.len();
        let top: Vec<String> = busiest
            .iter()
            .take(8)
            .map(|p| format!("{:.2} ms ({:.0})", p[1] as f64 / 1e6 / frames, p[0] as f64 / frames))
            .collect();
        let mut by_ms: Vec<u64> = INSIDE_AFTER_PRESENT[w].iter().map(|c| c.swap(0, Relaxed)).collect();
        by_ms.truncate(by_ms.iter().rposition(|&n| n > 0).map_or(0, |last| last + 1));
        let by_ms: Vec<String> = by_ms.iter().map(|&n| format!("{:.2}", n as f64 / 1e6 / frames)).collect();
        if calls == 0 {
            continue;
        }
        tracing::info!(
            "the title threads' time inside the layer (LARP_RECORD_TIMES), per frame over {frames:.0} frames, {}: {:.0} calls, \
             {:.2} ms (threads added up) on {threads} threads; the busiest threads as ms (calls): {}; by the millisecond after \
             the present (ms, threads added up): {}",
            INSIDE_NAMES[w],
            calls as f64 / frames,
            ns as f64 / 1e6 / frames,
            top.join(", "),
            by_ms.join(" "),
        );
    }
}

/// Per [`Call`] since the last report: calls, their microseconds, the
/// longest one's.
static IN: [[AtomicU64; 3]; CALLS] = [const { [const { AtomicU64::new(0) }; 3] }; CALLS];

/// Since the last report: waits for a frame event that slept, and their
/// microseconds asleep.
static SLEPT: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

thread_local! {
    /// Whether this thread is inside a call counted here: a call of the
    /// title's that another one makes (the extended form of one) counts
    /// once.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// A call being timed ([`call`]).
pub(crate) struct Timed(Option<(Call, Instant)>);

/// The title made the call `what` on this thread: timed until what this
/// returns is dropped.
pub(crate) fn call(what: Call) -> Timed {
    if !timing() || INSIDE.replace(true) {
        return Timed(None);
    }
    match what {
        Call::Present => {
            let at = now();
            let before = PRESENT_AT.swap(at, Relaxed);
            if slow_on() {
                frame_ended(before, at);
            }
        }
        Call::Execute => happened(Then::Execute),
        _ => {}
    }
    Timed(Some((what, Instant::now())))
}

impl Drop for Timed {
    fn drop(&mut self) {
        let Some((what, since)) = self.0 else { return };
        INSIDE.set(false);
        let us = since.elapsed().as_micros() as u64;
        let sum = &IN[what as usize];
        sum[0].fetch_add(1, Relaxed);
        sum[1].fetch_add(us, Relaxed);
        sum[2].fetch_max(us, Relaxed);
        if slow_on() {
            let f = &THIS_FRAME_CALLS[what as usize];
            f[0].fetch_add(1, Relaxed);
            f[1].fetch_add(us, Relaxed);
            f[2].fetch_max(us, Relaxed);
        }
    }
}

/// A wait for a frame event slept `us` microseconds.
pub(crate) fn slept(us: u64) {
    if us > 0 && timing() {
        SLEPT[0].fetch_add(1, Relaxed);
        SLEPT[1].fetch_add(us, Relaxed);
    }
}

/// The title's signals of fences that have not reached their value, and
/// per fence (its address) since the last report: signals that reached
/// theirs, the microseconds from the signal's call to the value, the
/// longest.
struct Fences {
    pending: Vec<(usize, u64, Instant)>,
    sums: Vec<(usize, [u64; 3])>,
}

static FENCES: Mutex<Fences> = Mutex::new(Fences { pending: Vec::new(), sums: Vec::new() });

/// Signals kept at most: a fence that never takes a value signalled (one
/// released, or moved only by a list's write into its memory) is dropped
/// from the pending ones here.
const PENDING_MOST: usize = 4096;

/// The title called a queue's `Signal` of `fence` to `value`.
pub(crate) fn signalled(fence: usize, value: u64) {
    if !crate::cardzones::times() {
        return;
    }
    let mut fences = FENCES.lock().unwrap_or_else(|e| e.into_inner());
    if fences.pending.len() >= PENDING_MOST {
        fences.pending.clear();
    }
    fences.pending.push((fence, value, Instant::now()));
}

/// `fence` has taken `value`: the title's signals of it up to there have
/// what they asked for.
pub(crate) fn reached(fence: usize, value: u64) {
    if !crate::cardzones::times() {
        return;
    }
    let mut fences = FENCES.lock().unwrap_or_else(|e| e.into_inner());
    let Fences { pending, sums } = &mut *fences;
    pending.retain(|&(f, v, since)| {
        if f != fence || v > value {
            return true;
        }
        let us = since.elapsed().as_micros() as u64;
        let at = sums.iter().position(|s| s.0 == fence).unwrap_or_else(|| {
            sums.push((fence, [0; 3]));
            sums.len() - 1
        });
        let sum = &mut sums[at].1;
        (sum[0], sum[1], sum[2]) = (sum[0] + 1, sum[1] + us, sum[2].max(us));
        false
    });
}

/// The places in the title that call `Sleep`, at most, and one more that
/// sums the calls of any further place (its `at` stays 0).
const PLACES: usize = 256;

/// A place in the title that calls `Sleep` (its offset in the title's
/// image plus one; 0: none yet), and since the last report: its calls,
/// their nanoseconds asleep, the nanoseconds between one call's return
/// and the next from the same place where that was a loop ([`LOOP_GAP`]),
/// and the most milliseconds it asked for.
struct Place {
    at: AtomicUsize,
    sums: [AtomicU64; 4],
    /// Nanoseconds asleep in the frame under way (`LARP_SLOW_FRAME_MS`).
    this_frame: AtomicU64,
}

static SLEEPS: [Place; PLACES + 1] = [const {
    Place { at: AtomicUsize::new(0), sums: [const { AtomicU64::new(0) }; 4], this_frame: AtomicU64::new(0) }
}; PLACES + 1];

/// The place `key`, which takes a free one the first time.
fn place(key: usize) -> &'static Place {
    for place in &SLEEPS[..PLACES] {
        let at = match place.at.load(Relaxed) {
            0 => place.at.compare_exchange(0, key, Relaxed, Relaxed).err().unwrap_or(key),
            at => at,
        };
        if at == key {
            return place;
        }
    }
    &SLEEPS[PLACES]
}

/// Two `Sleep` calls from one place on one thread are passes of one loop
/// when the second comes this soon after the first returned: the title's
/// polls test a word and sleep again.
const LOOP_GAP: Duration = Duration::from_micros(100);

thread_local! {
    /// This thread's last `Sleep` counted: the place, and when it returned.
    static LAST_SLEEP: Cell<Option<(usize, Instant)>> = const { Cell::new(None) };
}

/// The title called `Sleep(ms)` from `at` (the return address's offset in
/// its image; 0: from below it), and `sleep` makes the call.
pub fn title_sleep(at: usize, ms: u32, sleep: impl FnOnce()) {
    if !timing() {
        return sleep();
    }
    let key = at + 1;
    let place = place(key);
    let sums = &place.sums;
    let began = Instant::now();
    if let Some((last, returned)) = LAST_SLEEP.get()
        && last == key
    {
        let gap = began.duration_since(returned);
        if gap < LOOP_GAP {
            sums[2].fetch_add(gap.as_nanos() as u64, Relaxed);
        }
    }
    sleep();
    let returned = Instant::now();
    let asleep = returned.duration_since(began).as_nanos() as u64;
    sums[0].fetch_add(1, Relaxed);
    sums[1].fetch_add(asleep, Relaxed);
    sums[3].fetch_max(u64::from(ms), Relaxed);
    if slow_on() {
        place.this_frame.fetch_add(asleep, Relaxed);
    }
    LAST_SLEEP.set(Some((key, returned)));
}

/// The report's line for the title's `Sleep` calls.
fn sleeps(frames: f64) {
    let mut places: Vec<(usize, [u64; 4])> = SLEEPS
        .iter()
        .filter_map(|p| {
            let sums = p.sums.each_ref().map(|c| c.swap(0, Relaxed));
            (sums[0] > 0).then(|| (p.at.load(Relaxed), sums))
        })
        .collect();
    if places.is_empty() {
        return;
    }
    places.sort_by_key(|p| std::cmp::Reverse(p.1[1] + p.1[2]));
    let ms = |ns: u64| ns as f64 / 1e6 / frames;
    let all: u64 = places.iter().map(|p| p.1[1] + p.1[2]).sum();
    let named: Vec<String> = places
        .iter()
        .take(12)
        .map(|&(at, [calls, asleep, between, most])| {
            let place = match at {
                0 => "further places".to_owned(),
                1 => "below the title's image".to_owned(),
                at => format!("+{:#x}", at - 1),
            };
            format!(
                "{place} Sleep({most}) {:.1} calls, {:.3} ms asleep, {:.3} ms between the calls of a loop",
                calls as f64 / frames,
                ms(asleep),
                ms(between)
            )
        })
        .collect();
    tracing::info!(
        "the title's own Sleep calls (LARP_CARD_TIMES), per frame over {frames:.0} frames, by the place in the title's image that called (the return address; the heaviest of {} places, {:.2} ms in all of them, threads added up): {}",
        places.len(),
        ms(all),
        named.join("; "),
    );
}

/// The ms per frame the title's threads spent inside `call` since the
/// last report, without taking the sum (for the `card cpu:` row of
/// [`crate::cardzones::report`], which comes first).
pub(crate) fn call_ms(call: Call, frames: f64) -> f64 {
    IN[call as usize][1].load(Relaxed) as f64 / 1e3 / frames
}

/// Behind the report of the card's time: the sums here since the last
/// report, `frames` being the frames of that time.
pub(crate) fn report(frames: f64) {
    sleeps(frames);
    inside_report(frames);
    // A frame's count in each millisecond, as far as the last that has one.
    let by_ms = |what: Then, decimals: usize| {
        let mut counts: Vec<u64> = AFTER_PRESENT[what as usize].iter().map(|c| c.swap(0, Relaxed)).collect();
        counts.truncate(counts.iter().rposition(|&n| n > 0).map_or(0, |last| last + 1));
        counts.iter().map(|&n| format!("{:.decimals$}", n as f64 / frames)).collect::<Vec<_>>().join(" ")
    };
    let (draws, executes) = (by_ms(Then::Draw, 0), by_ms(Then::Execute, 1));
    if !draws.is_empty() {
        tracing::info!(
            "the title's frame by the millisecond after its present (LARP_CARD_TIMES), per frame over {frames:.0} frames, \
             from the first millisecond on (the {SLICES}th has all that came later): draws and dispatches recorded: {draws}; \
             ExecuteCommandLists begun: {executes}",
        );
    }
    let calls: Vec<String> = IN
        .iter()
        .zip(NAMES)
        .filter_map(|(sum, name)| {
            let [n, us, longest] = sum.each_ref().map(|c| c.swap(0, Relaxed));
            (n > 0).then(|| {
                format!("{name} {:.2} ({:.1}, {:.2})", us as f64 / 1e3 / frames, n as f64 / frames, longest as f64 / 1e3)
            })
        })
        .collect();
    let [slept, slept_us] = SLEPT.each_ref().map(|c| c.swap(0, Relaxed));
    let mut sums = std::mem::take(&mut FENCES.lock().unwrap_or_else(|e| e.into_inner()).sums);
    sums.sort_by_key(|s| std::cmp::Reverse(s.1[0]));
    let fences: Vec<String> = sums
        .iter()
        .map(|&(fence, [n, us, longest])| {
            format!(
                "{fence:#x} {:.1} a frame, {:.2} ms on average, {:.2} at most",
                n as f64 / frames,
                us as f64 / 1e3 / n.max(1) as f64,
                longest as f64 / 1e3
            )
        })
        .collect();
    if calls.is_empty() && fences.is_empty() {
        return;
    }
    tracing::info!(
        "the title's frame in the layer (LARP_CARD_TIMES), per frame over {frames:.0} frames: its calls as ms inside (calls a \
         frame, the longest in ms): {}; of the waits for a frame event {:.1} a frame slept, {:.2} ms; from the title's signal \
         of a fence to the fence's value: {}",
        calls.join("; "),
        slept as f64 / frames,
        slept_us as f64 / 1e3 / frames,
        if fences.is_empty() { "none signalled".to_owned() } else { fences.join("; ") },
    );
}

/// `LARP_SLOW_FRAME_MS=<ms>` (0 or unset: off): every frame of the title's
/// (present to present, as its present calls come) at least that long
/// past `LARP_SLOW_FRAME_AFTER` presents (1000 by default: past the
/// menu's loads) gets a line of what went on in it alone: the title's
/// calls into the layer, its threads' time inside the layer's list calls
/// and fed-heap announcements (busiest threads too), the host textures,
/// views and loaded textures made in it and by whom, the title's own
/// `Sleep` time by place, and its draws, submissions and time inside the
/// layer by the 8 ms since the present before. It turns on the timing of
/// those (as `LARP_CARD_TIMES` with `LARP_RECORD_TIMES` would) whatever
/// `LARP_CARD_TIMES` says. A one-off long frame (the arrest intro's first,
/// 150-230 ms with the card idle) is split into the layer's part on the
/// title's threads and what is the title's own.
fn slow_ms() -> u64 {
    static MS: OnceLock<u64> = OnceLock::new();
    *MS.get_or_init(|| {
        let ms = std::env::var("LARP_SLOW_FRAME_MS").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
        if ms > 0 {
            tracing::info!(ms, after = slow_after(), "slow frames: a line for each frame of the title's this long or longer (LARP_SLOW_FRAME_MS)");
        }
        ms
    })
}

fn slow_after() -> u64 {
    static AFTER: OnceLock<u64> = OnceLock::new();
    *AFTER.get_or_init(|| std::env::var("LARP_SLOW_FRAME_AFTER").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1000))
}

/// Whether the slow-frame lines are on ([`slow_ms`]).
pub(crate) fn slow_on() -> bool {
    slow_ms() > 0
}

/// Whether the title's calls, sleeps and draws are timed here at all.
fn timing() -> bool {
    crate::cardzones::times() || slow_on()
}

/// What the slow-frame line counts that the layer makes in a frame
/// ([`made_in_frame`]).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Made {
    /// A host texture for a placement, by the texture thread.
    TextureByThread,
    /// ... by a drain (its upload or read).
    TextureByDrain,
    /// ... by a bind or copy that makes a slot showing it (a title thread
    /// recording).
    TextureBySlot,
    /// A loaded texture handed out (the place: detile and upload memory).
    Loaded,
    /// An object asked for at a loaded handle.
    AtHandle,
    /// A host view (descriptor) made for a slot of the title's (with
    /// whatever its making makes: a buffer's host copy, `crate::shadow`).
    View,
    /// A host copy's buffer made at its first use, on the asking thread
    /// (`crate::copyahead`; inside a view's making when one asks).
    CopyLazy,
    /// ... made ahead of its first use, by the copy maker.
    CopyAhead,
    /// The host's own view-writing call (`Create*View`, `CreateSampler`)
    /// inside a view's making ([`Made::View`]).
    ViewCall,
    /// A host copy's first upload at its making (`crate::shadow`'s lookup:
    /// a buffer object's or taken buffer's bytes, read into upload memory,
    /// the upload memory made, and the lock of the queued uploads waited
    /// for under the table's write lock).
    FirstUpload,
    /// A window of title memory outside buffers made (`crate::shadow`'s
    /// `loose`: its buffer made under the windows' lock).
    Window,
    /// A host copy found (`crate::shadow::find`, with whatever it makes)
    /// inside a view's making: timed only there.
    CopyFind,
    /// The copy a slot's buffer view shows, for the heap's buffer-view pass
    /// (`descriptor::host::buffer_copy_watched`).
    Watched,
    /// The wait for a slot's lock at a making for a draw
    /// (`descriptor::host`'s `make_from`).
    StripeWait,
}

const MADES: usize = 14;
const MADE_NAMES: [&str; MADES] = [
    "host textures by the texture thread",
    "host textures by a drain",
    "host textures by a bind or copy (title threads)",
    "loaded textures handed out",
    "objects at loaded handles",
    "host views for the title's slots",
    "host copies' buffers at first use (asking threads)",
    "host copies' buffers ahead (the copy maker)",
    "the host's view-writing calls inside them",
    "host copies' first uploads at their making",
    "windows outside buffers made",
    "host copies found inside views' makings (with what they make)",
    "copies shown by the heap pass's buffer views (looked up)",
    "waits for a slot's lock at makings for draws",
];

/// The 8 ms stretches after the present before that the slow-frame line
/// tells apart; later ones go in the last.
const SLOW_SLICE_MS: u64 = 8;
const SLOW_SLICES: usize = 64;

static THIS_FRAME_CALLS: [[AtomicU64; 3]; CALLS] = [const { [const { AtomicU64::new(0) }; 3] }; CALLS];
static THIS_FRAME_INSIDE: [[AtomicU64; 3]; INSIDES] = [const { [const { AtomicU64::new(0) }; 3] }; INSIDES];
static THIS_FRAME_INSIDE_BY: [[AtomicU64; SLOW_SLICES]; INSIDES] =
    [const { [const { AtomicU64::new(0) }; SLOW_SLICES] }; INSIDES];
static THIS_FRAME_SLOT: [[AtomicU64; INSIDES]; THREAD_SLOTS] =
    [const { [const { AtomicU64::new(0) }; INSIDES] }; THREAD_SLOTS];
static THIS_FRAME_THEN: [[AtomicU64; SLOW_SLICES]; 2] = [const { [const { AtomicU64::new(0) }; SLOW_SLICES] }; 2];
static THIS_FRAME_MADE: [[AtomicU64; 3]; MADES] = [const { [const { AtomicU64::new(0) }; 3] }; MADES];
/// Title presents counted since the start ([`frame_ended`]).
static SLOW_PRESENTS: AtomicU64 = AtomicU64::new(0);

/// Times `what` until what this returns is dropped, for the slow-frame
/// line (nothing unless `LARP_SLOW_FRAME_MS`).
///
/// A view's making inside another's on the same thread (a placed view made
/// as the view it stands for) is timed once, as the outer one.
pub(crate) fn made_in_frame(what: Made) -> MadeTimed {
    if !slow_on() {
        return MadeTimed(None, false);
    }
    if matches!(what, Made::CopyFind) && VIEW_DEPTH.with(std::cell::Cell::get) == 0 {
        return MadeTimed(None, false);
    }
    if matches!(what, Made::View) {
        let depth = VIEW_DEPTH.with(|d| {
            let n = d.get();
            d.set(n + 1);
            n
        });
        if depth > 0 {
            return MadeTimed(None, true);
        }
        return MadeTimed(Some((what, Instant::now())), true);
    }
    MadeTimed(Some((what, Instant::now())), false)
}

/// Something being made, timed for the slow-frame line ([`made_in_frame`]);
/// whether it is a view's making (counted in the thread's depth).
pub(crate) struct MadeTimed(Option<(Made, Instant)>, bool);

impl Drop for MadeTimed {
    fn drop(&mut self) {
        if self.1 {
            VIEW_DEPTH.with(|d| d.set(d.get().saturating_sub(1)));
        }
        let Some((what, since)) = self.0 else { return };
        let ns = since.elapsed().as_nanos() as u64;
        let m = &THIS_FRAME_MADE[what as usize];
        m[0].fetch_add(1, Relaxed);
        m[1].fetch_add(ns, Relaxed);
        m[2].fetch_max(ns, Relaxed);
        CALL_MADE.with(|c| {
            let i = what as usize * 2;
            c[i].set(c[i].get() + 1);
            c[i + 1].set(c[i + 1].get() + ns);
        });
    }
}

/// At the title's present (`at`, [`now`]'s ns; the present before at
/// `before`): the slow-frame line if the frame between was long enough,
/// and the frame's sums begun again.
fn frame_ended(before: u64, at: u64) {
    let n = SLOW_PRESENTS.fetch_add(1, Relaxed);
    let take = |a: &AtomicU64| a.swap(0, Relaxed);
    let interval = at.saturating_sub(before);
    let slow = before != 0 && n >= slow_after() && interval >= slow_ms() * 1_000_000;
    let calls: Vec<[u64; 3]> = THIS_FRAME_CALLS.iter().map(|c| c.each_ref().map(take)).collect();
    let inside: Vec<[u64; 3]> = THIS_FRAME_INSIDE.iter().map(|c| c.each_ref().map(take)).collect();
    let inside_by: Vec<Vec<u64>> = THIS_FRAME_INSIDE_BY.iter().map(|c| c.iter().map(take).collect()).collect();
    let slots = SLOTS.load(Relaxed).min(THREAD_SLOTS);
    let per_slot: Vec<[u64; INSIDES]> = THIS_FRAME_SLOT[..slots].iter().map(|c| c.each_ref().map(take)).collect();
    let then: Vec<Vec<u64>> = THIS_FRAME_THEN.iter().map(|c| c.iter().map(take).collect()).collect();
    let made: Vec<[u64; 3]> = THIS_FRAME_MADE.iter().map(|c| c.each_ref().map(take)).collect();
    let longest = LONGEST.lock().unwrap_or_else(|e| e.into_inner()).take();
    let sleeps: Vec<(usize, u64)> = SLEEPS
        .iter()
        .filter_map(|p| {
            let ns = take(&p.this_frame);
            (ns > 0).then(|| (p.at.load(Relaxed), ns))
        })
        .collect();
    if !slow {
        return;
    }
    let ms = |ns: u64| ns as f64 / 1e6;
    let calls_said: Vec<String> = calls
        .iter()
        .zip(NAMES)
        .filter(|(c, _)| c[0] > 0)
        .map(|(c, name)| format!("{name} {} calls {:.2} ms (longest {:.2})", c[0], c[1] as f64 / 1e3, c[2] as f64 / 1e3))
        .collect();
    let inside_said: Vec<String> = (0..INSIDES)
        .filter(|&w| inside[w][0] > 0)
        .map(|w| {
            let mut busiest: Vec<u64> = per_slot.iter().map(|p| p[w]).filter(|&ns| ns > 0).collect();
            busiest.sort_unstable_by(|a, b| b.cmp(a));
            let top: Vec<String> = busiest.iter().take(6).map(|&ns| format!("{:.2}", ms(ns))).collect();
            format!(
                "{} {} calls {:.2} ms (longest {:.2}) on {} threads, the busiest {} ms",
                INSIDE_NAMES[w],
                inside[w][0],
                ms(inside[w][1]),
                ms(inside[w][2]),
                busiest.len(),
                top.join("/")
            )
        })
        .collect();
    let made_said: Vec<String> = made
        .iter()
        .zip(MADE_NAMES)
        .filter(|(m, _)| m[0] > 0)
        .map(|(m, name)| format!("{name} {} in {:.2} ms (longest {:.2})", m[0], ms(m[1]), ms(m[2])))
        .collect();
    // The longest list call: where it was called from, when, and what was
    // made inside it; the rest of its time is the call's own work, or
    // waits on locks outside the makings timed.
    let longest_said = match &longest {
        None => "none".to_owned(),
        Some(l) => {
            let inner: Vec<String> = (0..MADES)
                .filter(|&k| l.made[k * 2] > 0)
                .map(|k| format!("{} {} in {:.2} ms", MADE_NAMES[k], l.made[k * 2], ms(l.made[k * 2 + 1])))
                .collect();
            format!(
                "{:.2} ms at {}:{}, begun {} ms after the present before; made inside it: {}",
                ms(l.ns),
                l.at.file(),
                l.at.line(),
                l.began_ms,
                if inner.is_empty() { "nothing".to_owned() } else { inner.join("; ") }
            )
        }
    };
    let mut sleeps = sleeps;
    sleeps.sort_by_key(|s| std::cmp::Reverse(s.1));
    let sleeps_said: Vec<String> = sleeps
        .iter()
        .take(6)
        .map(|&(at, ns)| {
            let place = match at {
                0 => "further places".to_owned(),
                1 => "below the title's image".to_owned(),
                at => format!("+{:#x}", at - 1),
            };
            format!("{place} {:.1}", ms(ns))
        })
        .collect();
    // Up to the last stretch that has anything.
    let row = |v: &[u64], f: &dyn Fn(u64) -> String| -> String {
        let last = v.iter().rposition(|&x| x > 0).map_or(0, |l| l + 1);
        v[..last].iter().map(|&x| f(x)).collect::<Vec<_>>().join(" ")
    };
    let count = |x: u64| x.to_string();
    let in_ms = |x: u64| format!("{:.1}", ms(x));
    let utc_us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    tracing::warn!(
        "slow frame: {:.1} ms, the title's present {n} at utc_us {utc_us} (frames.csv's utc_us of the frame's row is a little \
         later); the title's calls: {}; title threads inside the layer: {}; the longest list call: {}; made in the frame (a \
         view's making includes what it makes: its host copy, its view-writing call): {}; the title's Sleep by place \
         (ms, threads added up): {}; by the {SLOW_SLICE_MS} ms after the present before (the {SLOW_SLICES}th has all later): \
         draws and dispatches [{}], ExecuteCommandLists begun [{}], ms inside list calls [{}], ms inside fed-heap \
         announcements [{}]",
        ms(interval),
        if calls_said.is_empty() { "none".to_owned() } else { calls_said.join("; ") },
        if inside_said.is_empty() { "none".to_owned() } else { inside_said.join("; ") },
        longest_said,
        if made_said.is_empty() { "nothing".to_owned() } else { made_said.join("; ") },
        if sleeps_said.is_empty() { "none".to_owned() } else { sleeps_said.join(", ") },
        row(&then[Then::Draw as usize], &count),
        row(&then[Then::Execute as usize], &count),
        row(&inside_by[Inside::Record as usize], &in_ms),
        row(&inside_by[Inside::Announce as usize], &in_ms),
    );
}
