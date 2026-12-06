# NOTES-sunfix

Branch sunfix (worktree .worktrees/sunfix) = night6 + 358598fa0 (bg-windows cherry-pick of
064209955) + 40f342787 (the fix).

## Regression
Direct sunlight gone from j1-night5 on (characters, boat, prison window light on faces; sky and
volumetric shafts still lit). Good: h6-paged, i1-night4, c1-cq. Bad: j1, j2, k1, k4 and later.

## Cause
Upstream 30b2dd0c8 "probe intermediate view heap sizes" (+ 541b56507), merged with upd3 (#935):
`probe_view_limit` now binary-searches the largest shader-visible view heap between 1,000,000
and 2^21. On the RTX 5090 (vkd3d) that is 1,041,451 views (play.log "host view heaps: hold
1041451 views"; night4: 1000000), so the null slot moves 999,999 -> 1,041,450 and the title's
heap view slot / title end 606,782 -> 648,233.

The replacement shaders (shaders/replace, 88 files) have those slots as constants:
`NULL_SLOT` 999999 and `HEAP_VIEW_SLOT` 606783 for the 1M heap, and their large-heap form for
the 2M heap. With an intermediate heap they read other descriptors than the translated
shaders, and the deferred lighting lost the sun. `missing_large_heap_variants == 0` only
guarded the 2M choice, not sizes in between.

## Fix (40f342787)
descriptor/host.rs `probe_view_limit`: an intermediate size only when no replacement is active
(`shader_replace::active() == 0`); otherwise 2^21 if every replacement has a large-heap form
and the host takes it, else 1,000,000 (= night4 behaviour on NVIDIA). Applies cleanly to upd5
(`git apply --check`), not applied there.

## Boots (STOP=240 unless noted, 1920x1080 screen)
| run | change | verdict |
|---|---|---|
| s1-globaluav | 5b29228e8's rt.rs targeted UAV barriers back to global | still bad (barriers cleared) |
| s2-ownerless0 | s1 build + LARP_OWNERLESS_VIEWS=0 (97bf3946a cap off) | still bad |
| s3-heap1m | fix only (rt.rs revert dropped) | sun back, matches i1-night4 |
| s9-sunfix | fix, full length | all scenes match i1-night4 lighting |

Montages: runs/s1-globaluav/s1-vs-i1-k4.jpg, runs/s2-ownerless0/s2-vs-i1-s1.jpg,
runs/s3-heap1m/sunfix-vs-i1-s1.jpg, runs/s9-sunfix/sunfix-vs-i1-all.jpg,
runs/s9-sunfix/compare-k4-upd4/.

## s9-sunfix vs k4-upd4 (avg / 1% / 0.1% fps, worst ms)
| scene | k4-upd4 | s9-sunfix |
|---|---|---|
| whole run | 46.1 / 30.3 / 22.9, 63 | 43.3 / 27.4 / 19.2, 68 |
| boat gameplay | 48.2 / 36.3 / 34.6, 29 | 44.9 / 36.6 / 31.1, 33 |

~6% lower avg in every scene: k4's numbers were taken with the sun lighting reading wrong
descriptors (cheaper, wrong frames), so k4 is not a valid perf baseline; s9-sunfix is.
