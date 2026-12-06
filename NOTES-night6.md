# NOTES-night6

Branch night6 (worktree .worktrees/night6) = night5 (f7de4f07e) + async3 (1fc6fa8c4), merge d07c09f45.

## Merge
- Clean textual merge (barriers.rs, draw.rs, host.rs, list.rs, queue.rs auto-merged). night5's own work in
  those files (twin-discard counts, Built pool, cardzones work hooks, host device pick, SENT_OBJECTS) does not
  record graphics-only ops into title compute lists.
- linux/gtapc.sh defaults: LARP_SUBRENDER_WORKERS=5, LARP_COMPUTE_QUEUE=1, LARP_FENCE_ON_CARD=1 (all `${VAR:-}`;
  off = LARP_SUBRENDER_WORKERS=8 LARP_COMPUTE_QUEUE=0 LARP_FENCE_ON_CARD=0).
- Build: own target dir seeded by cp -a from night5/target.
- Also merged gpu-opt4 f63d5b115 (wave64 exchange only for groups of <=64 threads; switches still off): f0865e8e1.
- upd4 (d965f8169) merge resolved (queue.rs: #1014's VecDeque `held` + async3's `Held::Run` host-queue field) and
  parked on branch night6-upd4 (937bca6e5) until k3 is done.

## Runs (Series X, 5120x1440; avg / 1% / 0.1% fps, worst ms)
| run | flags | whole run | boat gameplay |
|---|---|---|---|
| j2-nocoalesce | (night5) | 43.2 / 29.0 / 21.7, 134 | 44.6 / 34.5 / 32.6, 33 |
| k1-night6 | night6 defaults, CARD_TIMES=0 | 45.7 / 30.4 / 22.7, 73 (arrest intro +12 s) | 47.6 / 37.1 / 33.1, 31 |
- k1 vs j2: +2.5 avg, every scene up except map intro (-1.6) and the loading card; lows +1.4 / +1.0; worst 134 -> 73.
  p99 32.9 ms. Clear win: no same-build control run. No device-removed/vkd3d errors, no direct parts of compute
  lists. Visual: boat water (300-420 s, full res) surface, waves, sun glints and reflections present; cutscenes
  match j2 (shots offset by scene timing).
| k2-phases | night6 defaults, CARD_TIMES=phases | 42.9 / 29.0 / 21.6, 79 | 44.3 / 32.6 / 31.4, 35 |
| k3-w64fix | + LARP_W64_XCHG_DB=1 LARP_W64_XCHG_MERGE=1 (f63d5b115) | 46.9 / 30.9 / 23.8, 82 | 48.3 / 41.8 / 37.9, 29 |
- k2 vs j7-phases: whole +1.8 avg (41.1 -> 42.9), 1% +1.7; boat gameplay +1.9 avg, 1% flat. Frame (whole) 24.30 ->
  23.30 ms; gfx busy 21.69 -> 19.90, gfx idle 2.62 -> 3.41, compute busy 2.91. Boat gameplay: frame 22.60, gfx busy
  19.13, idle 3.47, compute 3.43 (water 1.38, g-buffer last 0.45, RT builds 0.40, water surface 0.40).
  Graphics idle in boat gameplay (last 25 windows) vs j7: behind a wait for the compute queue 1.01 (j7 0), copy queue
  0.59 (0.65), no wait 0.66 (0.52), lists of one submission 0.92 (1.09).
  Worst frame (card rows) 133.6 ms at arrest intro start: CPU side, compute 24.5 ms of it the first RT structure
  builds (18.0) + their position copies (2.6). Visual: matches k1.
- k3 vs k1: +1.2 avg, boat gameplay 1%/0.1% +4.7/+4.8, BUT WATER STILL BROKEN: boat gameplay 330 s and 390 s show no
  water surface (seabed shown dry/flat, as j6). f63d5b115 does not fix it. Not adopted. DB-alone run follows on the
  upd4 build.

## upd4 merged (2cd3a4f5d; build also has the wait-by-reason counters 8138470a1)
| k4-upd4-warmup | first boot (re-translate) | not judged |
| k4-upd4 | night6 + upd4, warm, CARD_TIMES=0 | 46.1 / 30.3 / 22.9, 63 (map intro) | 48.2 / 36.3 / 34.6, 29 |
- k4 vs k1: +0.4 avg whole, boat +0.6 avg (1% -0.8, 0.1% +1.5); jason intro -2.5 (short scene), map intro +1.1.
  p99 whole 33.0 vs 32.9, boat 27.6 vs 27.0; frames >=33.4 ms 157 vs 167; worst 63 vs 73 ms. Neutral-to-better:
  kept. No device-removed / vkd3d errors. Visual: boat water 300-420 s full res intact (surface, waves, glints);
  cutscenes match. The test segments have no pier/night boat-light shot, so #1090's mosaic fix is not exercised
  here; no dark mosaic in any water shot.
| k5-w64db | k4 build + LARP_W64_XCHG_DB=1 alone | 46.5 / 30.7 / 22.7, 61 | 47.7 / 40.8 / 38.3, 29 |
- k5 vs k4: +0.4 avg, boat 1%/0.1% +4.5/+3.7, boat avg -0.5. WATER BROKEN (no surface at 330-390 s, shots/0360.jpg):
  the DB switch alone breaks it. Both switches stay off.
| k6-upd4-phases | k4 build, CARD_TIMES=phases | 43.3 / 28.3 / 21.8, 75 | 45.0 / 31.9 / 29.5, 35 |
- k6 vs k2-phases: +0.4 avg whole, boat +0.7; lows -0.7 (1%), boat 0.1% -1.9. Frame (whole) 23.30 -> 23.11 ms, gfx busy
  19.90 -> 19.69. Water (#995): graphics phase 11 boat 4.41 -> 4.08 ms, whole 3.41 -> 3.21; compute water flat (1.38 ->
  1.41). Spikes: frames >=33.4 ms whole 235 -> 301, boat 2 -> 11, p99 34.4 -> 35.3 / 30.7 -> 31.3 (with card times on;
  without them, k4 vs k1, 167 -> 157 and p99 flat). #1014 pacing: no clear harm, watch it (revert = 09a8eb16f).
  Worst (card rows) 138.8 ms at arrest intro start (CPU side; compute 23.7 = first RT builds), as k2.

## Fence-wait investigation (task 3)
- Hypothesis "larp signals the compute fence at the end of a whole submission, not right after the producing work":
  not so. (a) A title queue Signal is marked (`late_signal`) with the host queue's fence value at the call, which is
  the signal behind the title's previous ExecuteCommandLists: the same point the console's signal stands at.
  (b) A bottom-of-pipe value write into memory any value wait has named ends its host list (`list::end_at_write`),
  and the submission puts a host fence signal behind each such list (`Host::submit` groups); a waiter on that value
  goes behind that mark (`late_met`: `mark.min(fence)`), not the flight's end. So the producing work is already
  split at the exact point; there is nothing to split further without going past the title's own sync.
- New counters (8138470a1, info line "host queue waits for the other per frame, by reason") in boat gameplay
  (k4-upd4-warmup and k6, last 25 windows): graphics behind compute 8.0 title value waits + 3.0 "shared" (a texture or
  host-copy range both touch, one writing) + 0.1 untold; compute behind graphics 2.0 title + 6.0 shared + 1.0 untold.
  Title fence waits put on the card: 0 per frame (the title orders its queues by memory value waits, not fences).
- Graphics idle 3.5 ms (boat): 0.95 behind a wait for the compute queue, 0.67 copy queue, 0.92 between lists of one
  submission, ~0.6 sent with no wait. Not exact-fixable by moving signals.
- Levers left (not done tonight): (1) WHY_SHARED is coarse: `meet` matches whole textures (no subresource), and any
  two submissions that both carry layer card copies are ordered (`!a.card.is_empty() && !b.card.is_empty()`);
  6/frame compute and 3/frame graphics waits come from it. A per-cause split of the counter is the next step, then a
  subresource-exact `meet`. (2) The title's 4 compute queues share one host compute queue, so a compute queue
  standing at a wait for graphics blocks the others' independent work (head-of-line); one host queue per title
  compute queue (NVIDIA has 8 compute-family queues) would remove it. Bigger change.

## upd4 opt-in A/Bs (vs k4-upd4, CARD_TIMES=0)
| k7-psolook | LARP_PSO_LOOKAHEAD=1 | 45.9 / 29.8 / 22.2, 95 (arrest intro) | 48.0 / 35.7 / 34.4, 30 |
- k7 vs k4: -0.2 avg, lows -0.5/-0.7, worst 63 -> 95; frames >=33.4 ms 199 vs 157. Lookahead prefetched 0 PSOs (warm
  cache). Visual matches. Not adopted.
| k8-stripes | LARP_DESCRIPTOR_STRIPES=1 | 44.9 / 28.9 / 20.6, 145 | 46.6 / 39.1 / 34.6, 33 |
- k8 vs k4: -1.2 avg, prison -1.4, boat -1.5 (1% +2.8), 0.1% -2.3, one frame >=100 ms. Visual: water intact. Not adopted.

## End state
night6 = night5 + async3 (defaults on) + gpu-opt4 f63d5b115 (switches off) + upd4 + wait-reason counters.
Best run k4-upd4: 46.1 / 30.3 / 22.9 (whole), boat gameplay 48.2 / 36.3 / 34.6. 60 fps locked is still ~13 fps away
(frame ~21.7 ms avg; GPU-bound 85 %: lighting ~5-7, water ~4.1 + 1.4 compute, post 2.0).

## k-nodrvcache: LARP_PIPELINE_DRIVER_CACHE=0 (validation, k4 build)
| k-nodrvcache | LARP_PIPELINE_DRIVER_CACHE=0 | 44.9 / 29.1 / 21.1, 90 (arrest intro +7 s) | 46.0 / 39.7 / 36.3, 34 |
- Prewarm: made 89638, blob_compiled_again_and_replaced=42 (k4: 0), drawn_from_blob 2121, drawn_compiled=0,
  created_without_blob 0. Launch -> world 47.6 s (k4 42.5, k1 151.0 = first boot of that build). In-world pipeline
  waits 0 in every scene.
- fps NOT unchanged vs k4: -1.2 avg whole, boat -2.2 (lows +3.4/+1.7), 0.1% -1.8, frames >=33.4 ms 238 vs 157, worst
  63 -> 90. One boot, so maybe noise, but it is outside the k-run spread. Visual: water intact. Not made default.
