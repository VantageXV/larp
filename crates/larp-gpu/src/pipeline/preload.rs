//! The listed shaders translated before the listed pipelines are queued
//! (`crate::shader_cache::preload_containers`'s work), on many threads.
//!
//! One thread translated the 19,052 containers of a whole list in 283 s
//! after a translator change (a merge that touches `larp-shader`), the
//! warm start's cache reads in 5 s, with the title held throughout. Every
//! translation is independent, and the cache is content-addressed and
//! written atomically, as the pipeline workers already use it from many
//! threads at once; so the containers are shared out among
//! [`threads`] threads, each taking the next one not taken.
//!
//! Kept out of `crate::shader_cache`, whose source is part of every
//! translation's key there: a change to this file does not translate
//! anything again.
//!
//! `LARP_SHADER_PRELOAD=0` skips it, as before (each pipeline translates
//! its shaders as the list queues it); `LARP_SHADER_PRELOAD_THREADS=<n>`
//! sets the threads (`1`: one, as before).

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Translates every container through `crate::shader_cache::host_shader`.
/// Returns (containers, translated, failed).
pub(crate) fn containers<'a>(containers: impl Iterator<Item = &'a [u8]>) -> (u64, u64, u64) {
    if std::env::var_os("LARP_SHADER_PRELOAD").is_some_and(|v| v == "0") {
        return (0, 0, 0);
    }
    let began = std::time::Instant::now();
    let containers: Vec<&[u8]> = containers.collect();
    let translated = AtomicU64::new(0);
    let failed = AtomicU64::new(0);
    let one = |container: &[u8]| match crate::shader_cache::host_shader(container) {
        Ok(_) => {
            translated.fetch_add(1, Ordering::Relaxed);
        }
        Err(e) => {
            if failed.fetch_add(1, Ordering::Relaxed) < 5 {
                tracing::warn!(error = %e, "shader preload: a container did not translate");
            }
        }
    };
    // The first on this thread: what every translation's key reads once
    // (the translator's build hash, the host's view limits) is settled
    // before the others start.
    if let Some(first) = containers.first() {
        one(first);
    }
    // The longest first: one translation can take ten seconds and more,
    // and one of those taken last holds the load with every other thread
    // done. A container's length stands in for its work.
    let mut rest: Vec<&[u8]> = containers.get(1..).unwrap_or(&[]).to_vec();
    rest.sort_by_key(|c| std::cmp::Reverse(c.len()));
    let rest = rest.as_slice();
    let next = AtomicUsize::new(0);
    let take = || {
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(container) = rest.get(at) else { break };
            one(container);
        }
    };
    let threads = threads().min(rest.len());
    let mut started = 0usize;
    if threads > 1 {
        std::thread::scope(|scope| {
            for i in 0..threads {
                let mut builder = std::thread::Builder::new().name(format!("larp-shader-preload-{i}"));
                if let Some(stack) = super::make::worker_stack() {
                    builder = builder.stack_size(stack);
                }
                match builder.spawn_scoped(scope, take) {
                    Ok(_) => started += 1,
                    // Those left go to the threads that did start, or below.
                    Err(e) => tracing::warn!(error = %e, "shader preload: a thread was not started"),
                }
            }
        });
    }
    // One thread asked for, or none started: this one takes what is left.
    take();
    let (translated, failed) = (translated.into_inner(), failed.into_inner());
    let seen = containers.len() as u64;
    tracing::info!(
        containers = seen,
        translated,
        failed,
        threads = started.max(1),
        ms = began.elapsed().as_millis() as u64,
        "shaders: every container the list names, translated before any pipeline is queued"
    );
    (seen, translated, failed)
}

/// The host's logical processors less two (the title's held thread and the
/// one feeding its watchdog keep a core each), at least one;
/// `LARP_SHADER_PRELOAD_THREADS` wins.
fn threads() -> usize {
    let asked = std::env::var("LARP_SHADER_PRELOAD_THREADS").ok().and_then(|v| v.trim().parse::<usize>().ok());
    threads_for(asked, std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get))
}

fn threads_for(asked: Option<usize>, logical: usize) -> usize {
    match asked {
        Some(n) => n.clamp(1, 256),
        None => logical.saturating_sub(2).max(1),
    }
}

#[cfg(test)]
mod tests {
    use super::threads_for;

    #[test]
    fn threads_leave_two_cores_and_follow_the_switch() {
        assert_eq!(threads_for(None, 16), 14);
        assert_eq!(threads_for(None, 2), 1);
        assert_eq!(threads_for(None, 1), 1);
        assert_eq!(threads_for(Some(1), 16), 1);
        assert_eq!(threads_for(Some(0), 16), 1);
        assert_eq!(threads_for(Some(4), 16), 4);
    }
}
