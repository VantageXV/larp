//! Host copies' buffers as ranges of a few large buffers
//! (`LARP_COPY_SUBALLOC`; on by default since c8, `=0` off).
//!
//! A title buffer's host copy (`crate::shadow`) was a buffer of its own,
//! made through vkd3d-proton at its first use, on the asking thread
//! (`crate::copyahead` makes some ahead): one `Create*Resource` per copy,
//! each taking vkd3d's allocator lock, and now and then a new block of the
//! driver's memory under it (the 11 ms makings of the hand-off frame). Here
//! the small copies of the three kinds `crate::copyahead` parks (a buffer
//! object's uploaded copy, a copy of memory the GPU owns, a mirrored copy
//! in the PC's memory) are instead a range of a chunk: a buffer of
//! [`chunk_bytes`] made with the very call the copy's own would have been
//! made with (same function, pool, heap, flags and initial state), so the
//! range is what a buffer of the copy's own would be, at an offset. A
//! copy's first use then makes nothing: it takes the next range of its
//! kind's chunk. The next chunk is made ahead on a maker thread once half
//! the current one is handed out.
//!
//! What stays exactly as it was:
//! - Contents: ranges are handed out once and never again (no free list).
//!   A chunk is committed, so zeroed, and each range of it is first seen by
//!   its copy, as a new committed buffer is. A chunk's memory goes when the
//!   last holder of the chunk (copies, the views of them, the lists that
//!   keep them) lets go: COM's count, as for a copy's own buffer, so no
//!   range is reused while anything may still read it.
//! - Places: every range begins on [`ALIGN`] bytes (3 x 64 KiB), a multiple
//!   of 256 (constant views), 512 (placed texture footprints), 16 (raw
//!   views) and of every typed element's size (1, 2, 4, 8, 12, 16): a view
//!   on an element of the copy's own buffer is on an element of the chunk,
//!   and one off its elements is off them too. A range has the bytes the
//!   copy's own buffer would have (its size on 64 KiB), and the copy's
//!   views are bounded by its end, not the chunk's
//!   (`crate::shadow::Shadow::host_shape`).
//! - Barriers: copies' buffers carry no per-resource state in the layer
//!   (they start common and decay, and the layer orders them with UAV and
//!   global barriers); on the host (vkd3d-proton) a buffer's barriers are
//!   memory barriers whatever range they name.
//!
//! Only copies under [`MOST`] bytes are ranges (a mirrored copy of 1 MiB or
//! more has a side in the card's memory, `crate::shadow`'s `card_for`, which
//! offsets as its CPU's side does); larger ones are made as before.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

use crate::copyahead::Kind;

/// Where ranges begin: 192 KiB, the least multiple of 64 KiB that 12 (and
/// 1, 2, 4, 8, 16, 256 and 512) divides.
pub(crate) const ALIGN: u64 = 3 << 16;

/// Copies under this many bytes are ranges: `crate::shadow`'s `CARD_LEAST`.
pub(crate) const MOST: u64 = 1 << 20;

/// A copy's range: the chunk, where the range begins in it, and for a
/// mirrored copy the CPU's mapping of the range's first byte.
pub(crate) struct Range {
    pub(crate) buffer: ID3D12Resource,
    pub(crate) base: u64,
    pub(crate) data: *mut u8,
}

/// Whether host copies are ranges of chunks (`LARP_COPY_SUBALLOC`, on unless `0`).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_COPY_SUBALLOC")
            .map_or(true, |v| !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false" | "no"));
        tracing::info!(
            on,
            chunk_mb = chunk_bytes() >> 20,
            most_kb = MOST >> 10,
            "copy suballoc: host copies under the size as ranges of large buffers (LARP_COPY_SUBALLOC)"
        );
        on
    })
}

/// A chunk's bytes (`LARP_COPY_SUBALLOC_MB`, 64 by default, at least 4).
fn chunk_bytes() -> u64 {
    static BYTES: OnceLock<u64> = OnceLock::new();
    *BYTES.get_or_init(|| {
        std::env::var("LARP_COPY_SUBALLOC_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(64).max(4) << 20
    })
}

/// Whether a copy of `kind` and `size` bytes is a range ([`take`]): then
/// `crate::copyahead` parks no buffer for it.
pub(crate) fn serves(size: u64) -> bool {
    on() && size > 0 && size < MOST
}

struct Chunk {
    buffer: ID3D12Resource,
    data: *mut u8,
    bytes: u64,
    used: u64,
}

// SAFETY: D3D12 resources are free-threaded; `data` is a mapping that
// stands while the buffer does (shared chunks are mapped whole, for good).
unsafe impl Send for Chunk {}

#[derive(Default)]
struct Kinds {
    current: Option<Chunk>,
    /// Made ahead by the maker, taken when `current` has no room.
    next: Option<Chunk>,
    /// The maker was asked for `next` and has not put it yet.
    asked: bool,
}

static KINDS: [Mutex<Kinds>; 3] = [const { Mutex::new(Kinds { current: None, next: None, asked: false }) }; 3];

/// Since the last line: ranges handed out and their bytes, bytes left
/// between ranges by [`ALIGN`], chunks made ahead by the maker, chunks made
/// on the asking thread (none ahead), and the µs of those.
static COUNTS: [AtomicU64; 6] = [const { AtomicU64::new(0) }; 6];
const RANGES: usize = 0;
const BYTES: usize = 1;
const GAPS: usize = 2;
const AHEAD: usize = 3;
const LAZY: usize = 4;
const LAZY_US: usize = 5;
/// Chunks made since the start, and their bytes.
static MADE: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// A chunk of `kind`, made as the copy's own buffer would be.
fn make(kind: Kind) -> Option<Chunk> {
    use crate::hostmem::Pool;
    let host = crate::host::host()?;
    let bytes = chunk_bytes();
    let (buffer, data) = match kind {
        Kind::Uav => (host.uav_buffer(Pool::Copies, bytes)?, std::ptr::null_mut()),
        Kind::Owned => (host.owned_title_buffer(bytes, None)?, std::ptr::null_mut()),
        Kind::Shared => host.shared_buffer(Pool::Copies, bytes)?,
    };
    crate::host::name(&buffer, || format!("host copies' chunk ({kind:?}, {} MB)", bytes >> 20));
    MADE[0].fetch_add(1, Relaxed);
    MADE[1].fetch_add(bytes, Relaxed);
    Some(Chunk { buffer, data, bytes, used: 0 })
}

fn maker() -> Option<&'static std::sync::mpsc::Sender<Kind>> {
    static MAKER: OnceLock<Option<std::sync::mpsc::Sender<Kind>>> = OnceLock::new();
    MAKER
        .get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<Kind>();
            std::thread::Builder::new()
                .name("larp-copy-chunks".into())
                .spawn(move || {
                    while let Ok(kind) = rx.recv() {
                        let made = make(kind);
                        let mut k = KINDS[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
                        k.asked = false;
                        if let Some(chunk) = made {
                            COUNTS[AHEAD].fetch_add(1, Relaxed);
                            if k.next.is_none() {
                                k.next = Some(chunk);
                            }
                        }
                    }
                })
                .ok()
                .map(|_| tx)
        })
        .as_ref()
}

/// The range for a copy of `kind` and `size` bytes (its size on 64 KiB),
/// if copies are ranges and one this small is ([`serves`]); `None`: the
/// copy makes its own buffer as before.
pub(crate) fn take(kind: Kind, size: u64) -> Option<Range> {
    if !serves(size) {
        return None;
    }
    let mut k = KINDS[kind as usize].lock().unwrap_or_else(|e| e.into_inner());
    let fits = |c: &Chunk| c.used.next_multiple_of(ALIGN) + size <= c.bytes;
    if !k.current.as_ref().is_some_and(fits) {
        // The chunk ahead, else one made here (the first of the kind, or
        // the maker behind). The old one goes with its last holder.
        let chunk = match k.next.take() {
            Some(next) => next,
            None => {
                let began = std::time::Instant::now();
                let made = make(kind)?;
                COUNTS[LAZY].fetch_add(1, Relaxed);
                COUNTS[LAZY_US].fetch_add(began.elapsed().as_micros() as u64, Relaxed);
                made
            }
        };
        k.current = Some(chunk);
    }
    let chunk = k.current.as_mut()?;
    let base = chunk.used.next_multiple_of(ALIGN);
    COUNTS[GAPS].fetch_add(base - chunk.used, Relaxed);
    chunk.used = base + size;
    let range = Range {
        buffer: chunk.buffer.clone(),
        base,
        data: if chunk.data.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: inside the chunk's whole mapping (`fits`).
            unsafe { chunk.data.add(base as usize) }
        },
    };
    COUNTS[RANGES].fetch_add(1, Relaxed);
    COUNTS[BYTES].fetch_add(size, Relaxed);
    // Past half: the next one made ahead.
    let half = chunk.used * 2 >= chunk.bytes;
    if half && k.next.is_none() && !k.asked {
        k.asked = true;
        drop(k);
        if let Some(tx) = maker()
            && tx.send(kind).is_err()
        {
            KINDS[kind as usize].lock().unwrap_or_else(|e| e.into_inner()).asked = false;
        }
    }
    Some(range)
}

/// The window's line (`crate::copyahead::line`), when anything was handed
/// out or made.
pub(crate) fn line() {
    if !on() {
        return;
    }
    let c: [u64; 6] = std::array::from_fn(|i| COUNTS[i].swap(0, Relaxed));
    if c[RANGES] == 0 && c[AHEAD] == 0 && c[LAZY] == 0 {
        return;
    }
    tracing::info!(
        "copy suballoc (LARP_COPY_SUBALLOC=1): host copies as ranges {} ({:.1} MB, {:.1} MB between ranges for their \
         places); chunks made ahead {}, on the asking thread {} in {:.1} ms; chunks made since the start {} ({} MB)",
        c[RANGES],
        c[BYTES] as f64 / 1048576.0,
        c[GAPS] as f64 / 1048576.0,
        c[AHEAD],
        c[LAZY],
        c[LAZY_US] as f64 / 1e3,
        MADE[0].load(Relaxed),
        MADE[1].load(Relaxed) >> 20,
    );
}
