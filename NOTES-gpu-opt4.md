# gpu-opt4: cheaper wave64 LDS exchange (branch gpu-opt4, from night4 96612ce84)

## j6-w64xchg regression (water surface gone with DB+MERGE) and fix
- Bench j6-w64xchg (night5 + both switches): boat-gameplay water surface missing.
- Offline: a static race check over every translated module (`LARP_XCHG_CHECK=1`,
  `Module::exchange_races`: per path, no exchange pair stored while read or stored since
  the last barrier) finds 0 races in all 19079 containers with DB+MERGE and with neither
  (a planner mutated to never mark a pair dirty: 145 races in 2 programs, so it sees them).
  So within a console wave the exchange is exact.
- Root cause: groups of several console waves. The plain exchange puts 2 barriers per
  exchange; the plan puts a number that depends on the way the wave went (leads where the
  pairs left dirty need them, merged rounds where a block holds them). Two console waves of
  one group that take different wave-wide branches then meet different numbers of barriers
  where they met equal numbers before. Host barriers count arrivals, not places, so every
  later barrier pairs one wave's with another's of a different place, and the title's own
  meetings between its console waves (s_barrier, LDS meetings) stop ordering its group
  memory. Regression test `xslots::tests::divergent_console_waves_part_barrier_counts`
  (plain counts equal on both ways of a branch, planned counts differ).
  29 of the 180 changed programs have groups > 64 threads, among them water program
  a1bf269d (and 191ecaed).
- Fix: `xslots::applies(group)`: pairs, plan and merges only for groups of one console wave
  (<= 64 threads), where both host waves always go the same way. Same for MERGE (its lane
  batches and two-value rounds also change counts per way).
- After the fix: 151 programs change (all groups <= 64; none of the 29 larger ones), all
  19079 containers 19074 ok / 5 err as base, 0 --validate failures for DB, MERGE, DB+MERGE;
  lib tests 21 passed; Windows build ok.
- Not boot-verified (no boot slot). Safe to bench next: DB+MERGE with the fix.
  191ecaed (group > 64) now keeps the plain exchange.

Not booted (another agent owns the boot slot). Everything below is static or offline.

## Switches (larp_shader SWITCHES, both default off, keyed in the shader cache)
- `LARP_W64_XCHG_DB=1`: double-buffered exchange. Four exchange dword pairs per console
  wave (`emit/xslots.rs`). An exchange takes a pair no thread can still be reading and
  drops the barrier after its loads; a barrier goes before its stores only where fewer
  pairs are clean than it needs. The state follows the IR blocks in lowering order: a
  block starts with the union of its predecessors' end states, all dirty where a
  predecessor is not lowered yet (back edge). Any group barrier at the current point
  (an exchange's, an LDS meeting, the title's s_barrier) cleans every pair. Exchanges
  emitted into a block lowered earlier (a mask exchanged where it was written) use a
  fifth pair with both barriers, as before, and do not touch the plan.
- `LARP_W64_XCHG_MERGE=1`: merged exchanges.
  - the same boolean balloted again in the same DXIL block (the compiler wrote the mask
    twice) reuses the first ballot's exchange (keyed by block and value: same block, same
    dynamic instance, exact);
  - two-value exchanges (first-lane read: has-a-lane + value; f64 reduction dwords) in one
    round through two pairs (was two rounds without LARP_W32_BARRIER_OPT);
  - lane reads of the same lane whose values already stand, batched one pair each
    (not seen to help in the three programs: the second value is computed after the first read).
- Ballot/any/all: already one WaveActiveBallot / WaveActiveAnyTrue per host wave written
  to its half's single dword (every lane stores the same value to the same word: one
  shared store per warp). Nothing to change; no switch.

LDS: +8 dwords per console wave with either switch (4 more pairs), only when it fits 8192.

## Static before/after (XLATE_WAVE=32, LEGACY_MUL=fast; nvstats regs / SASS instrs; barrier() in GLSL)
| program | base | DB | MERGE | DB+MERGE |
|---|---|---|---|---|
| 0a5ecfee (prison lighting #1, 0.87 ms) | 255 / 17936 / 193 | 255 / 17656 / 109 | 255 / 17840 / 153 | 255 / 17832 / 86 |
| 5dc3b259 (boat water #3, 0.67 ms) | 255 / 7992 / 143 | 255 / 7944 / 83 | 255 / 7952 / 105 | 244 / 7992 / 64 |
| 191ecaed (0.15 ms) | 128 / 12680 / 59 | 128 / 12672 / 44 | 128 / 12656 / 51 | 128 / 12664 / 40 (after the fix: unchanged, 59) |

What is left with DB+MERGE: one barrier per exchange (between stores and loads), plus a
few leading barriers (0a5e ~5) and a few far exchanges with both barriers (0a5e 3, 5dc3 5:
masks exchanged in an earlier block's tail, and the stripped forms' "gone" answers, which
are made at the branch's tail). Kinds left in 0a5e: ballot 26, any 20, first-lane 13,
lane reads 6, other 21. Going lower needs merging independent exchanges across
instructions (lookahead in the IR), not done.

## Tests
- `emit::xslots::tests` (3): the planner against the plain exchange on 3000 random
  structured programs (straight runs, if/else joins, loops with back edges, other
  barriers, one- and two-value exchanges) x 8 random paths: race freedom (no exchange
  stores a pair in the epoch of another's stores or loads), and results equal to the old
  path for value patterns (0, ~0, 0x5555/0xAAAA masks, single bits, random) in groups of
  1 and 2 console waves under three thread orders (stores first, loads first, random).
  Mutation check: a planner that never puts the leading barrier fails all three.
- larp-shader lib tests: 20 passed, 2 ignored (as before).

## Full offline translation + dxil-spirv --validate
All 19079 containers, XLATE_WAVE=32, fast mul: base / DB / MERGE / DB+MERGE each
19074 ok, 5 err (the same 5), 0 dxil-spirv --validate failures; 0 new failures.
DB+MERGE changes the DXIL of 180 programs (the wave64 exchange users).
Windows build (linux/build.sh, switches default off): ok, larp.exe + 85 replacement shaders.

## Expected
Barrier count -55% in 0a5ecfee and 5dc3b259, -32% in 191ecaed; the cost is the group
stall at each barrier at 255 regs (8 warps/SM). If half of 0a5e's time is barrier stall,
~0.15-0.25 ms prison lighting; 5dc3b259 ~0.1-0.15 ms boat water; 191ecaed ~0.02 ms.
Total ~0.25-0.4 ms/frame, unmeasured: needs a bench boot with
`LARP_W64_XCHG_DB=1 LARP_W64_XCHG_MERGE=1` (shader cache keys on them).

## Lane pairs (be6ce5d8, 922e1d0e, 57724872): shared fetches?
The lane-pair rewrite (`emit/bitcode/pairs.rs`) already computes uniform values once
(everything from uniform values alone, so a fetch at uniform coordinates is already one
fetch). The doubled fetches are at varying coordinates: in be6ce5d8 the shadow-map
texelFetch coordinates come from per-pixel float projections (lanes n and n+32 are 4
rows apart in the 8x16 group), so no static proof of equality exists; a dynamic
`coordA == coordB` test only saves when a whole warp agrees and adds divergence. Nothing
exact and profitable to do there; not implemented.
