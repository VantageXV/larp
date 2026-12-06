# night4 notes: night3 + upd2 + gpu-opt3

## Merge
- night4 = night3 (d602b061c) + upd2 (796637582, clean merge) + gpu-opt3 (75c7d2745).
- Conflicts (gpu-opt3): larp-shader opt.rs `merge()` (kept upd2's shared `no_buf_stores` for
  FIXED|BARRIERS, added gpu-opt3's layout positions for table_near); lib.rs SWITCHES (both new
  switches, LARP_SHADER_TABLE_NEAR + LARP_W32_BARRIER_OPT). night3's host.rs/mips.rs/texevents.rs/
  descriptor.rs/perf_flags.rs merged cleanly with upd2.
- Build ok (4 min, seeded target); `cargo test -p larp-shader --release`: 17 passed, 2 ignored.

## Runs (LARP_CARD_TIMES=0)
- i1-night4 (e7c7a6497) vs h6-paged: 42.3 / 28.0 / 20.2 (h6 42.6 / 28.4 / 20.6), worst 75 ms arrest
  intro +9.6 s (h6 83), 0 pipeline waits in it. Boat gameplay 43.6 / 35.6 / 32.8 (h6 44.0 / 35.3 /
  34.1), worst 32. Within noise: upstream + PRs neither win nor lose. Re-translation: world started
  800 s after launch; menu prewarm finished 26 s before the world (created_without_blob=25915),
  pipe wait 2 ms over the run, so no rerun needed.
- Visual i1 vs h6: side-by-side matches scene for scene; prison face/skin, light shafts, boat water,
  sun glint, sky/clouds, HUD all match; no black/NaN pixels seen. Views-table warn: did not fire.
- i2-tablenear (LARP_SHADER_TABLE_NEAR=1000, re-translated; world 851 s after launch, prewarm done
  26 s before it) vs i1: 42.1 / 28.6 / 21.4 (i1 42.3 / 28.0 / 20.2); prison 49.3 vs 49.8 avg, boat
  gameplay 43.5 / 38.5 / 31.9 vs 43.6 / 35.6 / 32.8, boat cutscene 37.3 vs 37.4. No avg win anywhere
  past noise (lighting/water scenes flat or -0.5): the register cut does not turn into fps on the
  5090. NOT made the default. Worst 111 ms arrest +10 s (CPU side, cut with a texture burst).
  Full-res shots (SHOT_WIDTH=iw) of prison/boat clean.
- i3-phases (night4, no table_near) vs h3-phases / g2-phases: 40.3 / 27.1 / 19.5 (h3 39.8 / 25.8 /
  13.6, g2 39.3 / 26.2 / 19.5); worst 98 ms after world (boat gameplay; h3 388, g2 521). Boat gameplay
  41.2 / 33.1 / 29.4. Average frame (whole run) 24.8 ms: gfx busy 22.2 (90% GPU-bound), idle 2.6;
  lighting 7.95, water 3.86, post 1.97, phase 67 0.90, trees 0.63; boat gameplay lighting 6.08 +
  water 5.47. Phase deltas vs h3 all within +-0.4 ms. Run's worst 134 ms at the loading-card ->
  arrest cut: CPU/other side (gfx busy 8.6 ms, no pipeline waits).
- Views-table growth warning: fired in none of i1/i2/i3 (table stayed < 65536); leak not seen again.
