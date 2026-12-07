//! Instrumentation for the Tracy profiler, in one place.
//!
//! With the `tracy` feature (`larp`'s `tracy`, which turns this crate's
//! on) the process is a Tracy client: it listens on 127.0.0.1 (port 8086,
//! `TRACY_PORT` to change it) and gathers nothing until a profiler
//! (`tracy-profiler`, `tracy-capture -a 127.0.0.1`) connects. Without the
//! feature every macro and function here compiles to nothing: arguments are
//! type-checked, never evaluated.
//!
//! - [`zone!`]: a timed zone until the value is dropped, with a static name
//!   and optionally a text (`zone!("translate", "{stage} {hash}")`), made
//!   only while a profiler is connected.
//! - [`zone_fine!`]: the same in paths that run thousands of times a frame
//!   (a list call, a draw's tables): recorded only with
//!   `LARP_TRACY_FINE=1`, read once.
//! - [`location!`] and [`Zone::at`]: a zone whose name is picked at run time
//!   from a fixed set (one `location!` per name, in a `match`);
//!   [`Zone::named`]: one whose name is made at run time.
//! - [`frame_mark`], [`frame_mark_named!`]: the end of a frame (the
//!   present) and of other periodic work.
//! - [`plot!`]: a value over time.
//! - [`message!`]: a line on the timeline.
//! - [`CardRow`]: zones timed by the graphics card's clock, a row per queue.
//! - [`thread_name`]: names this thread in the profiler;
//!   [`title_thread_name`] only if it has no name yet.

#[cfg(feature = "tracy")]
#[doc(hidden)]
pub use tracy_client as __client;

/// Whether this build is a Tracy client: code that gathers figures only for
/// a plot is put under `if larp_tracy::ON`.
pub const ON: bool = cfg!(feature = "tracy") || cfg!(feature = "zonetimes");

/// Whether a profiler is connected now (always false without the feature).
#[inline(always)]
pub fn connected() -> bool {
    #[cfg(feature = "tracy")]
    {
        tracy_client::Client::is_connected()
    }
    #[cfg(not(feature = "tracy"))]
    {
        #[cfg(feature = "zonetimes")]
        return zonetimes::on();
        #[allow(unreachable_code)]
        false
    }
}

/// With `LARP_TRACY_WAIT=<seconds>`, waits until a profiler connects or
/// that long has passed: nothing is gathered before a connection, so a
/// short program (the offline translator) or the start of a run is
/// recorded only if the profiler is there first. Says so on stderr.
pub fn wait_for_profiler() {
    #[cfg(feature = "tracy")]
    {
        let Some(seconds) = std::env::var("LARP_TRACY_WAIT").ok().and_then(|v| v.parse::<f64>().ok()) else {
            return;
        };
        let started = std::time::Instant::now();
        eprintln!("tracy: waiting up to {seconds} s for a profiler on 127.0.0.1 (LARP_TRACY_WAIT)");
        while !connected() && started.elapsed().as_secs_f64() < seconds {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        eprintln!(
            "tracy: {} after {:.1} s",
            if connected() { "profiler connected" } else { "no profiler" },
            started.elapsed().as_secs_f64()
        );
    }
}

/// Whether the zones in the hottest paths are recorded
/// (`LARP_TRACY_FINE=1`, read once).
#[inline(always)]
pub fn fine() -> bool {
    #[cfg(feature = "tracy")]
    {
        use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
        // 0: not read yet, 1: off, 2: on.
        static FINE: AtomicU8 = AtomicU8::new(0);
        match FINE.load(Relaxed) {
            0 => {
                let on = std::env::var_os("LARP_TRACY_FINE").is_some_and(|v| v == "1");
                FINE.store(if on { 2 } else { 1 }, Relaxed);
                on
            }
            v => v == 2,
        }
    }
    #[cfg(not(feature = "tracy"))]
    {
        false
    }
}

/// A zone's name, file and line ([`location!`]).
#[cfg(feature = "tracy")]
pub type Location = tracy_client::SpanLocation;
/// A zone's name, file and line ([`location!`]).
#[cfg(all(not(feature = "tracy"), not(feature = "zonetimes")))]
pub struct Location;
/// A zone's name, and the time spent in it ([`zonetimes`]).
#[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
pub use zonetimes::Site as Location;

/// Without Tracy: every zone's time and count summed by name, written to
/// the file `LARP_ZONE_TIMES` names every five seconds (a measuring build,
/// `larp`'s `zonetimes` feature). Times are inclusive (a zone inside
/// another counts in both) and summed over every thread.
#[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
pub mod zonetimes {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
    use std::sync::Mutex;

    /// One zone's place: its name and what was spent in it.
    pub struct Site {
        name: &'static str,
        ns: AtomicU64,
        calls: AtomicU64,
        listed: AtomicBool,
    }

    impl Site {
        pub const fn new(name: &'static str) -> Site {
            Site { name, ns: AtomicU64::new(0), calls: AtomicU64::new(0), listed: AtomicBool::new(false) }
        }
        pub(crate) fn add(&'static self, ns: u64) {
            self.ns.fetch_add(ns, Relaxed);
            self.calls.fetch_add(1, Relaxed);
            if !self.listed.swap(true, Relaxed) {
                SITES.lock().unwrap_or_else(|e| e.into_inner()).push(self);
            }
        }
    }

    static SITES: Mutex<Vec<&'static Site>> = Mutex::new(Vec::new());

    /// Whether zones are timed (`LARP_ZONE_TIMES` set; read once, and the
    /// writer started then).
    #[inline(always)]
    pub(crate) fn on() -> bool {
        // 0: not read yet, 1: off, 2: on.
        static ON: AtomicU8 = AtomicU8::new(0);
        match ON.load(Relaxed) {
            0 => {
                let path = std::env::var_os("LARP_ZONE_TIMES");
                let on = path.is_some();
                if ON.compare_exchange(0, if on { 2 } else { 1 }, Relaxed, Relaxed).is_ok() {
                    if let Some(path) = path {
                        let _ = std::thread::Builder::new().name("larp: zone times".into()).spawn(move || write(path.into()));
                    }
                }
                on
            }
            v => v == 2,
        }
    }

    fn write(path: std::path::PathBuf) {
        use std::io::Write;
        let started = std::time::Instant::now();
        let mut last: std::collections::HashMap<&'static str, (u64, u64)> = std::collections::HashMap::new();
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let sites: Vec<&'static Site> = SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let mut rows: Vec<(&'static str, u64, u64)> = Vec::new();
            for s in sites {
                let (ns, calls) = (s.ns.load(Relaxed), s.calls.load(Relaxed));
                let before = last.insert(s.name, (ns, calls)).unwrap_or((0, 0));
                // Several sites may share a name: summed below.
                rows.push((s.name, ns - before.0.min(ns), calls - before.1.min(calls)));
            }
            let mut by: std::collections::BTreeMap<&'static str, (u64, u64)> = std::collections::BTreeMap::new();
            for (name, ns, calls) in rows {
                let e = by.entry(name).or_default();
                e.0 += ns;
                e.1 += calls;
            }
            let mut by: Vec<_> = by.into_iter().filter(|r| r.1.1 > 0).collect();
            by.sort_by(|a, b| b.1.0.cmp(&a.1.0));
            let mut text = format!("t={:.0}s", started.elapsed().as_secs_f64());
            for (name, (ns, calls)) in by.iter().take(60) {
                text.push_str(&format!("\n  {:9.2} ms/s {:9.1} calls/s  {name}", *ns as f64 / 5e6, *calls as f64 / 5.0));
            }
            text.push('\n');
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                let _ = f.write_all(text.as_bytes());
            }
        }
    }
}

/// A timed zone: from its making to its drop, on the thread that made it.
#[must_use = "a zone ends when it is dropped"]
pub struct Zone {
    #[cfg(feature = "tracy")]
    span: Option<tracy_client::Span>,
    #[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
    timed: Option<(&'static Location, std::time::Instant)>,
}

#[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
impl Drop for Zone {
    fn drop(&mut self) {
        if let Some((site, began)) = self.timed.take() {
            site.add(began.elapsed().as_nanos() as u64);
        }
    }
}

impl Zone {
    /// A zone that records nothing.
    #[inline(always)]
    pub fn off() -> Zone {
        Zone {
            #[cfg(feature = "tracy")]
            span: None,
            #[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
            timed: None,
        }
    }

    /// A zone at `location` if a profiler is connected.
    #[inline(always)]
    pub fn at(location: &'static Location) -> Zone {
        #[cfg(feature = "tracy")]
        {
            if connected() {
                return Zone {
                    span: tracy_client::Client::running().map(|c| c.span(location, 0)),
                };
            }
        }
        #[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
        if zonetimes::on() {
            return Zone { timed: Some((location, std::time::Instant::now())) };
        }
        let _ = location;
        Zone::off()
    }

    /// A zone whose name is made at run time, if a profiler is connected:
    /// for a set of names not known when this is compiled. The profiler
    /// keeps a copy of the name with every such zone.
    #[inline(always)]
    pub fn named(name: &str) -> Zone {
        #[cfg(feature = "tracy")]
        {
            if connected() {
                return Zone {
                    span: tracy_client::Client::running().map(|c| c.span_alloc(Some(name), "", "", 0, 0)),
                };
            }
        }
        let _ = name;
        Zone::off()
    }

    /// [`Zone::at`] if the fine zones are on ([`fine`]).
    #[inline(always)]
    pub fn fine_at(location: &'static Location) -> Zone {
        if fine() { Zone::at(location) } else { Zone::off() }
    }

    /// Whether the zone is being recorded (a text for it is worth making).
    #[inline(always)]
    pub fn on(&self) -> bool {
        #[cfg(feature = "tracy")]
        {
            self.span.is_some()
        }
        #[cfg(not(feature = "tracy"))]
        {
            false
        }
    }

    /// Adds `text` to the zone (formatted only if it is recorded; at most
    /// 255 bytes are kept).
    #[inline(always)]
    pub fn text(&self, text: std::fmt::Arguments<'_>) {
        #[cfg(feature = "tracy")]
        if let Some(span) = &self.span {
            let mut buffer = Text::default();
            let _ = std::fmt::Write::write_fmt(&mut buffer, text);
            span.emit_text(buffer.as_str());
        }
        #[cfg(not(feature = "tracy"))]
        let _ = text;
    }

    /// Adds a number to the zone.
    #[inline(always)]
    pub fn value(&self, value: u64) {
        #[cfg(feature = "tracy")]
        if let Some(span) = &self.span {
            span.emit_value(value);
        }
        #[cfg(not(feature = "tracy"))]
        let _ = value;
    }
}

/// A zone's text, formatted on the stack.
#[cfg(feature = "tracy")]
struct Text {
    bytes: [u8; 255],
    len: usize,
}

#[cfg(feature = "tracy")]
impl Default for Text {
    fn default() -> Self {
        Text { bytes: [0; 255], len: 0 }
    }
}

#[cfg(feature = "tracy")]
impl Text {
    fn as_str(&self) -> &str {
        // Only whole characters are put in (`write_str`).
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

#[cfg(feature = "tracy")]
impl std::fmt::Write for Text {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let room = self.bytes.len() - self.len;
        let mut take = s.len().min(room);
        while !s.is_char_boundary(take) {
            take -= 1;
        }
        self.bytes[self.len..self.len + take].copy_from_slice(&s.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

/// Type-checks format arguments the build does not use.
#[doc(hidden)]
#[inline(always)]
pub fn __unused(_: std::fmt::Arguments<'_>) {}

/// A `&'static Location` for a zone named `$name` (a string literal).
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! location {
    ($name:literal) => {
        $crate::__client::span_location!($name)
    };
}
/// A `&'static Location` for a zone named `$name` (a string literal).
#[cfg(all(not(feature = "tracy"), not(feature = "zonetimes")))]
#[macro_export]
macro_rules! location {
    ($name:literal) => {
        &$crate::Location
    };
}
/// A `&'static Location` for a zone named `$name` (a string literal).
#[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
#[macro_export]
macro_rules! location {
    ($name:literal) => {{
        static SITE: $crate::Location = $crate::Location::new($name);
        &SITE
    }};
}

/// A [`Zone`] named `$name`, with an optional text in `format!` form,
/// recorded while a profiler is connected.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        if $crate::connected() { $crate::Zone::at($crate::location!($name)) } else { $crate::Zone::off() }
    };
    ($name:literal, $($text:tt)+) => {{
        let zone = $crate::zone!($name);
        zone.text(format_args!($($text)+));
        zone
    }};
}
/// A [`Zone`] named `$name`, with an optional text in `format!` form,
/// recorded while a profiler is connected.
#[cfg(all(not(feature = "tracy"), feature = "zonetimes"))]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        $crate::Zone::at($crate::location!($name))
    };
    ($name:literal, $($text:tt)+) => {{
        if false {
            $crate::__unused(format_args!($($text)+));
        }
        $crate::Zone::at($crate::location!($name))
    }};
}
/// A [`Zone`] named `$name`, with an optional text in `format!` form,
/// recorded while a profiler is connected.
#[cfg(all(not(feature = "tracy"), not(feature = "zonetimes")))]
#[macro_export]
macro_rules! zone {
    ($name:literal) => {
        $crate::Zone::off()
    };
    ($name:literal, $($text:tt)+) => {{
        if false {
            $crate::__unused(format_args!($($text)+));
        }
        $crate::Zone::off()
    }};
}

/// [`zone!`] in a path that runs thousands of times a frame: recorded only
/// with `LARP_TRACY_FINE=1`.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! zone_fine {
    ($name:literal) => {
        if $crate::fine() { $crate::zone!($name) } else { $crate::Zone::off() }
    };
    ($name:literal, $($text:tt)+) => {
        if $crate::fine() { $crate::zone!($name, $($text)+) } else { $crate::Zone::off() }
    };
}
/// [`zone!`] in a path that runs thousands of times a frame: recorded only
/// with `LARP_TRACY_FINE=1`.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! zone_fine {
    ($($any:tt)+) => {
        $crate::zone!($($any)+)
    };
}

/// The end of a frame: the main frame mark (the present).
#[inline(always)]
pub fn frame_mark() {
    #[cfg(feature = "tracy")]
    if connected() {
        tracy_client::frame_mark();
    }
}

/// The end of one round of other periodic work, a frame set of its own
/// named `$name` (a string literal).
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! frame_mark_named {
    ($name:literal) => {
        if $crate::connected() {
            $crate::__client::secondary_frame_mark!($name);
        }
    };
}
/// The end of one round of other periodic work, a frame set of its own
/// named `$name` (a string literal).
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! frame_mark_named {
    ($name:literal) => {};
}

/// Adds `$value` (any number, taken `as f64`) to the plot named `$name` (a
/// string literal); evaluated only while a profiler is connected.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! plot {
    ($name:literal, $value:expr) => {
        if $crate::connected() {
            $crate::__client::plot!($name, ($value) as f64);
        }
    };
}
/// Adds `$value` (any number, taken `as f64`) to the plot named `$name` (a
/// string literal); evaluated only while a profiler is connected.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! plot {
    ($name:literal, $value:expr) => {
        if false {
            let _ = $value;
        }
    };
}

/// A line on the profiler's timeline, in `format!` form; formatted only
/// while a profiler is connected.
#[cfg(feature = "tracy")]
#[macro_export]
macro_rules! message {
    ($($text:tt)+) => {
        if $crate::connected() {
            $crate::__message(&format!($($text)+));
        }
    };
}
/// A line on the profiler's timeline, in `format!` form; formatted only
/// while a profiler is connected.
#[cfg(not(feature = "tracy"))]
#[macro_export]
macro_rules! message {
    ($($text:tt)+) => {
        if false {
            $crate::__unused(format_args!($($text)+));
        }
    };
}

#[cfg(feature = "tracy")]
#[doc(hidden)]
pub fn __message(text: &str) {
    if let Some(client) = tracy_client::Client::running() {
        client.message(text, 0);
    }
}

/// Names this thread in the profiler and in its Windows description, which
/// Nsight Systems, PIX's timing captures and debuggers show (Tracy sets the
/// description itself; without it the layer does). For threads the layer
/// starts.
#[inline(always)]
pub fn thread_name(name: &str) {
    #[cfg(feature = "tracy")]
    if let Some(client) = tracy_client::Client::running() {
        client.set_thread_name(name);
        return;
    }
    describe_thread(name);
}

/// Sets this thread's Windows description to `name` (nothing in host-side
/// tests off Windows).
#[cfg(not(windows))]
fn describe_thread(_: &str) {}

/// Sets this thread's Windows description to `name`.
#[cfg(windows)]
fn describe_thread(name: &str) {
    let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
    // SAFETY: the current thread's pseudo-handle and a null-terminated
    // string, which the call copies.
    unsafe {
        windows_sys::Win32::System::Threading::SetThreadDescription(
            windows_sys::Win32::System::Threading::GetCurrentThread(),
            wide.as_ptr(),
        );
    }
}

/// Names this thread in the profiler as [`thread_name`] does, but only the
/// first time it is asked on the thread and only if the thread has no
/// description yet: for the title's threads, which the layer's calls run
/// on, so a name the title gave its thread stays.
#[inline(always)]
pub fn title_thread_name(name: &str) {
    #[cfg(feature = "tracy")]
    {
        use std::cell::Cell;
        thread_local! {
            static ASKED: Cell<bool> = const { Cell::new(false) };
        }
        if ASKED.with(|a| a.replace(true)) {
            return;
        }
        if !described() {
            thread_name(name);
        }
    }
    #[cfg(not(feature = "tracy"))]
    let _ = name;
}

/// Whether this thread has a description (a name) already.
#[cfg(feature = "tracy")]
fn described() -> bool {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadDescription};
    let mut text = std::ptr::null_mut();
    // SAFETY: this thread; the system allocates the text, freed below.
    unsafe {
        if GetThreadDescription(GetCurrentThread(), &mut text) < 0 || text.is_null() {
            return false;
        }
        let named = *text != 0;
        LocalFree(text.cast());
        named
    }
}

/// A row of zones timed by a clock that is not this process's: a queue of
/// the graphics card. Zones are given whole, with their start and end by
/// that clock, once both are known; a zone begun inside another's begin
/// and end is drawn inside it.
///
/// The profiler keeps the open zones of the thread that gives them, so
/// one flight's zones are given by one thread without a break, in the
/// order the card ran them: it takes a time more than two seconds before
/// the last one given for a clock that wrapped.
pub struct CardRow {
    #[cfg(feature = "tracy")]
    context: tracy_client::GpuContext,
    #[cfg(feature = "tracy")]
    next: std::sync::atomic::AtomicU16,
}

impl CardRow {
    /// A row named `name` for a clock that reads `now` at this call and
    /// ticks every `tick_ns` nanoseconds. None without the feature or
    /// without a running client.
    pub fn new(name: &str, now: i64, tick_ns: f32) -> Option<CardRow> {
        #[cfg(feature = "tracy")]
        {
            let client = tracy_client::Client::running()?;
            let context = client.new_gpu_context(Some(name), tracy_client::GpuContextType::Direct3D12, now, tick_ns).ok()?;
            Some(CardRow { context, next: std::sync::atomic::AtomicU16::new(0) })
        }
        #[cfg(not(feature = "tracy"))]
        {
            let _ = (name, now, tick_ns);
            None
        }
    }

    /// Tells the profiler the clock reads `now` at this call: the two
    /// clocks drift apart otherwise.
    #[inline(always)]
    pub fn sync(&self, now: i64) {
        #[cfg(feature = "tracy")]
        self.context.sync_gpu_time(now);
        #[cfg(not(feature = "tracy"))]
        let _ = now;
    }

    /// The profiler's name for one end of a zone: taken up by the time
    /// given right after it, so none is ever open.
    #[cfg(feature = "tracy")]
    fn id(&self) -> u16 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    /// A zone named `name` that the card began at `at` by its clock.
    #[inline(always)]
    pub fn begin(&self, name: &str, at: i64) {
        #[cfg(feature = "tracy")]
        {
            let id = self.id();
            self.context.begin_span_alloc(name, "", "", 0, id);
            self.context.upload_gpu_timestamp(id, at);
        }
        #[cfg(not(feature = "tracy"))]
        let _ = (name, at);
    }

    /// The zone begun last and not ended ended at `at`.
    #[inline(always)]
    pub fn end(&self, at: i64) {
        #[cfg(feature = "tracy")]
        {
            let id = self.id();
            self.context.end_span(id);
            self.context.upload_gpu_timestamp(id, at);
        }
        #[cfg(not(feature = "tracy"))]
        let _ = at;
    }
}
