# NOTES-upd5

Branch upd5 (worktree .worktrees/upd5) = night6 (43c5049da) + larp-gh/main (ab2b8f9cc) + open larp PRs below.
Build: target seeded by cp -a from night6/target; `nice -n 19 taskset -c 24-31 linux/build.sh -- -j 8`.

## larp-gh/main merge (c5031fe5b)
New since upd4: 0ef11a7f9, 19aaf0c2c (#915), 8c3374745 (#1096, already in), 5ecd196a1 (#809), 6686d2417 (#805),
4775a5770 (#778), 33d3e0e49 (#768), bd8605291 (#911), a398502ab (#939), b2e41355f (#940), 0d9d55ffa (#1127), DXC jobs,
input/controls/FG/MFG/upscaler/docs commits. Defaults unchanged for us (no upscaler, no FG, no reflex).
Conflicts:
- apps/larp/build.rs: upstream's parallel dxc job list now carries our per-job defines (view heap size, wide tiles).
- pipeline/make.rs + created.rs: 0ef11a7f9 (LARP_KEEP_DRAWN_PIPELINES, drawn-pipelines.txt) is the same idea as our
  71e30293c (drawn set made at start, blobs verified) and writes the same file: ours kept, upstream's copy removed
  (its env var does nothing here). #915's opt-in `keep_graphics_pipelines` kept and folded into our keep condition.
- d3d12x.rs exports (both), lib.rs exports (both), dlss.rs (both lines), mips.rs (comment), env docs (both; our
  ultrawide note kept), locales/en.json (JSON 3-way: upstream + our fov strings).

## PRs merged (one merge commit each)
#1161 copy fence signalled right after uploads | #1230 skip untouched empty lists | #1200 halves/query idle gates |
#1202 RT map RwLock | #1188 stencil-twin footprints cached | #1183 fault scratch reuse | #1197 single staged retirement
no alloc | #1236 staged retirement reserve | #1225 refused shape cache | #1212 cap retained descriptor bitmaps |
#1227 byte-budget recycled draw states | #1194 idle title-memory copy candidates | #1169 thread-local table layouts |
#1229 recording hot paths (conflict draw.rs bind: kept cardzones::work_call; tests both) | #1240 one cached recipe at a
time (conflict make.rs listed(): visit_list around our drawn-set marking + quad foresee; list() kept for precompile) |
#1219 translate listed shaders before queueing (LARP_SHADER_PRELOAD=0 turns off) | #1198 cascade UINT SRV fix (changes
replacement shader 191ecaed66eea3b1 only: no global re-translate) | #867 drive mask / fread | #959 queue suspend/resume |
#1165 detiling part only (4-row detile kernel, texture worker pool LARP_TEXTURE_WORKERS) | pcfull d5077bf7e test fix.

## PRs skipped
- #1165 sync part: its pending-signal fence ordering duplicates night6's LARP_FENCE_ON_CARD (late_fence_on_card) and
  its lock-free value-watch snapshot replaces our poll_with_yield watch; 22 conflict hunks in queue.rs/host.rs. FG,
  swapchain buffer count (2->3/4) and FG async compute not taken.
- #1173 integration: not on current main, 102 conflict hunks over 23 files. Its components we lacked: #424 (59 hunks),
  #644 (50; also x86-64-v3 + fat LTO, slow builds), #481 (31, startup only), #526 (28, xmem/audio), #645 (RT scoped UAV
  barriers already in night6; rest FG pacing/waitable swapchain/twin batching vs our twin work), #525 (staging arena caps
  vs our spare arenas; copy gating). Already in night6: #608 #615 #763 #825 #995 #1066 #1067 #1070 #1090 etc.
- #1209 / #1211: RAM-only index/shape compaction (BTreeMap hash index), conflicts our paged views list.
- #1162: RAM floor; no-op on this 188 GB host except a RAM query per new copy.
- #1234: NVIDIA LUT PSO workaround is opt-in and native-Windows only: no-op under Wine.

## Runs
| run | flags | whole run (avg / 1% / 0.1% fps, worst ms) | boat gameplay | launch->world |
|---|---|---|---|---|
| k4-upd4 | reference | 46.1 / 30.3 / 22.9, 63 (map intro); >=33.4 ms: 157; p99 33.0 | 48.2 / 36.3 / 34.6, 29 | 42.5 s |
| u1-upd5 | first boot (warm-up) | not judged | | 446 s (#1219 serial preload: 19079 containers, 407 s) |
| u2-upd5 | warm | 46.6 / 30.5 / 22.1, 77 (arrest intro +5 s); >=33.4: 149; p99 32.8 | 48.9 / 40.4 / 34.9, 32 | 51.8 s (preload 13.6 s) |
| u3-upd5 | warm, repeat | 46.3 / 30.1 / 22.7, 68; >=33.4: 177; p99 33.2 | 48.6 / 42.9 / 35.7, 29 | 52.1 s |
| u4-no1230 | upd5 with #1230 reverted (1fa7d9e75) | 44.4 / 28.7 / 19.2, 119; >=33.4: 266; one >=100 ms | 46.6 / 35.4 / 33.1, 83 | 52.8 s |
- u2/u3 vs k4: +0.2..0.5 avg whole, boat avg +0.4..0.7, boat 1% +4..6.6; whole 0.1% -0.2..-0.8; worst 63 -> 68..77.
  Neutral-to-slightly-better. No device-removed / vkd3d errors in play.log.
- #1219 costs ~5 min on a first boot of a build whose shader cache is cold (serial translation before queueing,
  k4 warm-up was 157 s); +9 s warm. LARP_SHADER_PRELOAD=0 restores the old order. Candidate to drop.
- VISUAL NOT VERIFIED: the X screen was 1920x1080 (HDMI-A-1) during u1-u3 and the grabbed window (1924x1058) was
  pure black (mean 0) in every u1-u3 shot, while other builds' shots in that period (w1-dbmerge, w2-merge) show the
  letterboxed picture. #1230 (skip untouched lists, interacts with #1229's per-list pipeline-keep dedup) was reverted
  as the top suspect (u4). In u4 the window was 5112x1406 again and shots have content (mean 0.06 / 0.56), so the
  display mode changed between runs: black-vs-#1230 is NOT settled. u4's lower numbers coincide with the display
  change / stop request: not judged. The coordinator then stopped all boots (sun-light-on-characters regression
  hunt between c1-cq and k1-night6). Not done: side-by-side visual check, larp-gpu lib tests (host-target cargo test
  does not compile: windows-future needs the msvc target).
- gtapc-bench.sh now grabs the largest 'larp ' window and logs the window list in events.txt.
