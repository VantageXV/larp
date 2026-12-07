//! Host copies' buffers made ahead of their first use (`LARP_COPY_AHEAD`,
//! on by default; `=0` turns it off).
//!
//! A title buffer's host copy (`crate::shadow::lookup`) is made at its
//! first use: a view's making at a bind (`crate::descriptor::host::make`),
//! a root view, a copy. Each copy is a committed resource the host makes
//! through vkd3d-proton, which takes one allocator lock for every such
//! making: the world hand-off frame (s29-slow, 378.9 ms) made thousands of
//! copies on the title's five recording threads, 516 ms of "host views for
//! the title's slots", the longest single making 112.8 ms, with the hitch
//! stacks showing one recording thread inside `CreateCommittedResource`
//! (`Host::uav_buffer`, a buffer object's uploaded copy) and another
//! waiting on vkd3d's lock under `CreateCommittedResource3`
//! (`Host::owned_title_buffer`, a copy of memory the GPU owns).
//!
//! So when the title writes a view of buffer memory (its view creations,
//! `crate::descriptor`), the range goes to a maker thread, which asks the
//! table of title buffers what a lookup would make there now
//! ([`crate::shadow::ahead`]) and makes that buffer with the very call the
//! lookup would make (same function, pool, size, heap, flags and initial
//! state), parking it here by kind and size. The lookup still runs where
//! and when it ran, with everything it decides and queues unchanged; only
//! the buffer's `Create*` call is replaced by taking a parked one of the
//! same kind and size ([`uav`], [`owned`], [`shared`]). A parked buffer is
//! one nothing has named, written or mapped for writing: it holds what a
//! new one holds (committed, so zeroed). None parked: made on the asking
//! thread as before, counted as made lazily.
//!
//! Parked buffers no lookup took are let go after [`AGE`] (none named them,
//! so they go at once), and at most `LARP_COPY_AHEAD_MB` (1024 by default)
//! are parked at a time.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

/// What kind of buffer a lookup makes ([`crate::shadow::ahead`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// `Host::uav_buffer(Pool::Copies, size)`: a buffer object's uploaded
    /// copy, or a mirrored copy's side in the card's memory.
    Uav = 0,
    /// `Host::owned_title_buffer(size, None)`: a copy of memory the GPU owns.
    Owned = 1,
    /// `Host::shared_buffer(Pool::Copies, size)`: a mirrored copy in the
    /// PC's memory (mapped).
    Shared = 2,
}

/// How long a parked buffer waits for a lookup before it is let go.
const AGE: Duration = Duration::from_secs(30);

/// Counts since the last line: made ahead (and µs, longest µs on the
/// maker), taken by a lookup, made lazily on the asking thread (and µs,
/// longest µs), ranges asked, let go unused, refused for the cap.
static COUNTS: [AtomicU64; 10] = [const { AtomicU64::new(0) }; 10];
const AHEAD: usize = 0;
const AHEAD_US: usize = 1;
const AHEAD_MAX: usize = 2;
const TAKEN: usize = 3;
const LAZY: usize = 4;
const LAZY_US: usize = 5;
const LAZY_MAX: usize = 6;
const ASKED: usize = 7;
const AGED: usize = 8;
const CAPPED: usize = 9;

/// The window's number: the maker asks a buffer's start once per window.
static WINDOW: AtomicU64 = AtomicU64::new(0);

/// Pages (64 KiB) of title memory a view was written for in this window,
/// hashed (1 Mi bits): only the first write per page reaches the maker.
static SEEN: [AtomicU64; 1 << 14] = [const { AtomicU64::new(0) }; 1 << 14];

struct Parked {
    buffer: ID3D12Resource,
    /// The CPU mapping of a [`Kind::Shared`] buffer.
    data: usize,
    at: Instant,
}

#[derive(Default)]
struct Stock {
    by: HashMap<(Kind, u64), Vec<Parked>>,
    bytes: u64,
}

static STOCK: Mutex<Option<Stock>> = Mutex::new(None);

/// Whether buffers are made ahead (`LARP_COPY_AHEAD`, on unless `0`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_COPY_AHEAD").map_or(true, |v| v.trim() != "0");
        tracing::info!(on, cap_mb = cap() >> 20, "copy ahead: host copies' buffers made ahead of first use (LARP_COPY_AHEAD)");
        on
    })
}

fn cap() -> u64 {
    static CAP: OnceLock<u64> = OnceLock::new();
    *CAP.get_or_init(|| {
        std::env::var("LARP_COPY_AHEAD_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1024) << 20
    })
}

/// The title wrote a view of its memory at `address`: for the first such
/// write per 64 KiB page per window, the maker makes what the lookup of
/// the copy of `range()` (what the view's making asks for) would make, if
/// no copy is made yet.
pub(crate) fn asked(address: u64, range: impl FnOnce() -> Option<(u64, u64)>) {
    if address < 0x1_0000 || !on() {
        return;
    }
    let page = address >> 16;
    let bit = (page.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 44) as usize;
    let word = &SEEN[bit >> 6];
    let mask = 1u64 << (bit & 63);
    if word.load(Relaxed) & mask != 0 || word.fetch_or(mask, Relaxed) & mask != 0 {
        return;
    }
    if let Some(tx) = maker()
        && let Some(range) = range()
    {
        COUNTS[ASKED].fetch_add(1, Relaxed);
        let _ = tx.send(range);
    }
}

/// The title registered a buffer `[start, start + len)` (`crate::shadow`'s
/// `register`): with `LARP_COPY_AHEAD_REGISTER=1` (off by default), one of
/// at least `LARP_COPY_AHEAD_REGISTER_MB` (1 by default) goes to the maker
/// now, as a view of it would ([`asked`]): its copy's buffers are made
/// while the title fills it, not at its first bind. (One never bound is
/// let go after [`AGE`], unused.)
pub(crate) fn registered(start: u64, len: u64) {
    static AT: OnceLock<Option<u64>> = OnceLock::new();
    let least = *AT.get_or_init(|| {
        let on = std::env::var("LARP_COPY_AHEAD_REGISTER")
            .is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "on" | "true" | "yes"));
        let mb = std::env::var("LARP_COPY_AHEAD_REGISTER_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(1);
        tracing::info!(on, least_mb = mb, "copy ahead: buffers' copies asked at their registration (LARP_COPY_AHEAD_REGISTER)");
        on.then_some(mb << 20)
    });
    if let Some(least) = least
        && len >= least
    {
        asked(start, || Some((start, len)));
    }
}

fn maker() -> Option<&'static std::sync::mpsc::Sender<(u64, u64)>> {
    static MAKER: OnceLock<Option<std::sync::mpsc::Sender<(u64, u64)>>> = OnceLock::new();
    MAKER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(u64, u64)>();
            std::thread::Builder::new()
                .name("larp-copy-ahead".into())
                .spawn(move || {
                    let mut asked: HashSet<u64> = HashSet::new();
                    let mut window = WINDOW.load(Relaxed);
                    while let Ok((address, len)) = rx.recv() {
                        let now = WINDOW.load(Relaxed);
                        if now != window {
                            window = now;
                            asked.clear();
                        }
                        let Some((start, kinds)) = crate::shadow::ahead(address, len) else { continue };
                        if !asked.insert(start) {
                            continue;
                        }
                        for (kind, size) in kinds.into_iter().flatten() {
                            make_ahead(kind, size);
                        }
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// Makes a buffer of `kind` and `size` on the maker and parks it; none
/// where the copy will be a range of a chunk (`crate::suballoc`).
fn make_ahead(kind: Kind, size: u64) {
    if crate::suballoc::serves(size) {
        return;
    }
    {
        let stock = STOCK.lock().unwrap_or_else(|e| e.into_inner());
        if stock.as_ref().map_or(0, |s| s.bytes) + size > cap() {
            COUNTS[CAPPED].fetch_add(1, Relaxed);
            return;
        }
    }
    let Some(host) = crate::host::host() else { return };
    let begun = Instant::now();
    let made = {
        let _made = crate::framewaits::made_in_frame(crate::framewaits::Made::CopyAhead);
        make(host, kind, size)
    };
    let us = begun.elapsed().as_micros() as u64;
    let Some((buffer, data)) = made else { return };
    COUNTS[AHEAD].fetch_add(1, Relaxed);
    COUNTS[AHEAD_US].fetch_add(us, Relaxed);
    COUNTS[AHEAD_MAX].fetch_max(us, Relaxed);
    let mut stock = STOCK.lock().unwrap_or_else(|e| e.into_inner());
    let stock = stock.get_or_insert_with(Stock::default);
    stock.bytes += size;
    stock.by.entry((kind, size)).or_default().push(Parked { buffer, data: data as usize, at: Instant::now() });
}

/// The making a lookup makes for `kind` (the call it replaces).
fn make(host: &crate::host::Host, kind: Kind, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    use crate::hostmem::Pool;
    match kind {
        Kind::Uav => host.uav_buffer(Pool::Copies, size).map(|b| (b, std::ptr::null_mut())),
        Kind::Owned => host.owned_title_buffer(size, None).map(|b| (b, std::ptr::null_mut())),
        Kind::Shared => host.shared_buffer(Pool::Copies, size),
    }
}

/// A parked buffer of `kind` and `size`, or one made now on this thread.
fn take_or_make(kind: Kind, size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    if on() {
        let mut stock = STOCK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(stock) = stock.as_mut()
            && let Some(parked) = stock.by.get_mut(&(kind, size)).and_then(Vec::pop)
        {
            stock.bytes -= size;
            COUNTS[TAKEN].fetch_add(1, Relaxed);
            return Some((parked.buffer, parked.data as *mut u8));
        }
    }
    let host = crate::host::host()?;
    let begun = Instant::now();
    let made = {
        // On the prestage pool, few at a time (`crate::prestage::create_gate`).
        let _gate = crate::prestage::create_gate();
        let _made = crate::framewaits::made_in_frame(crate::framewaits::Made::CopyLazy);
        make(host, kind, size)
    };
    let us = begun.elapsed().as_micros() as u64;
    COUNTS[LAZY].fetch_add(1, Relaxed);
    COUNTS[LAZY_US].fetch_add(us, Relaxed);
    COUNTS[LAZY_MAX].fetch_max(us, Relaxed);
    made
}

/// `Host::uav_buffer(Pool::Copies, size)`, parked or made now.
pub(crate) fn uav(size: u64) -> Option<ID3D12Resource> {
    take_or_make(Kind::Uav, size).map(|m| m.0)
}

/// `Host::owned_title_buffer(size, None)`, parked or made now.
pub(crate) fn owned(size: u64) -> Option<ID3D12Resource> {
    take_or_make(Kind::Owned, size).map(|m| m.0)
}

/// `Host::shared_buffer(Pool::Copies, size)`, parked or made now.
pub(crate) fn shared(size: u64) -> Option<(ID3D12Resource, *mut u8)> {
    take_or_make(Kind::Shared, size)
}

/// The window's line (when anything was made or asked), then a new
/// window: parked buffers past [`AGE`] go, and pages are asked again.
pub(crate) fn line() {
    crate::suballoc::line();
    crate::prestage::line();
    crate::heapahead::line();
    WINDOW.fetch_add(1, Relaxed);
    for w in &SEEN {
        if w.load(Relaxed) != 0 {
            w.store(0, Relaxed);
        }
    }
    let (parked, parked_bytes) = {
        let mut stock = STOCK.lock().unwrap_or_else(|e| e.into_inner());
        match stock.as_mut() {
            Some(stock) => {
                let mut gone = 0u64;
                let mut gone_bytes = 0u64;
                for ((_, size), list) in stock.by.iter_mut() {
                    let before = list.len();
                    list.retain(|p| p.at.elapsed() < AGE);
                    let n = (before - list.len()) as u64;
                    gone += n;
                    gone_bytes += n * size;
                }
                stock.by.retain(|_, l| !l.is_empty());
                stock.bytes -= gone_bytes;
                COUNTS[AGED].fetch_add(gone, Relaxed);
                (stock.by.values().map(Vec::len).sum::<usize>(), stock.bytes)
            }
            None => (0, 0),
        }
    };
    let c: [u64; 10] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if c[AHEAD] == 0 && c[TAKEN] == 0 && c[LAZY] == 0 && c[AGED] == 0 {
        return;
    }
    tracing::info!(
        "copy ahead (LARP_COPY_AHEAD={}): host copies' buffers made ahead {} in {:.1} ms on the maker (longest {:.2}), \
         taken at first use {}; made at first use on the asking thread {} in {:.1} ms (longest {:.2}); \
         view ranges asked {}; parked {} ({} MB), let go unused {}, refused for the cap {}",
        u8::from(on()),
        c[AHEAD],
        c[AHEAD_US] as f64 / 1e3,
        c[AHEAD_MAX] as f64 / 1e3,
        c[TAKEN],
        c[LAZY],
        c[LAZY_US] as f64 / 1e3,
        c[LAZY_MAX] as f64 / 1e3,
        c[ASKED],
        parked,
        parked_bytes >> 20,
        c[AGED],
        c[CAPPED],
    );
}
