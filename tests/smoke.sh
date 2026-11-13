#!/usr/bin/env bash
# Smoke tests: run bin/driftwm-stickers (or $STICKERS) against stub `driftwm` and menu commands
# and check the calls it makes. Needs bash, jq, coreutils, findutils.
set -euo pipefail

here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/bin" "$tmp/user" "$tmp/presets"
touch "$tmp/user/mine.png" "$tmp/user/clash.png" "$tmp/presets/clash.png" "$tmp/presets/preset.jpg"
echo "not an image" >"$tmp/user/notes.txt"

# A fake driftwm that logs its argv and answers `decal list` from $FAKE_LIST.
# Stubs use this bash's own path: a sandbox has no /usr/bin/env.
{ printf '#!%s\n' "$BASH"; cat; } >"$tmp/bin/driftwm" <<'STUB'
echo "$*" >>"$CALLS"
case "$*" in
  *"decal list"*) cat "$FAKE_LIST" ;;
  "msg pointer") [ -z "${NO_POINTER:-}" ] || exit 1; echo "12.5 -40" ;;
esac
STUB
# A fake menu that "chooses" the name in $CHOICE and records what it was offered.
{ printf '#!%s\n' "$BASH"; cat; } >"$tmp/bin/menu" <<'STUB'
echo menu >>"$CALLS"
cat >"$OFFERED"
printf '%s\n' "$CHOICE"
STUB
chmod +x "$tmp/bin/driftwm" "$tmp/bin/menu"

export PATH="$tmp/bin:$PATH" CALLS="$tmp/calls" OFFERED="$tmp/offered"
export DRIFTWM_STICKERS_DIR="$tmp/user" DRIFTWM_STICKERS_PRESETS="$tmp/presets"
export DRIFTWM_STICKERS_MENU="$tmp/bin/menu" FAKE_LIST="$tmp/list.json"
stickers=${STICKERS:-$here/bin/driftwm-stickers}

fail() { echo "FAIL: $*" >&2; exit 1; }
reset() { : >"$CALLS"; : >"$OFFERED"; }

reset; CHOICE=mine "$stickers" pick
grep -qx "msg decal add $tmp/user/mine.png 12.5 -40 --fit 256" "$CALLS" || fail "pick drops the chosen sticker at the default size, where the pointer was: $(cat "$CALLS")"
[ "$(grep -n -m1 -E "pointer|menu" "$CALLS" | cut -d: -f2)" = "msg pointer" ] || fail "the spot is noted before the menu opens: $(cat "$CALLS")"

reset; CHOICE=preset "$stickers" pick
grep -qx "msg decal add $tmp/presets/preset.jpg 12.5 -40 --fit 256" "$CALLS" || fail "presets are offered and JPEG works"

reset; CHOICE=clash "$stickers" pick
grep -qx "msg decal add $tmp/user/clash.png 12.5 -40 --fit 256" "$CALLS" || fail "a user sticker hides a preset of the same name"
[ "$(grep -c '^clash$' "$OFFERED")" = 1 ] || fail "a clashing name is offered once"
grep -q 'notes' "$OFFERED" && fail "non-image files are not offered"

reset; CHOICE= "$stickers" pick
! grep -q "decal add" "$CALLS" || fail "dismissing the menu places nothing"

reset; NO_POINTER=1 CHOICE=mine "$stickers" pick
grep -qx "msg decal add $tmp/user/mine.png --fit 256" "$CALLS" || fail "without msg pointer the sticker lands under the pointer: $(cat "$CALLS")"

reset; DRIFTWM_STICKERS_SIZE=96 CHOICE=mine "$stickers" pick
grep -q -- '--fit 96' "$CALLS" || fail "DRIFTWM_STICKERS_SIZE sets the size"

reset; "$stickers" add "$tmp/user/mine.png"
grep -qx "msg decal add $tmp/user/mine.png --fit 256" "$CALLS" || fail "add drops a file directly"

reset; "$stickers" remove
grep -qx "msg decal remove" "$CALLS" || fail "remove hits the sticker under the pointer"

reset; "$stickers" flip
grep -qx "msg decal flip" "$CALLS" || fail "flip mirrors the sticker under the pointer: $(cat "$CALLS")"

cat >"$tmp/list.json" <<'JSON'
{"Ok":{"Decals":[{"id":4,"path":"/x/rocket.png","position":[0,0],"scale":1},{"id":9,"path":"/x/moon.png","position":[0,0],"scale":1}]}}
JSON
reset; CHOICE="9: moon.png" "$stickers" remove --pick
grep -qx "msg decal remove 9" "$CALLS" || fail "remove --pick removes the chosen id: $(cat "$CALLS")"

if "$stickers" add "$tmp/missing.png" 2>/dev/null; then fail "a missing file is an error"; fi
if "$stickers" bogus 2>/dev/null; then fail "an unknown command is an error"; fi
[ "$("$stickers" dirs | wc -l)" = 2 ] || fail "dirs lists both folders"

echo "smoke: ok"
