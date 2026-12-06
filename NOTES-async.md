# NOTES-async: why the title's async compute did not help (b5), and async2

Static analysis only (no boot). Branch `async2` from `night4`.

## b5 vs b3 is not a clean A/B
- env diff: only `LARP_SUBRENDER_WORKERS=5`. That also drops the recording threads 8 -> 5 (subrender.rs:
  5 = "title as built"), so b5 changes CPU recording parallelism and async compute together.
- load avg at launch 14.1/19.2 (b5) vs 8.9/9.6 (b3): other builds were running during b5.
- fps-line averages (world, <59 fps lines): "preparing" 3.50 -> 4.04 ms/f, "on the GPU" 9.38 -> 10.53 ms/f;
  1.0 fps = ~0.9 ms/frame at 33 fps. b5 also logged 3x "a wait for a memory value was not met at a present"
  + "a queue still held a submission at a present" (b3: none) = title queues forced past waits at present.

## Why the patch exists (subrender.rs:794, module doc l.37-40)
Correctness, not perf: async compute gives each recording thread a second context; the title has 12 track
slots for its contexts (render thread 2 + 5 threads x 2 = 11) and the slot mask is a byte (8 threads max).
With 6-8 threads async compute cannot stay on without widening those. Only in initial import (git log -S).

## How larp maps the title's compute queues (crates/larp-gpu/src/queues.rs, queue.rs, host.rs)
1. Title: 1 graphics + 4 compute queues. All 4 compute queues -> ONE host queue `COMPUTE`, created as
   **`D3D12_COMMAND_LIST_TYPE_DIRECT`** (`queues::COMPUTE_TYPE`). vkd3d gives it a 2nd VkQueue of the
   *graphics* family (device.c: up to 4 queues/family, least-used picked). On NVIDIA two graphics-family
   queues feed the same graphics engine and are time-sliced, not run concurrently; real overlap needs the
   compute family (D3D12 COMPUTE queue). So the second queue buys sync cost and no concurrency.
   Queue priority is ignored by vkd3d (command.c:26957 FIXME), all Vulkan priorities 1.0.
2. Title sync is console-style fine-grained: lists contain memory value waits mid-list (queue.rs l.203-221:
   a compute list of 433 commands with 13 waits; graphics "341 dispatches, wait, draws"). larp cuts each list
   at every wait (`submit_cut`/`detach_parts`): each part = its own ExecuteCommandLists = own vkQueueSubmit2 on
   vkd3d's submit thread, plus a host fence Signal, plus (cross-queue) a `ID3D12CommandQueue::Wait` = another
   submit with a timeline-semaphore wait. On console these are WAIT_REG_MEM packets on the CPC (GDK
   gpu-synchronization-scarlett.md, gpu-overview.md l.241: compute pipes run in parallel with the CPG) and cost ~0.
3. A value wait passes (a) at once if memory holds it, (b) on the card via `late_met` if a flight's
   bottom-of-pipe write meets it, (c) else **`settle_now(WHY_VALUE)`** = CPU waits for every flight (full GPU
   drain) when the flights may write it some other way (shader writes), or (d) is held on the CPU until a
   later submission/watcher pass.
4. Title fence `Wait` (queue.rs `wait`): if the fence is not reached on the CPU, the queue's next work is
   **held on the CPU** until the signalling flight has *landed* (late_signal sets title fences only at landing).
   So every cross-queue fence wait whose producer is in flight = GPU done -> lander wakes -> release_held ->
   submit -> GPU starts: a CPU round trip in the critical path, waiting queue empty meanwhile.
5. Layer ordering adds more cross-queue waits (queues.rs doc): every layer send to the graphics queue goes
   behind every live compute flight (`graphics_send`; WHY_SEND/WHY_UNTOLD), compute lists go behind all
   earlier sends (`sends_at`), graphics lists go behind every compute flight when a texture may be reached
   through a heap-picked view (`untold`, bindless = common). Those serialize the queues further.

Cause of the b5 loss (best reading without card times): no concurrency to gain (2nd DIRECT queue on NVIDIA's
graphics engine) + per-part submit/semaphore cost + CPU-held fence waits/settles in the chain; plus the 8->5
recording-thread and machine-load confounds. ~1 ms/frame matches tens of extra cross-queue boundaries per frame.

## What would make it overlap
- A. **Host compute queue of type COMPUTE** (the real lever). Needs: compute host lists/allocators of COMPUTE
  type for title compute lists, and no graphics-only op on them: layer draws (depth twins "planes drawn from
  their twins"), color->depth copies (vkd3d meta draw), clears of RTV/DSV, states of graphics stages
  (vkd3d masks stages by queue flags, command.c:6404, so barriers are OK; resources are CONCURRENT sharing).
  A list that needs a graphics op would have to go to GRAPHICS (decided per submission at record time). Not
  contained; needs a diag boot to list which layer ops land in compute lists. Gain unknown until card times show
  how much title work the compute queues carry (estimate: the title's async passes = part of lighting/water
  small dispatches; if ~3-5 ms of that overlapped, 1-3 ms/frame).
- B. **Title fence waits on the card** (implemented, below): removes the CPU round trip of (4). Est. 0.1-0.5 ms
  per such wait in the chain; how many per frame is unknown (the debug line added counts them).
- C. Fewer cut points: merge consecutive parts whose waits are met by the *same* other-queue flight (one host
  Wait, one submit) — diagnostics `PartsTogether` already counts this; worth it only if B/A show the queues overlap.
- D. Higher-priority compute queue: no effect through vkd3d (priority ignored; would need VK_EXT_global_priority
  patch in vkd3d-proton). Not worth it.
- E. vkd3d per-submit overhead: each ExecuteCommandLists/Wait/Signal is its own vkQueueSubmit2; batching would
  be a vkd3d patch of the submit thread (coalesce consecutive submissions without waits). Not attempted.

## Layer-only alternative (no title async compute)
Moving larp's own independent work to a COMPUTE-type queue: depth-twin copies (0.44 ms/f) need graphics
(color<->depth copy is a draw in vkd3d), so no. RT structure builds (~0.48 ms/f) are compute-queue legal
(BuildRaytracingAccelerationStructure on a compute list) and independent until the TLAS is read; overlap
gain <= ~0.4 ms/f, but they would need a cross-queue wait before the first ray query each frame. Mip uploads are
already on the copy queue. Ceiling of the layer-only route: ~0.4 ms. Not implemented.

## async2: LARP_FENCE_ON_CARD=1 (commit on branch async2)
- `late_signal(fence, value, queue)` records the signalling title queue's host queue and that queue's fence
  value at the signal (`Late::Signal(fence, value, queue, mark)`).
- `late_fence_on_card(queue, fence, value)`: a title queue told to wait for a fence a signal in the line will
  reach no longer holds its work on the CPU: host queue waits for `mark` on the GPU (`Host::order`, WHY_TITLE),
  nothing when the signal is on the same host queue. Used in `queue::wait` and in `drain_held` for held
  `Held::Wait`s. Same exactness argument as the existing value-wait path (`late_met`): title memory the
  flights may write is settled where the later submission is sent, as for any submission with flights in air.
- debug line per frame-rate line: "title fence waits put on the card per frame: N, M of them a wait for the
  other host queue" (needs `LARP_LOG=larp_gpu::host=debug,info`).
- Off by default; without the env nothing changes.

## Bench (one boot each, async2 build; another agent owns the boot slot)
    cd /ZPools/SSZPool/Shenanigans/GTAPC/.worktrees/async2
    NAME=b6-async-diag LARP_SUBRENDER_WORKERS=5 LARP_LOG=larp_gpu::host=debug,info linux/gtapc-bench.sh
    NAME=b7-async-fence LARP_SUBRENDER_WORKERS=5 LARP_FENCE_ON_CARD=1 LARP_LOG=larp_gpu::host=debug,info linux/gtapc-bench.sh
    NAME=b8-w5-noasync LARP_SUBRENDER_WORKERS=5 LARP_ASYNC_COMPUTE=0 linux/gtapc-bench.sh   # isolates 8->5 threads
`LARP_ASYNC_COMPUTE=0` (also on async2, apps/larp/src/subrender.rs): at the build's 5 threads, patch only the
title's async-compute switch off, so b8 vs b3 = thread-count cost and b8 vs b6 = async compute's own cost.
Compare: `linux/bench/analyze.py --compare runs/b6-async-diag runs/b7-async-fence`. Read from b6 first:
card-times phase rows per queue (does compute-queue time overlap graphics at all?), "settled for: a wait for a
memory value" and "a blocking fence wait" per frame, "fence signals set behind flights". If the compute rows
never overlap graphics, B cannot win much and A (COMPUTE-type queue) is the only lever.

## async3: LARP_COMPUTE_QUEUE=1 (option A, branch async3 from async2)
Host queue COMPUTE becomes a real D3D12_COMMAND_LIST_TYPE_COMPUTE queue (`queues::compute_type`, `split()`:
needs late mode, not with LARP_ONE_QUEUE). Off by default; without the env nothing changes (all lists DIRECT).
- Kinds: `allocators::COMPUTE` (3rd allocator kind); `HostList.kind`; title kind-2 lists record into compute
  host lists (`queues::list_kind`); idle/spare/fresh pools per kind; prelude + list behind of the host list's
  kind; sync_list/stamps_list via `small_list_of(kind)`; card compare list per kind (`check_compute`,
  `own_pair_of`). `submit` fails loudly if a host list's kind does not match its host queue.
- Graphics-only work in a title compute list cuts it into a **direct part** (`list::to_direct`, like a cut at a
  wait with none): draws/indexed/mesh/indirect-draw, ClearRTV/DSV, Resolve, non-timestamp BeginQuery, copies
  naming a depth (twin, ALLOW_DEPTH_STENCIL) or MSAA texture, barrier calls with a graphics layout
  (RT, DS write/read, resolve, VRS, DIRECT_QUEUE_* 18-23) or a depth-twin UAV entry (twin_in/out = depth copies +
  plane pass draw) (`barriers::needs_direct`, `transition_needs_direct`). Back to a compute part at the next
  dispatch / indirect dispatch (`to_compute`), not while a query is open.
- Submission: a list with a direct part goes part by part (`cut_list`), entries split where the host queue
  changes (`Parts` 4th field, `Held::Run(.., Option<queue>)`). A direct part runs on GRAPHICS behind
  `signalled[COMPUTE]` (everything sent to the compute host queue, its earlier parts included), then the
  compute host queue waits on the card for the part's fence (`Host::part_behind`, WHY_TITLE). So everything the
  title compute queue does next (parts, signals, value writes, other title compute queues behind its fences) is
  behind it: exact title order, both waits GPU-side, nothing CPU round-trips.
- Barriers on compute lists: graphics sync/access bits -> texture side sync ALL / access COMMON, globals -> FULL
  (`barriers::compute_legal`; superset ordering, exact). Fixed-function state (topology, viewports, scissors,
  blend, stencil, depth bounds, targets) is not set on compute lists; `State::replay` sets it on a direct part.
- Asserts: `HostList::direct_only` (draws, clears, twin copies/pass; debug panic, release error once),
  record_textures error once if a compute list of ours leaves a graphics layout (copy back brackets).
- Log line (info, per frame-rate line): "direct parts of compute lists per frame: sent N; cut by draw/clear/
  copy/barrier/query/resolve".

### async3 bench (build 1cd3568b2; runs/c1-cq, c0-w5, c2-cq-phases)
- Direct parts: **none** in any run (the per-frame "direct parts" line never fired): the title's compute lists
  hold no draws/clears/depth copies/graphics-layout barriers, so every title compute list ran whole on the
  compute-type queue. No device removed, no vkd3d errors, no direct_only/kind-mismatch errors.
- c1-cq (W5, COMPUTE_QUEUE=1, FENCE_ON_CARD=1) vs c0-w5 (W5, ASYNC_COMPUTE=0), same build:
  whole run avg 44.2 vs 42.5 (+1.7), 1% 27.9 vs 28.8, 0.1% 20.4 vs 20.6, worst 84 ms (arrest intro start) vs 57;
  boat gameplay 46.1 vs 44.0 (+2.2), 1% 34.9 vs 36.9, 0.1% 33.3 vs 33.6, worst 31 vs 33 ms.
  vs i1-night4: whole +1.9, boat +2.5 avg. Every scene's average up; lows flat to slightly down.
- c2-cq-phases boat gameplay: frame 23.50 ms, gfx busy 19.91, gfx idle 3.59, compute busy 3.43 (water 1.38,
  g-buffer last 0.44, RT builds 0.40, water surface 0.39). vs i3-phases (no async): frame 24.27, gfx busy 21.97,
  idle 2.30. So ~2.1 ms of work left the graphics queue, frame -0.8 ms: about a third of the compute work overlaps,
  the rest the graphics queue waits for (title fences; idle +1.3 ms). Next lever: what graphics waits on
  (fence waits right after compute phases 11/17/82), and moving RT builds (0.4) is already on the compute queue.
- Visual: matched boat/cutscene shots identical to i1-night4; no lighting/flicker difference seen.
