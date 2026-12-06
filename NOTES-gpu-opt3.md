# gpu-opt3 notes: why the hot programs need so many registers

Static only (no boot). RTX 5090, XLATE_WAVE=32, LARP_SHADER_LEGACY_MUL=fast, nvstats on
dxil-spirv output (compute only: the pixel programs 59b1ba49/939cfeb9/87e1b24c do not
build in nvstats). Scratch: scratchpad gpuopt3/{run.sh,cmp.sh,gl.sh,g.sh,uni.py,ed.py,val.sh}.

## Console VGPRs vs NVIDIA registers (fast mul)
| program | console | wave64 | NVIDIA regs |
|---|---|---|---|
| 8bbcbda6 / 776d835d | 141 | no | 168 |
| 915ed81e | 144 | no | 168 |
| bc6ca78d | 128 | no | 168 |
| c7feccae | 115 | no | 161 |
| 5dc3b259 | 101 | yes | 255 |
| 5cf00dc3 | 87 | no | 250 |
| 0a5ecfee | 74 | yes | 255 |
| f0c91b4d | 71 | yes | 96 |
| 2dc364df | 64 | no | 117 |
| 34fb51b8 | 63 | no | 80 |
| df11dcd0 | 78 | no | 64 |
| 8cb27ccf | 48 | no | 168 |
The water programs are heavy on the console already (141 VGPRs); 168 is the driver's
occupancy step, and their demand stays at it through every change below.

## Hypotheses tested (all exact or measurement-only)
- Wave-uniform values not marked uniform: every single-definition uniform value (or
  only the uniform loads) wrapped in subgroupBroadcastFirst at GLSL level: 8bbc/8cb2/5cf0
  regs unchanged, SASS +6..+46%. Only the host-table reads broadcast: f0c9 96->64,
  c7fe 161->128 but SASS +9%; 5cf0 unchanged.
- Bounds clamps (min(x, 2147483584)) and overflow selects removed (not exact, upper
  bound): regs unchanged everywhere, SASS -2..-6%.
- Values reused into loops (REUSE/FIXED limited to values made in every loop the use
  sits in): worse (915e 168->224, 5cf0 250->255), SASS +2.9%. Not kept.
- LARP_SHADER_OPT without REUSE / without FIXED: the register drops come from FIXED's
  reads of the host's own tables (t252 view-slot list, t253 shifts/strides) given once
  for the whole program: the slot word, heap index and base offset of every view are
  then live from the first use to the last. FIXED on data reads alone changes nothing;
  FIXED on table reads alone is all of the gain (5cf0 250->168, f0c9 96->64,
  c7fe 161->128/160, 5dc3 255->252), at SASS +7.75% when every block reads again.

## Change: LARP_SHADER_TABLE_NEAR=N (off by default)
FIXED gives an earlier host-table read for a later one only within N instructions of
layout order; further down the table is read again (and REUSE then makes the handles and
bounds again from that read). Exact: the tables cannot change during the program.
Sweep (13 compute programs, SASS total vs fast baseline 1251584):
| N | total SASS | 5cf0 | c7fe | f0c9 | 5dc3 | 2dc3 |
|---|---|---|---|---|---|---|
| 100 | +7.66% | 168 | 128 | 64 | 252 | 115 |
| 250 | +6.68% | 168 | 128 | 64 | 250 | 115 |
| 400 | +5.70% | 168 | 128 | 72 | 250 | 115 |
| 700 | +5.42% | 168 | 128 | 72 | 250 | 115 |
| 1000 | +4.39% | 168 | 128 | 72 | 250 | 115 |
| 1500 | +3.27% | 249 | 128 | 64 | 251 | 115 |
Water 8bbc/776d/915e/bc6c and 8cb2 stay at 168 and pay +2.5..12% SASS: it is a
regs-for-instructions trade, needs an in-game A/B (lighting programs gain occupancy:
f0c9 21->32 warps, c7fe 12->16, 5cf0 8->12).

## Verification (N=1000)
- larp-shader unit tests pass, with the switch both unset and set to 1.
- Full offline translation (19079 containers): 19074 ok, the same 5 errors as the
  baseline; dxil-spirv --validate: 0 failures for the baseline and 0 with the switch.
- Windows build (linux/build.sh, own target dir): OK.
