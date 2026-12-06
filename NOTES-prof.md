# prof: exact per-program GPU cost in lighting and water (night4 base)

## Diagnostic (LARP_CARD_TIMES=1 only)
Full mode summed by mark name only (heaviest 40 over all phases) with no counts.
Added (cardzones.rs `report_work`): `card prog:` rows per (queue, render phase, mark)
>= 0.01 ms/frame with calls, direct calls, thread groups, threads, prims (verts|indices x
instances) and calls behind a title barrier group; `card barriers:` per phase.
Nothing changes with LARP_CARD_TIMES unset or =phases.

## Run p1-cardfull (prof a67d454ec = night4 + diagnostic, LARP_CARD_TIMES=1)
runtime/larp/runs/p1-cardfull. Timestamps at every pipeline change drain the card:
whole run 30.0 fps (prison 37.3, boat gameplay 29.8); only the ranking counts.
Lighting full-mode 11.59 ms vs 9.04 phases-mode (prison): +2.55 ms over ~292 extra
timestamps = ~8.7 us per forced drain. Water (boat) 8.13 vs 5.47: ~19 us per drain
(big dispatches that overlap when not timestamped). So per-program ms below are
upper bounds; small dispatches are inflated most.
Scratch: rank.py, agg.py, table.py, stats.txt (nativeinfo + xldump/nvstats, fast mul, XLATE_WAVE=32).
"indirect" = ExecuteIndirect (no group count on the CPU). PS rows: indirect/mesh draws
(no direct draw counted); nvstats cannot build PS.


### prison
| # | phase | program | kind | calls/f | ms/f | groups/f (direct) | threads/f | console VGPR / insts (wave64) | NV regs / SASS | SASS/console |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 1: lighting | 0a5ecfee  | CS | 1.0 | 0.869 | 113329 | 7253071 | 74 / 5608 (w64) | 255 / 17952 | 3.20 |
| 2 | 1: lighting | 2dc364df  | CS | 1.0 | 0.827 | indirect | - | 64 / 1901 (w32) | 117 / 3704 | 1.95 |
| 3 | 1: lighting | 48e74d16  | PS draw | 1.0 | 0.664 | indirect/mesh | - | 96 / 3077 (w32) | - (PS: not built) | - |
| 4 | 1: lighting | 5cf00dc3  | CS | 1.0 | 0.621 | 113329 | 3626535 | 87 / 6177 (w32) | 250 / 11200 | 1.81 |
| 5 | 11: scene, water | bc6ca78d Gather_Classified_1 | CS | 1.0 | 0.539 | indirect | - | 128 / 2730 (w32) | 168 / 5096 | 1.87 |
| 6 | 11: scene, water | 6697dff1 GatherRaymarchedLocalLightsClassified16 | CS | 1.0 | 0.427 | indirect | - | 112 / 6352 (w32) | 255 / 13184 | 2.08 |
| 7 | 1: lighting | 34fb51b8  | CS | 1.0 | 0.399 | 230400 | 7372800 | 63 / 1416 (w32) | 80 / 2416 | 1.71 |
| 8 | 1: lighting | f0c91b4d  | CS | 1.0 | 0.305 | 115200 | 7372800 | 71 / 3119 (w64) | 96 / 4416 | 1.42 |
| 9 | 1: lighting | 8cb27ccf  | CS | 1.0 | 0.242 | 28800 | 1843200 | 48 / 1442 (w32) | 168 / 2864 | 1.99 |
| 10 | 1: lighting | 230256e2  | CS | 2.0 | 0.214 | indirect | - | 131 / 16728 (w32) | 255 / 31296 | 1.87 |
| 11 | 1: lighting | 71883e40  | CS | 1.0 | 0.210 | indirect | - | 47 / 1486 (w64) | 64 / 3528 | 2.37 |
| 12 | 11: scene, water | 57724872  | CS | 1.0 | 0.194 | 115200 | 7372800 | 24 / 1123 (w64) | 64 / 3776 | 3.36 |
| 13 | 1: lighting | 231d2daa  | CS | 2.0 | 0.187 | indirect | - | 130 / 21560 (w32) | 255 / 48744 | 2.26 |
| 14 | 1: lighting | d0130073  | CS | 2.0 | 0.184 | indirect | - | 130 / 21589 (w32) | 255 / 48736 | 2.26 |
| 15 | 1: lighting | 117143a2  | CS | 1.0 | 0.171 | 57600 | 3686400 | 51 / 1186 (w32) | 48 / 1848 | 1.56 |
| 16 | 1: lighting | a944b2f7  | PS draw | 1.0 | 0.156 | indirect/mesh | - | 144 / 3295 (w32) | - (PS: not built) | - |
| 17 | 1: lighting | 191ecaed  | CS | 1.0 | 0.152 | indirect | - | 56 / 5816 (w64) | 128 / 12632 | 2.17 |
| 18 | 1: lighting | e5929e83  | CS | 2.0 | 0.152 | indirect | - | 128 / 17804 (w32) | 255 / 33768 | 1.90 |
| 19 | 11: scene, water | 9c15f00b GatherRaymarchedLocalLightsClassified0 | CS | 1.0 | 0.151 | indirect | - | 112 / 6249 (w32) | 255 / 12984 | 2.08 |
| 20 | 1: lighting | a73284b6  | CS | 2.0 | 0.140 | indirect | - | 130 / 19883 (w32) | 255 / 38352 | 1.93 |

### boat gameplay
| # | phase | program | kind | calls/f | ms/f | groups/f (direct) | threads/f | console VGPR / insts (wave64) | NV regs / SASS | SASS/console |
|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 11: scene, water | 8bbcbda6 Gather_Classified_2 | CS | 1.0 | 1.278 | indirect | - | 141 / 3258 (w32) | 168 / 4984 | 1.53 |
| 2 | 11: scene, water | 776d835d Gather_Classified_18 | CS | 1.0 | 0.912 | indirect | - | 141 / 3258 (w32) | 168 / 4984 | 1.53 |
| 3 | 11: scene, water | 5dc3b259  | CS | 1.0 | 0.668 | indirect | - | 101 / 2498 (w64) | 255 / 7992 | 3.20 |
| 4 | 11: scene, water | 6d7fe774  | CS | 2.0 | 0.485 | indirect | - | 86 / 9416 (w32) | 168 / 34832 | 3.70 |
| 5 | 11: scene, water | 915ed81e Gather_Classified_3 | CS | 1.0 | 0.485 | indirect | - | 144 / 3614 (w32) | 168 / 6200 | 1.72 |
| 6 | 1: lighting | be6ce5d8  | CS | 1.0 | 0.471 | indirect | - | 72 / 12638 (w64) | 255 / 43256 | 3.42 |
| 7 | 11: scene, water | 87e1b24c  | PS draw | 1.0 | 0.346 | indirect/mesh | - | 70 / 5201 (w64) | - (PS: not built) | - |
| 8 | 1: lighting | 940c2635  | CS | 1.0 | 0.291 | indirect | - | 64 / 2591 (w32) | 115 / 4832 | 1.86 |
| 9 | 1: lighting | 6118bc6c  | PS draw | 1.0 | 0.280 | indirect/mesh | - | 112 / 4707 (w32) | - (PS: not built) | - |
| 10 | 1: lighting | 34fb51b8  | CS | 1.0 | 0.245 | 230400 | 7372800 | 63 / 1416 (w32) | 80 / 2416 | 1.71 |
| 11 | 11: scene, water | c7feccae Gather_Classified_0 | CS | 1.0 | 0.226 | indirect | - | 115 / 2371 (w32) | 161 / 4024 | 1.70 |
| 12 | 1: lighting | ea8689d4  | PS draw | 1.0 | 0.214 | indirect/mesh | - | 33 / 978 (w64) | - (PS: not built) | - |
| 13 | 1: lighting | 922e1d0e  | CS | 1.0 | 0.214 | indirect | - | 100 / 14586 (w64) | 255 / 50552 | 3.47 |
| 14 | 1: lighting | 2dc364df  | CS | 1.0 | 0.194 | indirect | - | 64 / 1901 (w32) | 117 / 3704 | 1.95 |
| 15 | 11: scene, water | 57724872  | CS | 1.0 | 0.192 | 115200 | 7372800 | 24 / 1123 (w64) | 64 / 3776 | 3.36 |
| 16 | 11: scene, water | 87df9971 Gather_Classified_19 | CS | 1.0 | 0.188 | indirect | - | 144 / 3614 (w32) | 168 / 6200 | 1.72 |
| 17 | 1: lighting | f0c91b4d  | CS | 1.0 | 0.182 | 115200 | 7372800 | 71 / 3119 (w64) | 96 / 4416 | 1.42 |
| 18 | 1: lighting | a5dcdb5a  | CS | 6.0 | 0.180 | indirect | - | 146 / 19576 (w32) | 255 / 35016 | 1.79 |
| 19 | 11: scene, water | 2de553a0  | PS draw | 1.0 | 0.178 | indirect/mesh | - | 55 / 1034 (w64) | - (PS: not built) | - |
| 20 | 1: lighting | 231d2daa  | CS | 2.0 | 0.170 | indirect | - | 130 / 21560 (w32) | 255 / 48744 | 2.26 |

Category sums over all lighting+water rows (full-mode ms/f):
- prison: all 14.12; wave64 CS 1.99; w32 CS >=248 regs 2.86; 161-168 regs 1.05; <=128 regs 1.88; PS 1.21; small rows without stats 5.13.
- boat gameplay: all 17.94; wave64 CS 2.12; >=248 regs 1.60; 161-168 regs 4.07 (Gather_Classified_*); <=128 1.19; PS 1.25; small 7.71.

Structure: prison lighting = 346 dispatches + 29 draws/frame in ~292 kind changes over
~17-19 command lists; boat lighting 440 dispatches; boat water 114 dispatches + 179 draws.

## Wave64 (two translator designs)
- LDS exchange (0a5ecfee 193 barrier(), 5dc3b259 143, 191ecaed 59, plus 121/106/89
  subgroup ops): every cross-lane op is write shared / barrier / read / barrier, inside
  nested control flow, at 255 regs (8 warps/SM): each barrier stalls the whole group with
  almost nothing to hide it. 0a5ecfee is #1 in prison lighting (0.87).
- Lane pairs (be6ce5d8, 922e1d0e, 57724872): each thread runs two console lanes, so
  image ops are exactly doubled (be6c 293 -> 586, 922e 405 -> 810), regs double
  (72/100 VGPR -> 255) and SASS is 3.4x console (1.7x per lane, like w32). Cost is
  occupancy, not ALU expansion.
- f64: only 5dc3b259 (20 double ops). Legacy-mul guards: fast mode in these numbers.

## Barriers
- Title barrier calls per frame: prison lighting 197, boat lighting 215, boat water 68,
  post 108-111. Calls behind a barrier: prison lighting 109 of 375 (~3.4 calls per
  barrier window); ~88 barrier calls have no draw/dispatch since the previous one
  (back to back, or around copies/clears). vkd3d-proton batches only within one
  Barrier call, so each is its own vkCmdPipelineBarrier2.
- The layer adds no barrier per dispatch. Its own: one global ClampAfter barrier + a
  1-group clamp dispatch per OVER indirect dispatch (FinalGather 2dc364df/940c2635,
  TemporalResolve 71883e40, ...: a few per frame) and the depth twins.
- No over-conservative UAV-after-every-dispatch pattern. The title's ~109 real
  dependency points x ~8 us drain ~ 0.9 ms of lighting is the most barriers can cost;
  removing any needs dependency proof (not exact without resource tracking).
- Layer costs seen in phases mode (i3): "depth textures and their twins" 0.44 ms/f
  (3 copies of 5120x1440 depth, ~0.145 ms each); graphics queue idle "behind a wait
  for the copy queue" 0.61 ms/f (8.7 waits/f); between lists of one submission 1.12 ms
  over 207 list boundaries (partly the timestamps' own drains).

## Top 3 (estimates in real, untimestamped ms/frame; full-mode x ~0.75)
1. Translator, wave64 LDS exchange (0a5ecfee, 5dc3b259, 191ecaed; 1.7 ms full-mode
   across both scenes): double-buffered exchange slots (drops the WAR barrier of each
   exchange), one barrier for runs of independent cross-lane ops, ballot/any/all as an
   atomicOr into one shared word. Exact. ~0.4-0.6 ms (prison lighting #1, boat water #3).
2. Translator, register pressure: the 130-VGPR lighting family at 255 regs (230256e2,
   231d2daa, d0130073, a73284b6, e5929e83, 9d4962b0, 0ae69044, a5dcdb5a, 5cf00dc3 250)
   = 2.86 ms prison full-mode, and the lane-pair wave64 programs (be6ce5d8/922e1d0e 255).
   Water Gather_Classified_* stay at 168 (console 141 VGPRs, near hardware). Target the
   >=248 group (spill/occupancy), not the 168 one. ~0.3-0.5 ms.
3. Layer (not lighting/water internals): graphics queue idle behind copy-queue waits
   0.61 ms/f and the depth-twin copies 0.44 ms/f. Skip a twin's copy-in when the
   title's texture barrier has the DISCARD flag (exact per spec; usage unmeasured), and
   send the copy queue's work earlier / put small uploads on the graphics queue.
   ~0.3-0.6 ms.
Not implemented: #1 and #2 are in crates/larp-shader (off-limits here); #3 needs a
measurement of discard flags and copy-queue timing first. No bench run.
