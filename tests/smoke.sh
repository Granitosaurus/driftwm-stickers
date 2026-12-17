#!/usr/bin/env bash
# Smoke tests: run bin/driftwm-stickers (or $STICKERS) against a stub `driftwm`, menu and
# sticker window, and check the calls it makes and the registry it keeps.
# Needs bash, jq, coreutils, findutils, gawk and setsid (util-linux).
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/user" "$tmp/presets" "$tmp/state"
touch "$tmp/user/mine.png" "$tmp/user/clash.png" "$tmp/presets/clash.png" "$tmp/presets/preset.jpg"
echo "not an image" >"$tmp/user/notes.txt"

# Stubs use this bash's own path: a sandbox has no /usr/bin/env.
stub() { { printf '#!%s\n' "$BASH"; cat; } >"$tmp/bin/$1"; chmod +x "$tmp/bin/$1"; }

# A fake driftwm: logs its argv, answers state/cursor/subscribe, and closes windows.
stub driftwm <<'STUB'
echo "$*" >>"$CALLS"
case "$*" in
  "msg --json state") cat "$FAKE_STATE" ;;
  "msg --json cursor")
    printf '{"Ok":{"Cursor":{"x":1,"y":2,"output":"X","canvas":{"x":%s,"y":%s}}}}\n' "${POINTER_X:-12.4}" "${POINTER_Y:--40.2}" ;;
  "msg --json subscribe")
    if [ "$(head -c4 "$FAKE_STREAM")" = HOLD ]; then sleep 1234; else cat "$FAKE_STREAM"; fi ;;
  "msg close --id "*)
    args=$*
    jq --argjson id "${args##* }" '.Ok.State.windows |= map(select(.id != $id))' "$FAKE_STATE" >"$FAKE_STATE.tmp"
    mv "$FAKE_STATE.tmp" "$FAKE_STATE" ;;
esac
STUB
# A fake sticker window: "opens" itself by adding a window to the fake state.
stub driftwm-sticker-window <<'STUB'
if [ "$1" = send ]; then
  echo "send $(basename "$2" .sock) ${*:3}" >>"$CALLS"
  [ -z "${FAKE_SEND_FAIL:-}" ] || exit 1
  # A resized window takes its new size, as the real one does.
  if [ "$3" = size ]; then
    jq --arg t "sticker:$(basename "$2" .sock)" --argjson n "$4" \
      '.Ok.State.windows |= map(if .title == $t then .size = [$n, $n] else . end)' "$FAKE_STATE" >"$FAKE_STATE.tmp"
    mv "$FAKE_STATE.tmp" "$FAKE_STATE"
  fi
  exit 0
fi
echo "window $*" >>"$CALLS"
title=''
while [ $# -gt 0 ]; do [ "$1" = --title ] && title=$2; shift; done
n=$(($(cat "$FAKE_STATE.n" 2>/dev/null || echo 100) + 1))
echo "$n" >"$FAKE_STATE.n"
jq --arg t "$title" --argjson n "$n" \
  '.Ok.State.windows += [{id: $n, app_id: "org.driftwm.Sticker", title: $t, position: [0, 0], size: [256, 256]}]' \
  "$FAKE_STATE" >"$FAKE_STATE.tmp"
mv "$FAKE_STATE.tmp" "$FAKE_STATE"
STUB
# A fake menu that "chooses" the name in $CHOICE and records what it was offered.
stub menu <<'STUB'
echo menu >>"$CALLS"
cat >"$OFFERED"
printf '%s\n' "$CHOICE"
STUB

export PATH="$tmp/bin:$PATH" CALLS="$tmp/calls" OFFERED="$tmp/offered"
export DRIFTWM_STICKERS_DIR="$tmp/user" DRIFTWM_STICKERS_PRESETS="$tmp/presets"
export DRIFTWM_STICKERS_STATE="$tmp/state" DRIFTWM_STICKERS_MENU="$tmp/bin/menu"
export XDG_RUNTIME_DIR="$tmp/run" FAKE_STATE="$tmp/state.json" FAKE_STREAM="$tmp/stream" DRIFTWM_STICKERS_TIMEOUT=2
stickers=${STICKERS:-$here/bin/driftwm-stickers}
reg=$tmp/state/placed.json

fail() { echo "FAIL: $*" >&2; echo "--- calls:" >&2; cat "$CALLS" >&2; echo "--- registry:" >&2; cat "$reg" >&2 || true; exit 1; }
reset() {
  : >"$CALLS" && : >"$OFFERED" && rm -f "$reg" "$FAKE_STATE.n" "$FAKE_STREAM"
  echo '{"Ok":{"State":{"windows":[]}}}' >"$FAKE_STATE"
  unset POINTER_X POINTER_Y FAKE_SEND_FAIL
}
# stickers_json 'ID X Y W H' ...: windows already on the canvas
windows() {
  local line out='[]'
  for line in "$@"; do
    read -r id wid x y w h <<<"$line"
    out=$(jq --arg t "sticker:$id" --argjson i "$wid" --argjson x "$x" --argjson y "$y" --argjson w "$w" --argjson h "$h" \
      '. + [{id: $i, app_id: "org.driftwm.Sticker", title: $t, position: [$x, $y], size: [$w, $h]}]' <<<"$out")
  done
  jq -n --argjson w "$out" '{Ok: {State: {windows: $w}}}' >"$FAKE_STATE"
}
registry() { jq -c "$1" "$reg"; }

# --- pick -----------------------------------------------------------------------
reset
CHOICE=mine "$stickers" pick
[ "$(sort "$OFFERED" | cut -f1 | paste -sd,)" = "clash,mine,preset" ] || fail "menu offers each sticker once: $(cat "$OFFERED")"
[ "$(grep -n -m1 -E "cursor|menu" "$CALLS" | cut -d: -f2)" = "msg --json cursor" ] || fail "the spot is noted before the menu opens"
grep -qE "^window $tmp/user/mine.png --title sticker:([0-9a-f]+) --size 256 --control $tmp/run/driftwm-stickers/[0-9a-f]+\.sock$" "$CALLS" || fail "pick opens a sticker window at the default size, listening for commands: $(cat "$CALLS")"
grep -qE "^msg move --id 101 -- 12 -40$" "$CALLS" || fail "the sticker is moved to where the pointer was (rounded)"
grep -qE "^msg opacity --id 101 1$" "$CALLS" || fail "the sticker is revealed once placed"
jq -e '.[0].name == "mine"' "$reg" >/dev/null || fail "pick remembers the sticker's name"
jq -e 'length == 1 and (.[0] | .x == 12 and .y == -40 and .size == 256 and .flip == false and (.file | endswith("/mine.png")))' "$reg" >/dev/null || fail "the placed sticker is saved"

reset; CHOICE=clash "$stickers" pick
grep -q "^window $tmp/user/clash.png " "$CALLS" || fail "a user sticker hides the preset of the same name"

reset; CHOICE= "$stickers" pick
grep -q "^window" "$CALLS" && fail "a dismissed menu places nothing"

# --- add ------------------------------------------------------------------------
reset
"$stickers" add "$tmp/user/mine.png" 500 -250
grep -qE "^msg move --id 101 -- 500 -250$" "$CALLS" || fail "add FILE X Y places at those coordinates"
grep -q "msg --json cursor" "$CALLS" && fail "explicit coordinates need no pointer"
"$stickers" add "$tmp/nope.png" 2>/dev/null && fail "a missing file is refused"
[ "$(registry length)" = 1 ] || fail "a refused sticker is not saved"

# --- remove ---------------------------------------------------------------------
reset
echo '[{"id":"big","file":"/f/big.png","x":0,"y":0,"size":256,"flip":false},{"id":"small","file":"/f/small.png","x":12,"y":-40,"size":64,"flip":false}]' >"$reg"
windows 'big 1 0 0 256 256' 'small 2 12 -40 64 64'
"$stickers" remove
grep -qE "^msg close --id 2$" "$CALLS" || fail "remove takes the smallest sticker under the pointer, the one you can see"
[ "$(registry '[.[].id] | join(",")')" = '"big"' ] || fail "a removed sticker leaves the registry"

# Two of the same size on top of each other: the newest (highest window id) is the one hit.
reset
echo '[{"id":"old","file":"/f/o.png","x":0,"y":0,"size":256,"flip":false},{"id":"new","file":"/f/n.png","x":10,"y":10,"size":256,"flip":false}]' >"$reg"
windows 'old 5 0 0 256 256' 'new 9 10 10 256 256'
POINTER_X=5 POINTER_Y=5 "$stickers" remove
grep -qE "^msg close --id 9$" "$CALLS" || fail "of two equal stickers under the pointer, the newest goes"
[ "$(registry '[.[].id] | join(",")')" = '"old"' ] || fail "only the newest left the registry"

windows 'big 1 0 0 256 256'
POINTER_X=900 POINTER_Y=900 "$stickers" remove 2>/dev/null && fail "remove with nothing under the pointer fails"

# --- flip -----------------------------------------------------------------------
reset
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":256,"flip":false}]' >"$reg"
windows 'big 1 10 20 256 256'
POINTER_X=10 POINTER_Y=20 "$stickers" flip
grep -qE "^send big flip on$" "$CALLS" || fail "flip asks the running window to mirror itself: $(cat "$CALLS")"
grep -q "^msg close" "$CALLS" && fail "flip does not close the window"
grep -q "^window" "$CALLS" && fail "or open another"
[ "$(registry '.[0].flip')" = true ] || fail "the flip is saved"
POINTER_X=10 POINTER_Y=20 "$stickers" flip
grep -qE "^send big flip off$" "$CALLS" || fail "flipping again turns it back"
[ "$(registry '.[0].flip')" = false ] || fail "and that is saved"

# A window that does not listen (opened by an older version) is re-opened mirrored in place.
reset
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":256,"flip":false}]' >"$reg"
windows 'big 1 10 20 256 256'
FAKE_SEND_FAIL=1 POINTER_X=10 POINTER_Y=20 "$stickers" flip
grep -qE "^msg close --id 1$" "$CALLS" || fail "a window that does not listen is closed"
grep -qE "^window /f/big.png --title sticker:big --size 256 --control [^ ]+ --flip$" "$CALLS" || fail "and re-opened mirrored: $(cat "$CALLS")"
grep -qE "^msg move --id 101 -- 10 20$" "$CALLS" || fail "where it was"
[ "$(registry '.[0].flip')" = true ] || fail "the flip is saved"

# --- grow / shrink -----------------------------------------------------------------
reset
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":256,"flip":false}]' >"$reg"
windows 'big 1 10 20 256 256'
POINTER_X=10 POINTER_Y=20 "$stickers" grow
grep -qE "^send big size 287$" "$CALLS" || fail "grow asks for one step more (12%): $(cat "$CALLS")"
grep -qE "^msg move --id 1 -- 10 20$" "$CALLS" || fail "and puts the centre back where it was"
[ "$(registry '.[0].size')" = 287 ] || fail "the new size is saved"
reset
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":256,"flip":false}]' >"$reg"
windows 'big 1 10 20 256 256'
POINTER_X=10 POINTER_Y=20 "$stickers" shrink
grep -qE "^send big size 229$" "$CALLS" || fail "shrink asks for one step less: $(cat "$CALLS")"
[ "$(registry '.[0].size')" = 229 ] || fail "and saves it"
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":33,"flip":false}]' >"$reg"; : >"$CALLS"
POINTER_X=10 POINTER_Y=20 "$stickers" shrink
grep -qE "^send big size 32$" "$CALLS" || fail "a sticker stops getting smaller at 32: $(cat "$CALLS")"
: >"$CALLS"; POINTER_X=10 POINTER_Y=20 "$stickers" shrink
grep -q "^send" "$CALLS" && fail "at the smallest size shrink does nothing"
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":4000,"flip":false}]' >"$reg"; : >"$CALLS"
POINTER_X=10 POINTER_Y=20 "$stickers" grow
grep -q "^send" "$CALLS" && fail "and grow stops at 4000"
# With nothing under the pointer they stay quiet, so they can sit on a mouse wheel.
reset
windows 'big 1 10 20 256 256'
POINTER_X=900 POINTER_Y=900 "$stickers" grow 2>"$tmp/err" || fail "grow with no sticker under the pointer is not an error"
POINTER_X=900 POINTER_Y=900 "$stickers" shrink 2>>"$tmp/err" || fail "nor is shrink"
[ ! -s "$tmp/err" ] || fail "and neither says anything: $(cat "$tmp/err")"
# A window that does not listen is re-opened at the new size.
reset
echo '[{"id":"big","file":"/f/big.png","x":10,"y":20,"size":256,"flip":true}]' >"$reg"
windows 'big 1 10 20 256 256'
FAKE_SEND_FAIL=1 POINTER_X=10 POINTER_Y=20 "$stickers" grow
grep -qE "^window /f/big.png --title sticker:big --size 287 --control [^ ]+ --flip$" "$CALLS" || fail "grow re-opens a window that does not listen, at the new size: $(cat "$CALLS")"

# --- restore ----------------------------------------------------------------------
reset
echo "[{\"id\":\"here\",\"file\":\"$tmp/user/mine.png\",\"x\":1,\"y\":2,\"size\":256,\"flip\":false},{\"id\":\"gone\",\"file\":\"$tmp/user/clash.png\",\"x\":-300,\"y\":400,\"size\":128,\"flip\":true},{\"id\":\"lost\",\"file\":\"$tmp/missing.png\",\"x\":0,\"y\":0,\"size\":256,\"flip\":false}]" >"$reg"
windows 'here 7 1 2 256 256'
"$stickers" restore 2>/dev/null
grep -qE "^window $tmp/user/clash.png --title sticker:gone --size 128 --control [^ ]+ --flip$" "$CALLS" || fail "restore re-opens a missing sticker as it was"
grep -qE "^msg move --id 101 -- -300 400$" "$CALLS" || fail "restore puts it back where it was"
[ "$(grep -c '^window' "$CALLS")" = 1 ] || fail "restore leaves stickers that are already up, and skips files that are gone"
[ "$(registry length)" = 3 ] || fail "restore never drops a registry entry"

# A preset's file moves with every package update: restore finds it again by its name.
reset
echo "[{\"id\":\"old\",\"name\":\"preset\",\"file\":\"/nix/store/old-version/preset.jpg\",\"x\":7,\"y\":8,\"size\":256,\"flip\":false}]" >"$reg"
"$stickers" restore 2>/dev/null
grep -qE "^window $tmp/presets/preset.jpg --title sticker:old " "$CALLS" || fail "restore re-resolves a sticker by name when its file has moved: $(cat "$CALLS")"
jq -e '.[0].file | endswith("/presets/preset.jpg")' "$reg" >/dev/null || fail "the new file is remembered"

# --- watch ------------------------------------------------------------------------
reset
echo '[{"id":"a","file":"/f/a.png","x":0,"y":0,"size":256,"flip":false},{"id":"b","file":"/f/b.png","x":5,"y":5,"size":256,"flip":false}]' >"$reg"
# Two snapshots, then the stream ends (driftwm exiting): only `a` is on the canvas.
for pos in '[1,1]' '[40,-60]'; do
  echo "{\"State\":{\"windows\":[{\"id\":1,\"app_id\":\"org.driftwm.Sticker\",\"title\":\"sticker:a\",\"position\":$pos,\"size\":$([ "$pos" = '[40,-60]' ] && echo '[300,180]' || echo '[256,256]')},{\"id\":2,\"app_id\":\"kitty\",\"title\":\"x\",\"position\":[9,9],\"size\":[1,1]}]}}"
done >"$FAKE_STREAM"
timeout 10 "$stickers" watch || fail "watch ends when the stream ends"
[ "$(registry '[.[] | select(.id == "a") | .x, .y] | @csv' | tr -d '"')" = "40,-60" ] || fail "watch saves where a sticker was moved to: $(cat "$reg")"
[ "$(registry '.[] | select(.id == "a") | .size')" = 300 ] || fail "watch saves the size a sticker was dragged to (its longest side): $(cat "$reg")"
[ "$(registry '.[] | select(.id == "b") | .size')" = 256 ] || fail "and leaves the size of one with no window alone"
[ "$(registry '[.[] | select(.id == "b") | .x, .y] | @csv' | tr -d '"')" = "5,5" ] || fail "watch keeps stickers that have no window right now"
: >"$FAKE_STREAM"
timeout 10 "$stickers" watch || fail "an empty stream is fine"
[ "$(registry length)" = 2 ] || fail "a logout (no stickers left) never empties the registry"

# Stopping `watch` stops the stream behind it, too.
reset
echo '[]' >"$reg"
echo 'HOLD' >"$FAKE_STREAM"
timeout 2 "$stickers" watch || true
sleep 0.3
pgrep -f "sleep 1234" >/dev/null && { pkill -f "sleep 1234"; fail "watch left its stream running after being stopped"; }

# --- misc -------------------------------------------------------------------------
[ "$("$stickers" dirs | paste -sd,)" = "$tmp/user,$tmp/presets" ] || fail "dirs lists the user folder, then the presets"
"$stickers" bogus 2>/dev/null && fail "an unknown command fails"
"$stickers" --help | grep -q "restore" || fail "--help documents the commands"

echo "ok"
