#!/usr/bin/env bash
# gtapc-bench.sh: one repeatable, muted benchmark boot of larp on the test save, measured from the
# world's start, stopped by itself, then analysed (linux/bench/analyze.py).
#
# Usage:  NAME=b0-baseline linux/gtapc-bench.sh                 the default run (see below)
#         NAME=b1-foo STOP=300 LARP_SOMETHING=1 linux/gtapc-bench.sh   extra env goes through to the game
#         linux/gtapc-bench.sh --analyze-only NAME              analyse an earlier run again
#
# Each boot:
#   - wipes and rebuilds the test data dir $LARP_HOME/testdata/data/7952987A from a COPY of the test
#     save (runtime/vicetay/data/saves-aside/test-segments: menu > Continue > arrest intro, prison,
#     jason intro, map intro, boat cutscene, plane cutscene > boat mission gameplay), the Series X
#     title-default settings (settings-seriesx.ini + language/HUD lines) and the live storage and
#     menu_style.ini. The live data dir (data/7952987A, its saves) is never touched; the shared
#     cache ($LARP_HOME/cache) is used as is.
#   - writes everything into runtime/larp/runs/$NAME/: play.log (a link to testdata/play.log while
#     it runs, a copy after: pressure-vessel only exposes the data dir), env.txt
#     (the bench's settings, the git revision, larp.exe's stamp, gtapc.sh --print-env), shots/
#     (a window grab every SHOT_EVERY s, jpg, named by seconds since the world started; pre-*
#     before it), events.txt (launch, world start, shots, stop), frames.csv (+ .gpu.csv: larp's
#     LARP_FRAME_LOG, a row per present; FRAME_LOG=0 turns it off), then report.md, graph.png
#     and contact.jpg (analyze.py); gpu-dmon.txt + gpu-state.csv (nvidia-smi once a second for the
#     whole boot: power, SM %, clocks, pstate, throttle reasons; GPU_MON=0 turns it off).
#   - compare two runs: linux/bench/analyze.py --compare runs/A runs/B (see its header).
#   - starts the game detached (systemd-run --user unit larp-bench-$NAME, RuntimeMaxSec=HARD) so
#     the Claude app's process polling does not stall it; this script only watches the log.
#   - world start = the first log line matching WORLD_RE (default "world starts", logged by larp
#     at the title's first in-game tick, i.e. the end of the load after Continue).
#   - stops the unit STOP s after the world started (default 420: the intro sequence is ~277 s,
#     leaving ~140 s of boat gameplay), or HARD s after launch if the world never starts, or
#     when the game exits by itself.
#
# Defaults (override in the env): WIDE=1 MUTE=1 LARP_CARD_TIMES=phases (timestamps at render phases only, <0.5 ms;
#   LARP_CARD_TIMES=1 for the full per-pipeline detail, ~12 ms/frame of its own) CONSOLE=series-x (gtapc.sh's),
#   input script INPUT_SCRIPT=runtime/larp/press-a-boot.txt (copied into testdata; A from 12 s script time every 4 s until the world:
#   the sign-in screen and Continue, however late they come up), MENU_TIMEOUT=150 (s after the hold ends with no world: stop),
#   STOP=420 HARD=1800 WORLD_TIMEOUT=1200 (s after launch; a first boot of a build can hold the menu for minutes making pipelines) SHOT_EVERY=30 SHOT_WIDTH=1280,
#   ANALYZE=1 (run analyze.py through nix-shell afterwards).
# Rules: one boot at a time (a lock refuses a second), never run with precompile fill
#   (VICTORY_PRECOMPILE / PRECOMPILE are refused), never on the live save dir.
set -euo pipefail
REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
G=${GTAPC_ROOT:-/ZPools/SSZPool/Shenanigans/GTAPC}
export LARP_HOME=${LARP_HOME:-$G/runtime/larp}
RUNS=${RUNS:-$LARP_HOME/runs}

analyze() { # analyze RUN_DIR
  local run=$1
  if [ "${ANALYZE:-1}" = 1 ]; then
    nix-shell -p 'python3.withPackages(p:[p.matplotlib])' --run \
      "python3 -I '$REPO/linux/bench/analyze.py' '$run'" || echo "gtapc-bench: analyze.py failed" >&2
  fi
}

if [ "${1:-}" = --analyze-only ]; then
  ANALYZE=1 analyze "$RUNS/${2:?run name}"
  exit 0
fi

NAME=${NAME:?set NAME=<run name>}
case $NAME in */*|.*|'') echo "gtapc-bench: bad NAME" >&2; exit 2 ;; esac
if [ -n "${VICTORY_PRECOMPILE:-}" ] || [ "${PRECOMPILE:-0}" != 0 ]; then
  echo "gtapc-bench: precompile fill is not allowed in test boots" >&2; exit 2
fi

STOP=${STOP:-420} HARD=${HARD:-1800} WORLD_TIMEOUT=${WORLD_TIMEOUT:-1200} MENU_TIMEOUT=${MENU_TIMEOUT:-150}
SHOT_EVERY=${SHOT_EVERY:-30} SHOT_WIDTH=${SHOT_WIDTH:-1280}
WORLD_RE=${WORLD_RE:-world starts}
SAVES_SRC=${SAVES_SRC:-$G/runtime/vicetay/data/saves-aside/test-segments}
LIVE=$LARP_HOME/data/7952987A
TEST=$LARP_HOME/testdata
TD=$TEST/data/7952987A
RUN=$RUNS/$NAME
UNIT=larp-bench-$NAME

[ -e "$RUN" ] && { echo "gtapc-bench: $RUN exists; pick a new NAME" >&2; exit 2; }
exec 9>"$LARP_HOME/.bench.lock"
flock -n 9 || { echo "gtapc-bench: another bench boot holds $LARP_HOME/.bench.lock" >&2; exit 2; }
if systemctl --user is-active --quiet "$UNIT"; then echo "gtapc-bench: $UNIT is running" >&2; exit 2; fi
mkdir -p "$RUN/shots"

# The test data dir, fresh. (Guard: never the live dir.)
[ "$(realpath -m "$TD")" != "$(realpath -m "$LIVE")" ] || { echo "gtapc-bench: test dir is the live dir" >&2; exit 2; }
rm -rf "$TEST"
mkdir -p "$TD/saves"
cp -a "$SAVES_SRC/." "$TD/saves/"
cp -a "$LIVE/storage" "$TD/storage"
cp -a "$LIVE/menu_style.ini" "$TD/menu_style.ini"
{ cat "$LARP_HOME/settings-seriesx.ini"; printf 'language = en\nhud_placement = screen edges\nhud_scale = 50%%\n'; } > "$TD/settings.ini"

# The game's env: the bench defaults, then whatever the caller set.
export WIDE=${WIDE:-1} MUTE=${MUTE:-1} LARP_CARD_TIMES=${LARP_CARD_TIMES:-phases}
# The game sees only the dirs run.sh hands pressure-vessel (data, cache, prefix, game, repo): the log and the
# input script live in the test dir; play.log in the run dir links to it until the run ends, then is a copy.
cp "${INPUT_SCRIPT:-$LARP_HOME/press-a-boot.txt}" "$TEST/input.txt"
export LARP_INPUT_SCRIPT=${LARP_INPUT_SCRIPT:-Z:${TEST//\//\\}\\input.txt}
export LARP_LINUX_DATA=$TEST LARP_LINUX_LOG=$TEST/play.log
# The per-frame record (a CSV row per present; with LARP_CARD_TIMES also frames.csv.gpu.csv): FRAME_LOG=0 turns it off.
if [ "${FRAME_LOG:-1}" != 0 ]; then export LARP_FRAME_LOG=${LARP_FRAME_LOG:-Z:${TEST//\//\\}\\frames.csv}; fi
ln -s "$TEST/play.log" "$RUN/play.log"
export WINEPREFIX=${WINEPREFIX:-$LARP_HOME/pfx}
unset PRECOMPILE VICTORY_PRECOMPILE

DRAWN=$LARP_HOME/cache/pipelines/drawn-pipelines.txt
EXE=$REPO/target/x86_64-pc-windows-msvc/${PROFILE:-release}/larp.exe
{
  echo "name=$NAME started=$(date -u +%FT%TZ) STOP=$STOP HARD=$HARD WORLD_TIMEOUT=$WORLD_TIMEOUT SHOT_EVERY=$SHOT_EVERY WORLD_RE=$WORLD_RE"
  echo "git=$(git -C "$REPO" rev-parse --short HEAD) branch=$(git -C "$REPO" rev-parse --abbrev-ref HEAD) dirty=$(git -C "$REPO" status --porcelain --untracked-files=no | wc -l)"
  echo "larp.exe=$(stat -c '%y %s' "$EXE" 2>/dev/null) sha256=$(sha256sum "$EXE" 2>/dev/null | cut -c1-16)"
  echo "drawn-pipelines.txt before: $(stat -c '%y %s' "$DRAWN" 2>/dev/null || echo absent)"
  echo "load: $(cut -d' ' -f1-3 /proc/loadavg)"
  echo "--- env (LARP_/WIDE/MUTE/CONSOLE/FOV/VKD3D/DXVK/__GL/PROTON/WINE)"
  env | grep -E '^(LARP_|WIDE|MUTE|CONSOLE|FOV|PROFILE|SYNC|VKD3D_|DXVK_|__GL_|PROTON|WINE)' | sort
  echo "--- gtapc.sh --print-env"
  "$REPO/linux/gtapc.sh" --print-env 2>&1 || true
} > "$RUN/env.txt"

# The whole env for the unit (systemd-run starts from the user manager's env).
export -p | grep -v -E '^declare -x (_|PWD|OLDPWD|SHLVL)=' > "$RUN/launch.env"
# The card's state for the whole boot (GPU_MON=0 turns it off): nvidia-smi dmon (power, temperatures,
# SM/memory %, clocks) and the pstate + clock event (throttle) reasons, once a second each.
MONS=()
if [ "${GPU_MON:-1}" != 0 ] && command -v nvidia-smi >/dev/null; then
  echo "tz=$(date +%z)" > "$RUN/gpu-tz.txt"
  nvidia-smi dmon -s pucm -o DT -d 1 > "$RUN/gpu-dmon.txt" 2>&1 9>&- & MONS+=($!)
  nvidia-smi --query-gpu=timestamp,pstate,clocks_event_reasons.active,clocks.sm,clocks.mem,power.draw,power.limit,utilization.gpu,temperature.gpu \
    --format=csv -l 1 > "$RUN/gpu-state.csv" 2>&1 9>&- & MONS+=($!)
fi
LAUNCH=$(date +%s.%N)
ev() { printf '%s %s\n' "$(date +%s.%N)" "$*" >> "$RUN/events.txt"; }
ev launch
# Game and console windows below everything else, focus left where it is (BG_WINDOWS=0: as usual).
if [ "${BG_WINDOWS:-1}" != 0 ] && [ -x "$REPO/linux/bg-windows.sh" ]; then ev "bg-windows: $("$REPO/linux/bg-windows.sh" load 2>&1 | tr "\n" " ")"; fi
systemd-run --user --unit="$UNIT" --collect -p RuntimeMaxSec="$HARD" -p KillMode=control-group \
  --working-directory="$REPO" "$(command -v bash)" -c ". '$RUN/launch.env'; exec '$REPO/linux/gtapc.sh'" >/dev/null
echo "gtapc-bench: $NAME launched as unit $UNIT; log $RUN/play.log"

# Window grabs: every SHOT_EVERY s; before the world, named pre-<s since launch>, then <s since world>.
shooter() {
  local X W t name n=0 world=""
  X=$(ls -d /nix/store/*-xwininfo-*/bin/xwininfo 2>/dev/null | head -1)
  [ -n "$X" ] || { ev "shots: no xwininfo"; return; }
  while :; do
    [ -z "$world" ] && [ -s "$RUN/world.txt" ] && { world=$(cat "$RUN/world.txt"); n=0; }
    if [ -n "$world" ]; then t=$(awk -v w="$world" -v n="$n" -v e="$SHOT_EVERY" 'BEGIN{printf "%.3f", w+n*e}')
    else t=$(awk -v w="$LAUNCH" -v n="$n" -v e="$SHOT_EVERY" 'BEGIN{printf "%.3f", w+n*e}'); fi
    local wait; wait=$(awk -v t="$t" -v now="$(date +%s.%N)" 'BEGIN{d=t-now; printf "%.3f", (d>0?d:0)}')
    # Wake at least every 2 s before the world (to pick up its start promptly).
    if [ -z "$world" ] && awk -v d="$wait" 'BEGIN{exit !(d>2)}'; then sleep 2; continue; fi
    sleep "$wait"
    [ -z "$world" ] && [ -s "$RUN/world.txt" ] && continue
    # (|| true: this runs under set -e and pipefail; no window yet is no match.)
    # The largest window whose line names larp (a build can have more than one: u1/u2-upd5 caught a
    # 1924x1058 black one first); the list goes to events.txt once.
    local wins; wins=$("$X" -root -tree -display :0 2>/dev/null | grep 'larp ' || true)
    [ "$n" = 0 ] && ev "windows: $(printf '%s' "$wins" | tr -s ' ' | tr '\n' '|')"
    W=$(printf '%s\n' "$wins" | awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+x[0-9]+\+/) { split($i, g, /[x+]/); print g[1] * g[2], $1; break } }' | sort -rn | awk 'NR==1{print $2}' || true)
    if [ -n "$W" ]; then
      if [ -n "$world" ]; then name=$(printf '%04d' $((n * SHOT_EVERY))); else name=pre-$(printf '%03d' $((n * SHOT_EVERY))); fi
      local s; s=$(date +%s.%N)
      if ffmpeg -hide_banner -loglevel error -y -f x11grab -window_id "$W" -i :0 -frames:v 1 \
           -vf "scale=$SHOT_WIDTH:-2" -q:v 4 "$RUN/shots/$name.jpg" 2>/dev/null; then
        ev "shot $name took=$(awk -v s="$s" -v e="$(date +%s.%N)" 'BEGIN{printf "%.3f", e-s}')"
      fi
    fi
    n=$((n + 1))
  done
}
shooter 9>&- & SHOOTER=$!

# Bursts: BURST_SECS (1) s of the window, lossless at 60 fps, at each of BURST_AT (s since world start,
# comma-separated; default 330 = boat gameplay; BURST_AT= turns them off), into bursts/<s>.mkv; analyze.py's
# flicker check (linux/bench/flicker.py) counts A→B→A pixels per 128-px column (the 32:9 4096-px seam).
burster() {
  local X W world="" t
  X=$(ls -d /nix/store/*-xwininfo-*/bin/xwininfo 2>/dev/null | head -1)
  [ -n "$X" ] && [ -n "${BURST_AT-330}" ] || return 0
  mkdir -p "$RUN/bursts"
  while [ -z "$world" ]; do [ -s "$RUN/world.txt" ] && world=$(cat "$RUN/world.txt") || sleep 2; done
  local list="${BURST_AT-330}"
  for t in ${list//,/ }; do
    local wait; wait=$(awk -v w="$world" -v t="$t" -v now="$(date +%s.%N)" 'BEGIN{d=w+t-now; printf "%.3f", (d>0?d:0)}')
    sleep "$wait"
    W=$("$X" -root -tree -display :0 2>/dev/null | grep 'larp ' | awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^[0-9]+x[0-9]+\+/) { split($i, g, /[x+]/); print g[1] * g[2], $1; break } }' | sort -rn | awk 'NR==1{print $2}' || true)
    [ -n "$W" ] || continue
    ffmpeg -hide_banner -loglevel error -y -f x11grab -framerate 60 -window_id "$W" -i :0 -t "${BURST_SECS:-1}" \
      -c:v ffv1 "$RUN/bursts/$(printf '%04d' "$t").mkv" 2>/dev/null && ev "burst $t"
  done
}
burster 9>&- & BURSTER=$!

finish() {
  kill "$SHOOTER" 2>/dev/null || true; wait "$SHOOTER" 2>/dev/null || true
  kill "$BURSTER" 2>/dev/null || true; wait "$BURSTER" 2>/dev/null || true
  [ -x "$REPO/linux/bg-windows.sh" ] && { "$REPO/linux/bg-windows.sh" unload >/dev/null 2>&1 || true; }
  for m in "${MONS[@]}"; do kill "$m" 2>/dev/null || true; wait "$m" 2>/dev/null || true; done
  if systemctl --user is-active --quiet "$UNIT"; then ev "stop ($1)"; systemctl --user stop "$UNIT" || true; else ev "ended ($1)"; fi
  if [ -L "$RUN/play.log" ]; then rm "$RUN/play.log"; cp "$TEST/play.log" "$RUN/play.log"; fi
  for f in frames.csv frames.csv.gpu.csv; do [ -f "$TEST/$f" ] && cp "$TEST/$f" "$RUN/$f"; done
  # The crash log (unhandled exceptions, host aborts with the pipelines being made): the next run's data replaces it.
  for f in "$TEST"/data/*/crashes.log; do [ -f "$f" ] && cp "$f" "$RUN/crashes.log"; done
  echo "drawn-pipelines.txt after: $(stat -c '%y %s' "$DRAWN" 2>/dev/null || echo absent)" >> "$RUN/env.txt"
}
trap 'finish interrupted; exit 130' INT TERM

# The world's start: its log line's own UTC stamp.
running() { systemctl --user is-active --quiet "$UNIT"; }
WORLD=""
deadline=$(awk -v l="$LAUNCH" -v t="$WORLD_TIMEOUT" 'BEGIN{printf "%d", l+t}')
while [ -z "$WORLD" ] && running && [ "$(date +%s)" -lt "$deadline" ]; do
  line=$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/play.log" 2>/dev/null | grep -m1 -E "$WORLD_RE" || true)
  if [ -z "$line" ] && [ -z "${INPUT_AT:-}" ] && sed 's/\x1b\[[0-9;]*m//g' "$RUN/play.log" 2>/dev/null | grep -q "the title gets its input"; then
    # The prewarm's hold is over: the menus run, and the script presses A every few seconds until the
    # world; a load that has not begun MENU_TIMEOUT s later is a stuck menu, not a slow build.
    INPUT_AT=$(date +%s); ev "input released"
    m=$((INPUT_AT + MENU_TIMEOUT)); [ "$m" -lt "$deadline" ] && deadline=$m
  fi
  if [ -z "$line" ] && [ -z "${INPUT_AT:-}" ]; then
    # A cold translate holds the menu for half an hour: while the hold still logs its progress
    # (every 30 s, "the hold's progress"), WORLD_TIMEOUT waits on; HARD (the unit's RuntimeMaxSec) still ends it.
    last=$(sed 's/\x1b\[[0-9;]*m//g' "$RUN/play.log" 2>/dev/null | { grep "the hold's progress" || true; } | tail -n 1 | cut -d' ' -f1 || true)
    if [ -n "$last" ]; then
      t=$(date -d "$last" +%s 2>/dev/null || echo 0); m=$((t + 90))
      [ "$m" -gt "$deadline" ] && deadline=$m
    fi
  fi
  if [ -n "$line" ]; then
    WORLD=$(date -d "$(echo "$line" | cut -d' ' -f1)" +%s.%N 2>/dev/null || date +%s.%N)
    echo "$WORLD" > "$RUN/world.txt"; ev "world $line"
    echo "gtapc-bench: world starts $(awk -v w="$WORLD" -v l="$LAUNCH" 'BEGIN{printf "%.1f", w-l}') s after launch"
  else
    sleep 1
  fi
done

if [ -n "$WORLD" ]; then
  end=$(awk -v w="$WORLD" -v s="$STOP" 'BEGIN{printf "%d", w+s}'); why="world+$STOP"
else
  end=$(awk -v l="$LAUNCH" 'BEGIN{printf "%d", l}'); why="no world line (by ${WORLD_TIMEOUT}s, or ${MENU_TIMEOUT}s after the input was released)"
  running && echo "gtapc-bench: no '$WORLD_RE' line within ${WORLD_TIMEOUT}s; stopping" >&2
fi
while running && [ "$(date +%s)" -lt "$end" ]; do sleep 2; done
running || why="the game ended by itself"
finish "$why"
echo "gtapc-bench: $NAME done ($why)"
analyze "$RUN" 9>&-
