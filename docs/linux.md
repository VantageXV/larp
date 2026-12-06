# Running larp on Linux (Proton / Wine)

`larp.exe` compiles on Linux as a Windows `x86_64-pc-windows-msvc` binary via `cargo-xwin`, then runs through `umu-launcher` and Steam Proton (`vkd3d-proton`).

## Proprietary and Copyrighted Files

This repository contains **zero** game files, Windows system DLLs, MSVC/Windows SDK redistributables, or GPU vendor binaries. You must supply your own:

- **Game files**: your own Xbox Series title directory (for example, `game_scarlett_master.exe` and its archives).
- **Proton**: installed locally through Steam (`Proton - Experimental` recommended).
- **Windows cross-compilation SDK**: downloaded locally at build time by `cargo-xwin` into your user cache (never committed to the repo).
- **Native `d3dcompiler_47.dll`**: fetched locally into your Proton prefix at setup time via `winetricks` (`linux/setup.sh`).
- **Optional NVIDIA DLSS / AMD FSR DLLs**: `nvngx_dlssg.dll` / `nvngx_dlssd.dll` come from your installed NVIDIA driver's Wine directory, while `nvngx_dlss.dll` (or AMD FidelityFX DLLs) must be supplied from your own game or SDK copy.

Runtime caches, saves, logs, and the Proton prefix are always kept outside the repository because of `.larp-root` (`~/.local/share/larp` and `~/.cache/larp` by default, or `LARP_HOME` if configured).

---

## Requirements

### Nix / NixOS (`devenv`, `direnv`, or `nix develop`)

The included [devenv.nix](../devenv.nix), [devenv.yaml](../devenv.yaml), [.envrc](../.envrc), and [flake.nix](../flake.nix) provide every non-Rust build and runtime dependency (`cargo-xwin`, unwrapped `clang-cl`, `lld-link`, `dxc`, `umu-run`, `winetricks`, `cabextract`, `shellcheck`). You only need `rustup` with the toolchain from [rust-toolchain.toml](../rust-toolchain.toml) and `x86_64-pc-windows-msvc`:

```bash
rustup toolchain install 1.98.1 --profile minimal --target x86_64-pc-windows-msvc
```

Choose whichever workflow you prefer:

- **`devenv`**: run `devenv shell` in the repository root, or invoke the bundled commands (`larp-build`, `larp-setup`, `larp-run`, `larp-check`).
- **`direnv`**: run `direnv allow` once so entering the repository directory loads `devenv` automatically (falling back to `use flake` when `devenv` is not installed).
- **`nix develop` / scripts directly**: the scripts under `linux/` automatically enter `nix develop` when `nix` is installed and any tool is missing (set `LARP_NO_NIX_AUTO=1` to disable).

### Arch / Fedora / Debian & Ubuntu

Install the cross-compile and Proton runtime dependencies with your package manager:

- **Arch Linux**: `pacman -S clang lld llvm cargo-xwin directx-shader-compiler umu-launcher winetricks cabextract`
- **Fedora**: `dnf install clang lld llvm cargo-xwin directx-shader-compiler umu-launcher winetricks cabextract`
- **Debian / Ubuntu**: install `clang`, `lld`, `llvm`, `winetricks`, `cabextract`, `umu-launcher` (or Steam runtime), `cargo install cargo-xwin`, and `dxc` from the DirectXShaderCompiler releases.
- **All distros**: install the pinned Rust target via `rustup toolchain install 1.98.1 --profile minimal --target x86_64-pc-windows-msvc`.

Install **Proton - Experimental** through Steam (or set `PROTONPATH=/path/to/proton`). On X11/Wayland multi-GPU systems (e.g., Intel/AMD iGPU + discrete NVIDIA), ensure Vulkan ICDs are installed for your discrete GPU.

---

## Quickstart

1. **Cross-compile `larp.exe` and replacement DXIL shaders:**

   ```bash
   ./linux/build.sh --install-toolchain
   ```

   Pass `--diag` for diagnostics builds or `--tracy` for Tracy builds.

2. **Prepare runtime directories, Proton prefix, native `d3dcompiler_47.dll`, and NVIDIA DLSS links:**

   ```bash
   ./linux/setup.sh
   ```

   If using NVIDIA DLSS upscaling, pass `--dlss-dir /path/to/folder/with/nvngx_dlss.dll` (or copy `nvngx_dlss.dll` into `~/.local/share/larp/dlss/`). Run `./linux/setup.sh --check` at any time for a read-only status summary.

3. **Launch the title:**

   ```bash
   ./linux/run.sh /path/to/game/game_scarlett_master.exe
   ```

   Full output is written to `play.log` inside your data directory and streamed to the terminal (`--no-tail` disables streaming; `--dry-run` skips `--execute`).

---

## Persistent Configuration (`~/.config/larp/linux.env`)

Copy [linux/config.example.env](../linux/config.example.env) to `~/.config/larp/linux.env` to store your local game path, custom data directory (`LARP_HOME`), Proton path, or preferred `LARP_*` defaults without modifying tracked files:

```bash
mkdir -p ~/.config/larp
cp linux/config.example.env ~/.config/larp/linux.env
```

Once configured, you can start the game simply with:

```bash
./linux/run.sh
```

`linux/run.sh` automatically exposes non-standard directories (and any resolved symlink targets, such as external DLSS DLLs) to Proton's `steamrt4` container via `PRESSURE_VESSEL_FILESYSTEMS_RW`.

---

## GPU & Driver Notes

### NVIDIA

- Enables `PROTON_FORCE_NVAPI=1`, `VKD3D_FILTER_DEVICE_NAME=NVIDIA`, `DXVK_FILTER_DEVICE_NAME=NVIDIA`, and persistent NVIDIA GL/Vulkan shader caches outside the repo.
- Enables `LARP_UPSCALER=dlss`, `LARP_UPSCALER_SCALE=balanced`, and `LARP_REFLEX=boost` when `nvngx_dlss.dll` is present, plus `LARP_FRAME_GENERATION=2x` (`LARP_FRAME_GENERATOR=dlss`) when `nvngx_dlssg.dll` is linked.
- `VKD3D_CONFIG=pipeline_library_app_cache` keeps compiled pipelines in `larp`'s own disk cache instead of duplicating them in `vkd3d-proton.cache`.

### AMD

- Defaults `AMD_VULKAN_ICD=RADV`.
- If you supply `amd_fidelityfx_loader_dx12.dll` and point `LARP_FSR_PATH` at its folder (as a `Z:\...` Windows path), `linux/run.sh` enables FSR upscaling automatically.

---

## First-Run Shader Pre-Warming & Controls

- **Two-stage pipeline pre-warming**: on a cold first launch, `larp` pre-warms roughly `~60,000` startup pipelines while holding title input on the landing screen (`Compiling pipelines` bar at the top). Press **Cross (`X`) / `A` / `Enter`** after input unlocks to start loading, which triggers a second render-phase batch (`~23,500` pipelines). Both batches cache to disk for fast subsequent launches.
- **Offline precompile (`larp precompile`)**: `PRECOMPILE=1 linux/gtapc.sh [-- options]` runs it with the same environment as a run (log: `precompile.log`). It translates every shader container of the game into the shader cache, adds the creations no run has listed yet to the list, then creates every listed pipeline (88,711 in `created-pipelines.bin`) into its blob under `cache/pipelines/blobs-<host>`: a blob that serves is kept, any other is compiled and written anew. The title still creates every pipeline itself at runtime; the precompile only makes sure the blob each creation asks for is on disk.
  - `--quads seen` (default; `gbuffer` is the same): beside the listed pipelines, the quad mask variants a run's draw asked for (`quad-pipelines.txt`, ~650 keys) and those of every listed pipeline in the same state class, as a run foresees them.
  - `--quads all` (or `LARP_PRECOMPILE_QUADS=all`): also the quad mask variant of every listed graphics pipeline with a pixel stage. A variant is otherwise compiled at the first draw that sets a new quad mask (434 such compiles in one 4-hour session). The variants are made through the runtime's own path (`Pending::quad_of` → `HostPipeline::new(.., quad = true)`), so the blob names are exactly the ones a draw asks for (unit test `a_precompiled_quad_variant_is_the_one_a_draw_asks_for`).
  - `--prune` (after the pass) or `--prune-only` (nothing else): counts the entries of this host's blob folder (`cache/pipelines/blobs-<host>` only; other `blobs-*` folders and anything outside `cache/pipelines` are never touched) that no listed pipeline nor quad mask variant (`all` and `seen`) reaches: blobs of older translations and states. The names are computed as a run computes them, without creating anything. A dry run by default: it prints the counts and bytes; add `--yes` to delete them. Temporary files are left alone.
  - Run the full precompile with `LARP_PIPELINE_DRIVER_CACHE=0`: the NVIDIA driver's own disk cache is then off, so every blob carries the compiled code itself (a blob written while the driver's cache answered is "thin" and is compiled again once that cache misses, and the driver's GLCache cannot index more than 4 GiB). Only right before a playtest (never before test boots), and with no game running:

    ```sh
    # full precompile, every quad mask variant, blobs carrying the code
    LARP_PIPELINE_DRIVER_CACHE=0 PRECOMPILE=1 linux/gtapc.sh -- --quads all
    # then see what is stale under this host's key, and delete it
    PRECOMPILE=1 linux/gtapc.sh -- --prune-only
    PRECOMPILE=1 linux/gtapc.sh -- --prune-only --yes
    ```
- **Pipelines the title creates in play** (a new area's) are queued for the workers ahead of the background warm of listed pipelines and of foreseen quad mask variants, and behind only those a draw is waiting for, so their compile is done or underway by their first draw.
- **Overlays & windowing**:
  - `F9`: Toggle performance overlay.
  - `F10`: Toggle live `larp` settings menu (writes to `settings.ini`).
  - `Alt+Enter`: Toggle borderless fullscreen (`LARP_DISPLAY_MODE=borderless` can also be used safely at startup).
- **Controllers & KB+M**: DualSense/DualShock 4 controllers work natively over Bluetooth/USB HID; once a controller button is pressed, keyboard-to-pad fallback steps aside automatically.

---

## Profiling: where a frame's milliseconds go

### `LARP_CARD_TIMES=phases` / `=1` (any build, the normal log)

Set `LARP_CARD_TIMES=phases` (e.g. `LARP_CARD_TIMES=phases ./linux/run.sh`; `linux/gtapc-bench.sh` defaults to it). Host lists then take GPU timestamps, and the title's render-phase hook is installed (it is otherwise only in Tracy builds) so work is grouped by the title's render phase. With the variable unset (or `0`) nothing is timestamped or hooked.

Two modes, the same `card …` rows:

- `phases` (low overhead, aim < 0.5 ms/frame): a timestamp at each title list's start and close, wherever the title's render phase changes, and around larp's own work (uploads, mip copies, copy-backs, preludes, the present's copy, RT builds). Timestamps live in blocks of a few shared query heaps; one small list at the end of each submission reads them all back (one `ResolveQueryData` per run of neighbouring blocks), instead of a read-back at every list's close. Program-level detail is not there: the free-text "heaviest kinds" line has the title's work as one kind, `title work`, and no draws by pixel program.
- `1` (any other value): full detail, a timestamp at every pipeline/program change (~1300 a frame in boat gameplay) and a read-back per list. Every timestamp is a `vkCmdWriteTimestamp2(ALL_COMMANDS)` under vkd3d-proton, which drains the GPU, so this costs about 12 ms/frame (boat gameplay median 41.4 ms vs 29.3 ms without): use it to find which programs inside a phase are heavy, not for frame times or phase shares.

The free-text line ahead of the table says the mode and what it cost: `… (LARP_CARD_TIMES=phases) … N timestamps taken, M read-backs recorded` per frame; `analyze.py` prints these under "The average frame".

Every ~5 s, right after the fps frame line, `play.log` gets a machine-readable table (one row per line, stable `key=value` fields, name quoted last), averaged over the frames since the previous report:

```text
card frame: frames=300 frame_ms=16.702 graphics_busy_ms=13.120 graphics_idle_ms=3.310 compute_busy_ms=4.010 compute_idle_ms=11.900
card phase: queue=graphics ms=3.214 pct=19.2 p95=3.902 name="phase 23: cascade shadows 0"
card phase: queue=graphics ms=2.870 pct=17.2 p95=3.115 name="phase 35: g-buffer"
card phase: queue=graphics ms=0.412 pct=2.5 p95=0.640 name="layer: texture uploads"
card phase: queue=graphics ms=3.310 pct=19.8 p95=0.000 name="idle: between lists"
card phase: queue=compute ms=1.950 pct=11.7 p95=2.400 name="phase 19: indirect lighting"
card cpu: title_execute_ms=1.020 title_present_ms=0.310 title_frame_event_wait_ms=4.800 title_queue_wait_call_ms=0.020 larp_prep_ms=2.400 larp_copies_ms=0.600 larp_card_wait_ms=0.000 larp_copy_back_ms=0.100
```

- `card frame:` `frame_ms` is wall time / frames presented. `*_busy_ms` is GPU time covered by timestamps on that queue per frame; `*_idle_ms` is time between timestamped lists (truly idle, or untimestamped work: the copy queue, frame generation).
- `card phase:` one row per queue and phase, heaviest first. `ms` is the mean per frame, `pct` is `ms` as a share of `frame_ms`, and `p95` is the 95th percentile of per-frame sums. Frames are split where lists land, so `p95` is approximate. Names are `phase N: <name>` for the title's render phases, `layer: …` for larp's own work (uploads, copies of card copies, copy-backs, preludes, the present's copy, RT builds), and `title: no render phase named` for title work outside a hooked phase (all of it on a build without the hook). The graphics and compute queues run concurrently, so their rows overlap in time and per-queue sums can exceed `frame_ms`.
- `card cpu:` per frame. `title_*` is time the title's threads spent inside its `ExecuteCommandLists`, present, waits for frame events and queue `Wait` calls (since the last report). `larp_*` comes from the frame line (its last second): submission preparing, copies within it, waiting for the card, and copying back.
- The free-text lines that follow (heaviest 40 kinds by pipeline/program, idle gaps by cause, draws by pixel program, the title's Sleep spots) give finer detail; with `phases` the kinds are `title work` and larp's own, and there are no draws by program.
- `card pipe:`, `card worst:` and `card worst phase:` (the window's slowest present and its phases) follow in both modes, and with `LARP_FRAME_LOG` the per-frame GPU busy times go to `<frame log>.gpu.csv` in both modes.

Extract the rows with `grep -E 'card (frame|phase|cpu):' play.log`.

### Tracy

```bash
nice -n 19 taskset -c 24-31 linux/build.sh --tracy -- -j 8   # target/x86_64-pc-windows-msvc/tracy/larp.exe
LARP_TRACY_WAIT=30 ./linux/run.sh --profile tracy             # waits up to 30 s for a profiler
tracy-capture -a 127.0.0.1 -o x.tracy -s 20                   # capture 20 s
tracy-csvexport -g x.tracy > gpu.csv    # each GPU zone (card rows, grouped by render phase)
tracy-csvexport -u x.tracy > cpu.csv    # each CPU zone event (add -p for plots, e.g. "frame ms")
tracy-csvexport x.tracy > stats.csv     # per-zone statistics
```

The tools must match the client (`tracy-client` 0.19, i.e. Tracy 0.14.1). Local builds are in `build/tracy-0.14.1/out-capture/` and `out-csvexport/`. `LARP_TRACY_FINE=1` adds finer CPU zones. `LARP_CARD_TIMES` also works in a Tracy build.

---

## Troubleshooting

- **Host ray tracing says `disabled` / `Load4` shader compile error**: run `./linux/setup.sh` so native Microsoft `d3dcompiler_47.dll` is installed in the Wine prefix. Wine's builtin `d3dcompiler_47.dll` (`vkd3d-shader`) cannot compile `RWByteAddressBuffer::Load4`.
- **`int3` / `0x80000003` crash at startup with custom resolution**: leave `LARP_RESOLUTION` unset on Series X builds. The title allocates a fixed 64 MiB 4K backbuffer arena and asserts if lower resolutions leave too much of that arena unused; `larp` scales the window automatically.
- **Blank/frozen window under X11 compositors (`picom`, etc.) or tiling WMs**: toggle fullscreen with your window manager or `Alt+Enter` so the compositor unredirects the swap chain window.
- **Debugging stalls or black frames**: launch with `LARP_STALL_S=5` (dumps all thread stacks on stalls) or `LARP_CAPTURE=/tmp/larp-capture` (saves presented PNGs), e.g. `LARP_STALL_S=5 ./linux/run.sh`.
