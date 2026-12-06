# NOTES-night5

Branch night5 (worktree .worktrees/night5) = night4 + upd3 (4397b6b95) + prof (d89ecaa94).

## Merge
- upd3 conflicts: descriptor.rs `Views::entry` (night4's timing/growth diagnostics now wrap
  upd3's `entry_kept`/ownerless cap; `entry_now` = upd3's `entry_made`), host.rs (both sides
  kept: `copyable_footprints` cache + `SentOnce`). prof merged clean.
- `LARP_HEAP_COALESCE_GAP` default 512 -> 0 (exact: touching/overlapping writes only);
  `=512` is the opt-in.

## Layer items (NOTES-prof)
- a. Depth twins: twins exist because PC D3D12 forbids ALLOW_UNORDERED_ACCESS together with
  ALLOW_DEPTH_STENCIL (and NVIDIA has no storage-image depth formats), while the console title
  writes its depth through UAVs. No view can give a UAV over a depth-stencil resource, so the
  twin itself cannot be dropped; only its copies. Copies are already skipped when the barrier
  comes from/goes to LAYOUT_UNDEFINED. New: count of twin copies whose title barrier carries
  D3D12_TEXTURE_BARRIER_FLAG_DISCARD (log line "depth twins: title barriers asking a copy"),
  and `LARP_TWIN_DISCARD=1` skips those copies (contents undefined after a discard barrier,
  D3D12 enhanced-barriers spec; GDK enhanced-barriers.md).
- b. Merging back-to-back title Barrier calls: not done. Exact merging needs deferring each
  call to the next command of any kind (draw, dispatch, copy, clear, resolve, query, indirect,
  close, and the layer's own twin copies/clamp passes, which sit between calls), plus a flush
  when two calls name the same texture subresource (layout transitions in one
  VkDependencyInfo are unordered). Many flush sites for ~0.1 ms: skipped as not easy.

## Startup crash from upd3 (fixed)
- j1-night5 first boot (runs/j1-night5-crash): title int3 at image+0x31f50 ~10 s in, under
  larp::hooks::global_table_bound_gfx (the title's own check in its first global-table bind).
  Cause: upstream 151d91fa9 reserves a 512 MiB "low-4GiB cushion" before device creation (AMD
  OOM fix); it moved the title's low pools up by 512 MiB (graphics heap 0x18830000 ->
  0x38830000). Now opt-in `LARP_LOW4G_CUSHION=1`, set by linux/run.sh on AMD only (fe5b99263).

## Runs (Series X, 5120x1440, LARP_CARD_TIMES=0; avg / 1% / 0.1% fps, worst ms; boat gameplay same)
| run | flags | whole run | boat gameplay |
|---|---|---|---|
| i1-night4 | (night4) | 42.3 / 28.0 / 20.2, 75 | 43.6 / 35.6 / 32.8, 32 |
| j1-night5 | defaults (coalesce on, gap 0) | 42.6 / 19.6 / 15.8, 174 | 44.1 / 19.4 / 17.6, 59 |
| j2-nocoalesce | LARP_HEAP_COALESCE=0 | 43.2 / 29.0 / 21.7, 134 | 44.6 / 34.5 / 32.6, 33 |
| j3-gap512 | COALESCE=1, GAP=512 | 43.0 / 20.1 / 15.9, 108 | 45.0 / 20.6 / 18.6, 59 |
- #936's coalescer (either gap) puts ~1 frame/s at ~50 ms (aperiodic; p99 51 vs 28 ms) and sends
  no fewer heap copies (25.1/frame either way). Adopted LARP_HEAP_COALESCE=0 in gtapc.sh.
- j1 depth-twin counts: copies into unordered 32768 (0 with DISCARD), out of it 80611 (0 with
  DISCARD). The title never sets the discard flag at these barriers: LARP_TWIN_DISCARD is a
  no-op here, left off, not benched.
| j4-slotblocks | LARP_OPT_SLOT_BLOCKS=1 | 43.4 / 28.1 / 20.2, 74 | 45.5 / 35.1 / 32.7, 34 |
| j5-titlemem | LARP_TITLE_MEMORY=title | 43.4 / 29.6 / 21.2, 61 | 45.2 / 42.0 / 35.0, 30 |
- j4 vs j2: noise (avg +0.2, 1%/0.1% -1.0/-1.5). Not adopted.
- j5 vs j2: whole run neutral (+0.2 / +0.6 / -0.4); boat gameplay 1% low +7.6 but other scenes
  -0.5..-4. Full-res shots (water 390 s, diner 60 s): no streaming/LOD difference visible. Mixed,
  one run: not adopted (a candidate for a repeat).
| j6-w64xchg | gpu-opt4: LARP_W64_XCHG_DB=1 LARP_W64_XCHG_MERGE=1 | 44.9 / 29.8 / 22.1, 64 | 47.4 / 37.1 / 33.1, 31 |
- j6 vs j2: +1.7 avg whole run, boat gameplay +2.7, prison -0.1 (flat). VISUAL REGRESSION: boat
  gameplay water has no surface at 330 s and 390 s (seabed shown flat, no waves/reflections;
  full-res shots j6-w64xchg/shots/0330.jpg, 0390.jpg vs j2-nocoalesce). The gain is suspect
  (water work missing). Not adopted; gpu-opt4 merged (7486a9fbc) with both switches off.
  Prison lighting looked unchanged at 90 s.

## Final phases run j7-phases (night5 defaults: coalescer off, gap 0, no cushion) vs i3-phases
- whole run 41.1 / 27.4 / 21.4, worst 60 ms (i3: 40.3 / 27.1 / 19.5, worst 98). Boat gameplay
  42.4 / 32.8 / 31.1, worst 34 (i3: 41.2 / 33.1 / 29.4, worst 98). Prison 47.4 (flat).
- Average frame 24.30 ms: gfx busy 21.69 (89 %), idle 2.62; CPU: title execute 8.73, larp prep
  3.62, card wait 2.79. GPU top: lighting 7.35, water 3.87, idle between lists 2.62, post 1.97,
  phase 67 0.93, trees 0.63, phase 36 0.55, phase 71 0.52, RT builds 0.46, depth twins 0.45.
- Worst frame (card rows): 173.8 ms at arrest intro start, CPU side (gfx busy 8.6 ms). After
  that: boat cutscene 54.7 (phase 58 13.7 + lighting 11.0), prison 50.8 (lighting 12.9 +
  phase 58 11.4).
- Visuals: water and prison lighting match j2 and i1. No regressions.
