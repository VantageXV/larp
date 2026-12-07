#!/usr/bin/env bash
# GTAPC's launcher for larp. It wraps linux/run.sh with this machine's setup:
#   - our Proton tree (runtime/proton-patched3: patched ntdll + view-tree wineserver);
#   - every cache, save, log and the Wine prefix under GTAPC/runtime/larp (outside this checkout, as
#     .larp-root requires);
#   - Series X, a 60 fps cap, native rendering (no upscaler or frame generation);
#   - the window on the right half of the 5120x1440 desktop;
#   - the DualSense through larp's native HID path (adaptive triggers, trigger rumble, lightbar,
#     PlayStation prompts).
#
# Usage: linux/gtapc.sh [run.sh options]           play (audio on)
#        MUTE=1 linux/gtapc.sh                      muted (test runs)
#        WIDE=1 linux/gtapc.sh                      native 5120x1440 (32:9) over the whole monitor
#        WIDE=1 FOV=1.2 linux/gtapc.sh              the same, cameras' field of view x1.2 (or F10 > Picture, live)
#        WIDE=1 WIDE_UI=ours linux/gtapc.sh         5120x1440 through our own wide path (title's full-width HUD)
#        WIDE=1 FULLSCREEN=1 linux/gtapc.sh         the same, borderless over the whole monitor (no borders, no bars)
#        linux/gtapc.sh --print-env                 show what would run
#        PRECOMPILE=1 linux/gtapc.sh [-- --jobs 8]  no game: translate every shader of the game into the cache
#                                                   and list unseen pipelines for the next start's prewarm
#                                                   (larp precompile, same env as a run; log: precompile.log)
# Env (all optional): LARP_HOME, PROTONPATH, LARP_GAME_EXE, LARP_WINDOW_RECT (X,Y,W,H; "" = larp's own
#   fit), CONSOLE (series-x), LARP_FRAME_RATE (60), LARP_DS_LIGHTBAR (RRGGBB), MUTE=1, PROFILE (release),
#   WIDE=1 / LARP_DISPLAY_WIDE (WxH, height 1440), LARP_UI_LETTERBOX (unset: the title lays its HUD out over the full width; 16x9 squeezes it into a centred band).
#   FOV / LARP_FOV (1.2, +20%; unset = settings.ini's fov, changeable live in F10).
#   LARP_PIPELINE_DRIVER_CACHE=0: the NVIDIA driver's own shader disk cache off (__GL_SHADER_DISK_CACHE=0),
#   so every pipeline is created from larp's pipeline blobs alone; a blob written while the driver's cache
#   answered can be "thin" (the driver's code not in it) and is compiled again when that cache is gone.
#   With it off such blobs show up as rewritten (blob_compiled_again_and_replaced) instead of hiding behind
#   the driver's cache. Unset / 1 (default): the driver's cache on, as before.
set -euo pipefail
REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
G=${GTAPC_ROOT:-/ZPools/SSZPool/Shenanigans/GTAPC}

export LARP_HOME=${LARP_HOME:-$G/runtime/larp}
export LARP_LINUX_CONFIG=${LARP_LINUX_CONFIG:-$LARP_HOME/linux.env}
export PROTONPATH=${PROTONPATH:-$G/runtime/proton-patched3}
export LARP_GAME_EXE=${LARP_GAME_EXE:-$G/Game/game_scarlett_master.exe}
export LARP_LINUX_GPU=${LARP_LINUX_GPU:-nvidia}
export LARP_NO_NIX_AUTO=${LARP_NO_NIX_AUTO:-1}

# Picture: native output, the title's 60 fps cap.
export LARP_FRAME_RATE=${LARP_FRAME_RATE:-60}
export LARP_UPSCALER=${LARP_UPSCALER:-off}               # the word off: only it leaves the title's upscaler alone
export LARP_FRAME_GENERATION=${LARP_FRAME_GENERATION:-off}
export LARP_REFLEX=${LARP_REFLEX:-off}
# Legacy multiplies (0 x anything = +0) as plain multiplies: no zero guards, ~+2 fps, no visible change on the
# test save. LARP_SHADER_LEGACY_MUL=exact (bit-exact guards) or =finite switches it back; the shader cache keys on it.
export LARP_SHADER_LEGACY_MUL=${LARP_SHADER_LEGACY_MUL:-fast}
# #936's small fed-heap write coalescer off: on it made ~1 frame a second take ~50 ms (j1-night5 vs j2-nocoalesce:
# 1% low 19.6 -> 29.0, boat gameplay 19.4 -> 34.5) for no fewer copies. LARP_HEAP_COALESCE=1 turns it back on.
export LARP_HEAP_COALESCE=${LARP_HEAP_COALESCE:-0}
# The title's async compute on a real compute queue (async3; c1-cq vs c0-w5: avg 42.5 -> 44.2, boat 44.0 -> 46.1):
# 5 recording threads keep the title's async compute (LARP_SUBRENDER_WORKERS=8 = 8 threads, async compute patched off),
# its compute lists on a D3D12 COMPUTE host queue (LARP_COMPUTE_QUEUE=0 = one more DIRECT queue), and title fence
# waits behind flights waited on the card instead of held on the CPU (LARP_FENCE_ON_CARD=0 = held on the CPU).
export LARP_SUBRENDER_WORKERS=${LARP_SUBRENDER_WORKERS:-5}
export LARP_COMPUTE_QUEUE=${LARP_COMPUTE_QUEUE:-1}
export LARP_FENCE_ON_CARD=${LARP_FENCE_ON_CARD:-1}
# larp #1219 translates every listed shader one at a time before the pipelines are queued: +9 s warm, ~5 min on a
# cold shader cache (u1/u2-upd5), no fps change. Off by default; LARP_SHADER_PRELOAD=1 turns it on.
export LARP_SHADER_PRELOAD=${LARP_SHADER_PRELOAD:-0}
# A freeze ends 30 s later in the title's own watchdog (write to 0 at +0x2215c35 or +0x23cf683): every thread's
# stack is printed at that write (costs nothing until then), so the stuck title thread is named in play.log.
export LARP_STACKS_AT_KILL=${LARP_STACKS_AT_KILL:-1}
# FOV=1.2 or FOV=+20% (LARP_FOV): the cameras' vertical field of view times this, fixed for the run (the F10
# row is then locked). Unset (default): settings.ini's fov, stock unless changed live in F10 > Picture > Field of view.
if [ -n "${FOV:-}" ]; then export LARP_FOV=$FOV; fi
# WIDE=1 (or LARP_DISPLAY_WIDE=WxH set): the title's own output patched to 5120x1440 (32:9), the window
# over the whole monitor, the HUD laid out by the title over the full width (LARP_UI_LETTERBOX=16x9 bands it).
# WIDE=1 (WIDE_UI=stock, the default): 5120x1440 through upstream larp's own native-output path, with its
# virtual HUD (F10 > Picture > HUD placement / HUD scale, live). WIDE_UI=ours: our LARP_DISPLAY_WIDE path.
if [ "${WIDE:-0}" = 1 ] && [ "${WIDE_UI:-stock}" = stock ]; then
  export LARP_RESOLUTION=${LARP_RESOLUTION:-5120x1440} LARP_EXPERIMENTAL_VIRTUAL_HUD=${LARP_EXPERIMENTAL_VIRTUAL_HUD:-1}
  export LARP_WINDOW_RECT=${LARP_WINDOW_RECT-0,0,${LARP_RESOLUTION%[xX]*},1440}
  unset LARP_DISPLAY_WIDE
elif [ "${WIDE:-0}" = 1 ] || [ -n "${LARP_DISPLAY_WIDE:-}" ]; then
  export LARP_DISPLAY_WIDE=${LARP_DISPLAY_WIDE:-5120x1440}
  export LARP_WINDOW_RECT=${LARP_WINDOW_RECT-0,0,${LARP_DISPLAY_WIDE%[xX]*},1440}
  unset LARP_RESOLUTION
fi
# FULLSCREEN=1: larp's borderless fullscreen from the start (Alt+Enter toggles it live). With WIDE=1 the
# picture is the monitor's own 5120x1440, so no bars; a 16:9 run gets bars at the sides.
if [ "${FULLSCREEN:-0}" = 1 ]; then
  export LARP_DISPLAY_MODE=${LARP_DISPLAY_MODE:-borderless}
  export LARP_WINDOW_RECT=${LARP_WINDOW_RECT-}
fi
export LARP_WINDOW_RECT=${LARP_WINDOW_RECT-2560,0,2560,1440}
[ -n "$LARP_WINDOW_RECT" ] || unset LARP_WINDOW_RECT

# DualSense: native HID (no SDL3.dll beside larp.exe, or SDL takes the pad without triggers or lightbar).
# Ultimate edition: its extra content is a licence over data the package already holds, so every
# add-on (durable) licence the title asks about is answered as owned. LARP_OWNED_ADDONS=none: none;
# or a comma-separated list of store ids. play.log names each id asked ("store: the title asks").
export LARP_OWNED_ADDONS=${LARP_OWNED_ADDONS:-all}
export LARP_DS_TRIGGERS=${LARP_DS_TRIGGERS:-1}
export LARP_PROMPTS=${LARP_PROMPTS:-playstation}
export LARP_CONTROLS=${LARP_CONTROLS:-auto}
unset LARP_SDL_PATH

# Ray tracing needs Microsoft's d3dcompiler_47 (Wine's builtin cannot compile larp's RT passes); it is in
# the prefix's system32 (see setup below), and native first.
export WINEDLLOVERRIDES="d3dcompiler_47=n${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"

# The RTX 5090, not another device.
export VKD3D_FILTER_DEVICE_NAME=${VKD3D_FILTER_DEVICE_NAME:-"RTX 5090"}
export DXVK_FILTER_DEVICE_NAME=${DXVK_FILTER_DEVICE_NAME:-"RTX 5090"}
export __NV_PRIME_RENDER_OFFLOAD=1 __VK_LAYER_NV_optimus=NVIDIA_only VK_LOADER_DRIVERS_SELECT='nvidia*'
export __GL_SHADER_DISK_CACHE_PATH=${__GL_SHADER_DISK_CACHE_PATH:-$LARP_HOME/cache/gl-shader-cache}
export __GL_SHADER_DISK_CACHE_SIZE=${__GL_SHADER_DISK_CACHE_SIZE:-17179869184}
# LARP_PIPELINE_DRIVER_CACHE=0: the driver's disk cache off; larp's blobs must carry the compiled code.
if [ "${LARP_PIPELINE_DRIVER_CACHE:-1}" = 0 ]; then
  export __GL_SHADER_DISK_CACHE=0
fi
# The driver's cache file indexes entries by 32-bit offsets (`…feN.toc`): past 4 GiB of `…feN.bin` it
# keeps appending compiled code that it never indexes, so every run compiles again (12-06: the .toc
# stopped at 991 KB, max offset 4,294,979,332, while the .bin grew to 5 GB). A full one is set aside
# (the one set aside before is removed); larp's pipeline blobs carry the compiled pipelines meanwhile.
GLC="$__GL_SHADER_DISK_CACHE_PATH/GLCache"
if [ -d "$GLC" ] && find "$GLC" -mindepth 3 -maxdepth 3 -name '*.bin' -size +4194303k 2>/dev/null | grep -q .; then
  echo "gtapc.sh: the NVIDIA shader cache has a file past 4 GiB (no longer indexed): set aside as GLCache.full" >&2
  rm -rf "$GLC.full" && mv "$GLC" "$GLC.full"
fi
unset GLC
export UMU_RUNTIME_UPDATE=${UMU_RUNTIME_UPDATE:-0}
SYNC=${SYNC:-fsync}
[ "$SYNC" = fsync ] && export PROTON_NO_NTSYNC=1

if [ "${MUTE:-0}" = 1 ]; then
  if ! pactl list short sinks 2>/dev/null | grep -q '^[0-9]*[[:space:]]gtapc-mute[[:space:]]'; then
    pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=gtapc-mute media.class=Audio/Sink object.linger=true audio.position=[FL FR] }' >/dev/null
  fi
  export PULSE_SINK=gtapc-mute PIPEWIRE_NODE=gtapc-mute
fi

# One-time setup of the prefix: Proton initialises it, Microsoft's d3dcompiler_47 (the copy play.sh
# fetched, sha-pinned, from scripts/linux/get-d3dcompiler.sh) goes into system32, and Wine's xinput is
# told to leave the DualSense alone in larp.exe (else it lists the hidraw pad as a second, generic pad).
PFX=${WINEPREFIX:-$LARP_HOME/pfx}
mkdir -p "$LARP_HOME/data/7952987A" "$LARP_HOME/cache" "$PFX"

# Picture and quality: linux/gtapc-settings.ini (every quality at ultra, global illumination at high:
# ultra GI draws a dotted grid over floors and edges on this host), put in place once; the F10 menu
# and edits of the data copy are kept after that.
[ -f "$LARP_HOME/data/7952987A/settings.ini" ] || cp "$REPO/linux/gtapc-settings.ini" "$LARP_HOME/data/7952987A/settings.ini"

# Pipeline prewarm: 30 workers (the 13900K's 32 threads; the warm start is CPU-bound pipeline loads).
export LARP_PRELOAD_THREADS=${LARP_PRELOAD_THREADS:-30}
export WINEPREFIX=$PFX
if [ ! -f "$PFX/pfx/system.reg" ] || [ ! -f "$LARP_HOME/.gtapc-setup-1" ]; then
  GAMEID=umu-default umu-run cmd /c exit 0 || true
  sys32="$PFX/pfx/drive_c/windows/system32"
  cp -f "$G/runtime/vicetay/dlls/d3dcompiler_47.dll" "$sys32/d3dcompiler_47.dll"
  for name in "Sony Interactive Entertainment DualSense Wireless Controller" "DualSense Wireless Controller" \
              "Sony Interactive Entertainment DualSense Edge Wireless Controller" "DualSense Edge Wireless Controller"; do
    GAMEID=umu-default umu-run reg add 'HKCU\Software\Wine\AppDefaults\larp.exe\DirectInput\Joysticks' \
      /v "$name" /t REG_SZ /d disabled /f >/dev/null 2>&1 || true
  done
  touch "$LARP_HOME/.gtapc-setup-1"
fi

if [ "${PRECOMPILE:-0}" = 1 ]; then
  exec "$REPO/linux/run.sh" --precompile --profile "${PROFILE:-release}" "$@"
fi
exec "$REPO/linux/run.sh" --no-tail --profile "${PROFILE:-release}" "$@" -- --console "${CONSOLE:-series-x}"
