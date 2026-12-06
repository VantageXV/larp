# night3 notes (branch night3 from gpu-night 236dc9ca7)

## h0-diag (gpu-night build, LARP_HITCH_STACKS_MS=150)
- Arrest-intro hitch caught: 433 ms at +8.8 s (frame 2643). Stacks: title-main waiting; the
  placing thread (title thread, prio 7) inside `mips::hand_out_loaded` -> `detile` ->
  `texevents::upload_memory` -> `Host::upload_buffer` -> heaps::buffer -> d3d12core/winevulkan
  (upload memory being made); all 4 place makers inside D3D12MA CreatePlacedResource (texheap.rs:199).
- Symbolizing: `nix-shell -p llvmPackages_19.llvm --run "llvm-symbolizer --obj=<larp.exe> ..."`,
  addresses = 0x140000000 + larp.exe offset.

## Changes
- mips_send: uploads into textures no drain has sent (COPY_DEST, untouched by card copies of the
  same send) go on the copy queue (LARP_MIPS_COPY_QUEUE, default on); graphics list goes behind
  the copy fence (behind_copies) and moves them COMMON -> rest. Count in the mip sends line.
- place line per second: loaded textures handed out, time, detile, upload-memory making, slowest;
  objects asked at loaded handles.
- h0 loading-card hitch stacks (frame 2111): 16 dstorage threads + placing thread + 4 makers all
  inside winevulkan at once: D3D12MA CreatePlacedResource (texheap), GetCopyableFootprints
  (mips::footprint, per subresource), and upload arena making (heaps::buffer CreatePlacedResource +
  Map). The arena making was a thundering herd: every thread that found the 32 MB arena full made
  one; all but one were let go.
- Fix (commit 2): `host::copyable_footprints` cache (by desc fields + range; mips::footprint,
  mips level plan, texevents footprints); spare upload arenas made ahead by `larp-upload-arenas`
  (LARP_SPARE_ARENAS=4), and one arena made at a time (others re-cut from it).

## Runs (LARP_CARD_TIMES=0, vs g1-gpunight 42.2 / 28.1 / 19.6, worst 623 arrest)
- h1-copyq (5dcb582, copy queue + place line): 41.6 / 26.4 / 16.1; arrest worst 65 (g1 623) but the
  loading card had 631 ms: place line showed ONE upload arena making taking 466 ms (406 textures,
  detile 467 ms of which upload memory 466 ms). Copy queue took up to 265 textures/s.
- h2-arenas (6f14c1a, + footprint cache, spare arenas): 41.9 / 27.4 / 11.9. Loading card worst 138
  (h1 631), arrest worst 77 (g1 623): the place's hitches are gone (no place over 25 ms after
  world start). Whole-run 0.1% low hit by 6 boat-gameplay frames of 100-340 ms from +300 s with no
  mip/place activity: another agent's xldump (gpu-opt3, 640% CPU) + dxc started at 10:58:34, load 18.
- h3-phases (6f14c1a) vs g2-phases: 39.8 / 25.8 / 13.6 vs 39.3 / 26.2 / 19.5. Arrest worst 98 (g2 521).
  "layer: mip handles' copies" gone from the worst frames (g2: 10.6 ms arrest, 16.6 ms loading).
  Arrest gfx idle 4.45 ms (g2 5.42). Boat gameplay again 3 CPU-side hitches (181/102/388 ms).
- h4-boatdiag (hitch stacks from frame 11000): boat hitches at +274/+303/+368 s reproducible; stacks:
  title render threads in descriptor::create_placed_srv -> placed_record -> words_for, waiting on
  VIEWS (descriptor.rs shape_number / Views::entry); the holder inside Views::entry in ntdll heap
  code (ntdll+0x59065). g1/g2/h1 had no such hitches; h2/h3/h4 (commit 2) all do.
- h5-nospares: LARP_SPARE_ARENAS=0 + timing log in Views::entry (>20 ms) to split the cause.
- h5-nospares (LARP_SPARE_ARENAS=0): boat hitches still there (187, 292 ms), so the spare arenas
  are not the cause. Views::entry timing: 32.8 / 63.7 / 128.2 / 249.1 ms at 524289 / 1048577 /
  2097153 / 4194305 entries (free 0): the `list` Vec doubling under the VIEWS lock. The table grows
  by ~4 M entries (~128 B each, ~0.5 GB) in 6 min and never frees: a leak of table entries.
- Fix (2f53e2e): the table in 64K-entry pages that never move (push never copies), and a warn at
  each power of two with the kinds of the last 4096 entries + the last view, to find the leak.
- h6-paged (2f53e2e) vs g1: 42.6 / 28.4 / 20.6 (g1 42.2 / 28.1 / 19.6); worst 83 ms (arrest, g1 623);
  no frame >= 100 ms after world start (loading card 149). Boat gameplay 44.0 / 35.3 / 34.1 (g1 43.7 /
  34.6 / 31.6), worst 30 ms. The views table did not reach 65536 entries this run (no warn line): the
  table leak (4 M entries in h5) is intermittent; its cause is not found yet. The warn line will
  name the kind of view on the next run that leaks.
- Visual: side-by-sides h1, h6 vs g1 match; full-res shots (prison 90 s, boat 210 s) have every
  texture present and nothing popping.

## Not done: copy-queue waits (task 3)
- Every one of the ~9 waits a frame is real: the copy queue has not reached the signal when the
  submission is sent ("host submissions put behind it 9.0, of them 9.0 it had not reached"). Each
  submission's lists read the fed heap bytes that its own copies write, so one wait a frame is not
  exact. Merging copies across gaps would write gap bytes: not exact either. The exact options left
  are (a) the fed heap's ~4,200 small copies on the graphics queue (no cross-queue wait, but they
  take graphics time) or (b) one compute scatter-copy dispatch per send. Both need a boot to judge
  against ~0.6 ms of idle a frame (g2: gfx idle 2.9 ms/frame, about 1.1 ms of it the timestamps').
