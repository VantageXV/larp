#!/usr/bin/env bash
# Test boots in the background: while loaded, a KWin script keeps the game's windows (larp's window and
# any Wine/Proton console window: class steam_app_default / wineconsole / conhost.exe / larp.exe, or a
# caption naming larp) below every other window and gives focus back to the window that had it.
# Nothing persistent: the script lives only in the running KWin and is unloaded at the bench's end.
# Usage: linux/bg-windows.sh load | unload.   gtapc-bench.sh calls it; BG_WINDOWS=0 turns it off.
# (Window grabs still work: XWayland keeps every X11 window's own contents, covered or not.)
set -uo pipefail
NAME=gtapc-bench-bg
QDBUS=$(command -v qdbus6 || command -v qdbus || true)
[ -n "$QDBUS" ] || { echo "bg-windows: no qdbus; windows open as usual" >&2; exit 0; }
case "${1:-}" in
  load)
    "$QDBUS" org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$NAME" >/dev/null 2>&1 || true
    JS=${XDG_RUNTIME_DIR:-/tmp}/$NAME.js
    cat > "$JS" <<'EOF'
function isGame(w) {
    if (!w) return false;
    var c = String(w.resourceClass || "").toLowerCase();
    var n = String(w.resourceName || "").toLowerCase();
    var t = String(w.caption || "");
    return c === "steam_app_default" || c === "wineconsole" || c === "conhost.exe" || c === "larp.exe"
        || n === "larp.exe" || n === "conhost.exe" || /(^|\s)larp(\s|$)/.test(t);
}
var prev = isGame(workspace.activeWindow) ? null : workspace.activeWindow;
function sink(w) {
    if (!isGame(w)) return;
    w.keepAbove = false;
    w.keepBelow = true;
}
workspace.windowList().forEach(sink);
workspace.windowAdded.connect(sink);
workspace.windowActivated.connect(function (w) {
    if (!w) return;
    if (isGame(w)) {
        sink(w);
        if (prev && !prev.deleted) workspace.activeWindow = prev;
    } else {
        prev = w;
    }
});
EOF
    id=$("$QDBUS" org.kde.KWin /Scripting org.kde.kwin.Scripting.loadScript "$JS" "$NAME" 2>/dev/null) || id=""
    if [ -n "$id" ] && [ "$id" -ge 0 ] 2>/dev/null; then
      "$QDBUS" org.kde.KWin "/Scripting/Script$id" org.kde.kwin.Script.run >/dev/null 2>&1 \
        || "$QDBUS" org.kde.KWin /Scripting org.kde.kwin.Scripting.start >/dev/null 2>&1 || true
      echo "bg-windows: loaded (script $id)"
    else
      echo "bg-windows: KWin did not load the script; windows open as usual" >&2
    fi ;;
  unload)
    "$QDBUS" org.kde.KWin /Scripting org.kde.kwin.Scripting.unloadScript "$NAME" >/dev/null 2>&1 || true
    echo "bg-windows: unloaded" ;;
  *) echo "usage: $0 load|unload" >&2; exit 2 ;;
esac
