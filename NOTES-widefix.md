# widefix: 32:9 (5120x1440) audit for the 4096-pixel screen-tile wrap

Branch `widefix` off `freezefix` (fd833c142). Offline only. Nothing was booted and nothing was precompiled.

## Symptom

There is flicker on foliage at 32:9. It starts at exactly x = 4096 and covers about x 4096-4607,
y 600-720, on the tree line. The coordinator measured this from a 60 fps capture. There is almost
none left of 4096.

## Tool

`crates/larp-shader/examples/widescan.rs` scans every program in a `created-shaders.bin`. We ran it on
`runtime/larp/cache/pipelines/created-shaders.bin`: 21,529 containers. For each program it reports:

- field pairs `(0,N)` / `(N,K)` read from one value (bfe, and with a mask, shift, `v_cvt_f32_ubyteN`).
  N is 6..13. It also reports how the x field is scaled next (shl, mul, or cvt followed by the first
  float constant), the value's origin (the descriptor table offset), and whether
  `wide_tiles::sites` patches the program;
- writers of `x | y<<8 | c<<16` (`v_or3`/`v_lshl_or`), and stores and loads through table +0x780;
- integer and float literals for 3840 or 2160 and their tile counts (240, 135, 136, 480, 270, 120, 68,
  1/3840 and so on);
- image writes whose x is a right-shifted value (a downsampled grid);
- the program's name, from the PSV0 part (`CS_..._Wrapped`).

Usage: `cargo build --release -p larp-shader --example widescan`, then
`widescan created-shaders.bin [--dis HASH]...`. `NAMES=1` prints `NAME hash name` for every
container.

## Findings

1. The 16x16 tile lists at table 0 +0x780 (`x | y<<8 | class<<16`) are fully covered. The scan found
   32 readers that decode x and y as 8-bit fields and shift them by 4. It also found 2 writers:
   `CS_WriteRasterClassificationResults` b8f3f7979d6bbc50 and `CS_WriteRTClassificationResults`
   4e9b58cc637d9272. All 34 are patched by `wide_tiles` (2 sites per reader, 1 per writer). 16 of them
   are replaced, and every one of those replacements includes `tile_word.hlsli` (the wide-tiles form
   exists). The other 18 are translated, so `patched_code` applies.

   Every other access through +0x780 was checked:
   - `CS_Calc*ClassificationListCounts`, `CS_ShadowTileClassify` and `CS_ShadowTileBalanceRTCost` read
     only flag bits.
   - The `PS_ShadowRender*_CSM_*` pixel shaders set bit 14 in the per-tile region. They index it by
     `ty * ceil(W/16) + tx`, which follows the resolution.
   - `PS_Textured_Eight` reads a (9,9) field.

   The patched IR path is the only one: `spill.rs` calls `ir::build(patched_code)`.
2. No other title program reads an 8-bit tile x that it scales to pixels, or a 12-bit pixel x. The
   remaining 8- and 12-bit fields are octahedral normals (×1/4095, ×1/2047), RGBA8 and RGB9E5 colours,
   skinning and meshlet data, light-index bytes and atlas entries (12:12 plus a size). Nothing in the
   corpus hard-codes 3840 or 2160.

   Fixed 240x135 grids appear only in `CS_ClearPageFeedback` 1d449fb6a212a044 and
   `CS_ProcessFeedbackBuffer` ec4528c014a996ca, the virtual-texture page feedback. Their writers
   (`PS_TexturedDeferred` and others) scale the pixel position by 240/W and 135/H, read from cb +0x44.
   That is resolution-proportional, so there is no seam.
3. **Fixed: the scattering chain's ray tiles** (`wide_tiles.rs`, ray-tile sites). The writer is
   `CS_ClassifyRayTiles` 690e2883f9dd25d8. Its groups are 8x4 threads at half resolution, so one
   tile is 16x8 scene pixels. It appends `x | y<<8 | f16(maxT)<<16` to one of 32 lists. The list
   stride is the constants at table 0 +0xca0 0x970/0x974, and the counts double as indirect
   arguments (`CS_ResetRayTileArgs` 6a00f3f2f3518924).

   `CS_SortRayTiles` a1bf269d5b19f025 (replaced) orders each list by the upper 16 bits and moves
   whole words, so it needs no change.

   The readers are found by their decode, not by hash. Each is one group per tile, reading
   `buffer_load_format_x`, then `v_readfirstlane`, then `s_lshl 3` / `s_bfe 0x80008` /
   `s_and 0x7f8`. The upper bits are never read, because the register is written again right
   after. The readers are:
   - `CS_GatherRaymarchedLocalLightsClassified0`-`31`;
   - `CS_Gather_Classified_0`-`_31`.

   Tile x is 8 bits, so it wraps at scene x 4096. That is exactly the flicker band.

   Wide form, only when `wide_tiles::on()` and `LARP_WIDE_RAY_TILES` is not `0`:
   `x | y<<9 | (f32 bits of maxT & 0xfffe0000)`. Every change keeps the size of the dword it
   replaces:
   - writer: the `v_lshl_or_b32` shift 8 becomes 9. Each SDWA `v_cvt_f16_f32 dst_sel:WORD_1`
     becomes `v_and_b32 vF, lit(0xfffe0000), vS`. The sort key keeps max-t order (sign,
     exponent, 6 mantissa bits).
   - readers: the and literal 0x7f8 becomes 0xff8; the bfe 0x80008 becomes 0x80009.

   In the corpus this patches 65 programs: 1 writer and 64 readers. The 34 programs on the 0x780
   lists are unchanged. All 99 sited programs translate in the wide form. Unit tests
   `wide_tiles::tests::ray_tile_*` run on the real code bytes.

   Unproven:
   - the in-game effect;
   - that no reader outside this cache reads the words another way. None of the 2,682 compute
     programs here does.

4. Indirect dispatches: the splits (6 parts) and the `Bound` classes hold at 5120x1440, which has fewer
   pixels than 3840x2160. Per-8x8 counts reach 115,200, and those programs are in `OVER`. Direct
   dispatches with a group base are split by `PART`.
5. Heap constants: every replacement takes `NULL_SLOT`/`HEAP_VIEW_SLOT` from
   `view_heap_layout.hlsli`. None hard-codes them.

## Taken from upstream (larp-gh/main)

- `b7a19c6c7` (lower.rs half): the R32_UINT classifier lowering applies only at the fixed table entry.
  Its test half needs the GPU test harness of `ca5137864`, which conflicts here; neither was taken.
- `eae4837ec`: R32_UINT tile views in both active classifiers (4e9b58cc637d9272, 67353810417f6c19) at
  table user-data 4, dword 480 (= +0x780, the tile lists that wide_tiles widens). Before this, the
  stores went through a float4 UAV declared over an R32_UINT view.
- `a813d7904`: `CS_ShadowRenderTiledMiscCB` 804b342cb4b9d1e9 runs as lane pairs on 32-lane hosts. It
  removes the 16x16 "staircase" blocks in local-light shadows (#391). This is one of our wide-tile
  readers and is compatible with its wide sites.

Already present: 1903165d2 (as abd08ca4a) and 11db1ace0 (as a5dc86a8f).

Not taken (general, wide translation-identity changes, not 32:9-specific):
- 0d2f75b8c / 214411c55: descriptor join after a per-lane skip;
- 0a53b798e: textureLoad.i32;
- 4e4e0051e;
- the remaining perf and input commits.

## Translation identity

`emit/by_hash.rs`, `emit/lower.rs` and `wide_tiles.rs` are all in `larp_shader::sources()`, the
translator identity. So the widefix branch re-translates **every** program, and a full
re-precompile is needed before a playtest. An earlier note here said "only three programs", and
that was wrong.

On top of that, wide runs re-key the 65 ray-tile programs (tag 8 sites). `LARP_WIDE_RAY_TILES=0`
gives the stock ray words for an A/B; the 0x780 lists stay wide. No replacement source changed.
