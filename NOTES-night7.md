# NOTES-night7

Branch night7 (worktree .worktrees/night7) = sunfix (8dd7f4b76) + upd5 (32ebb5cfc, #1230 still reverted: the cause
of the black u1-u3 shots was not settled, display mode changed in between) + LARP_SHADER_PRELOAD=0 default in
gtapc.sh (#1219's serial preload: +9 s warm, ~5 min cold, no fps) + pcfull (8b5dcf87d). Clean merges, no conflicts.
Build: target cp -a from sunfix, niced -j 8, ok (7m23s). See NOTES-upd5.md for what upd5 merged/skipped.

## Runs (Series X, 5120x1440, CARD_TIMES=0; avg / 1% / 0.1% fps, worst ms)
| run | whole run | boat gameplay | >=33.4 ms | p99 | launch->world |
|---|---|---|---|---|---|
| s9-sunfix | 43.3 / 27.4 / 19.2, 68 | 44.9 / 36.6 / 31.1, 33 | 320 | 36.4 | - |
| n7a-night7 (first boot of build) | 43.3 / 27.7 / 20.3, 150 (arrest intro +12 s) | 44.7 / 36.5 / 31.2, 34 | 314 | 36.1 | 179.5 s |
| n7b-night7 (warm) | 43.3 / 28.2 / 20.6, 91 (arrest intro +16 s) | 44.7 / 34.1 / 29.6, 42 | 288 | 35.5 | 43.1 s |
- n7b vs s9: whole avg +0.1, 1% +0.7, 0.1% +1.4, fewer >=33.4 ms frames (288 vs 320); boat gameplay avg -0.2, 1% -2.5,
  0.1% -1.6, worst 33 -> 42; map intro +1.0, jason intro 1% +3.7. Overall neutral: the upd5 + pcfull gains measured on
  the wrong-lighting base (+0.5 vs k4) do not show on the sunfix base. Pipeline waits 32 ms over the run (s9: 1).
- Sun/visual: boat cutscene 0150-0240 faces and clothes sunlit as s9-sunfix; boat water 0360 identical (surface,
  glints, bridge). play.log says "hold 1000000 views"; bg-windows loaded; no device-removed.
