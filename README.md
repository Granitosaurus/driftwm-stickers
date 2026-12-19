# driftwm-stickers

Drop image stickers onto your [driftwm](https://github.com/malbiruk/driftwm)
canvas, as landmarks and anchor points for clusters of windows.

![demo](demo.webp)

A sticker is a small transparent window that a driftwm `widget = "movable"` window
rule turns into a canvas widget: it sits below your windows, stays out of Alt-Tab,
and you move it with the same mouse chord as a window (`mod+right` in the default
config). This repo is the thin layer on top: a menu to choose a sticker, preset
images, placement at the pointer, and keeping the stickers across restarts.

It works with stock driftwm, current `main`, with two small inconveniences (see
[Known issues](#known-issues)). It needs `widget = "movable"`, `preserve_aspect_ratio` and
`msg cursor`'s canvas position. It replaces the earlier version that used a compositor-drawn
`msg decal`; upstream chose widgets over decals.

## Use

```
driftwm-stickers            # menu with previews, drops the choice where the pointer was
driftwm-stickers add FILE   # drop a specific image
driftwm-stickers remove     # remove the topmost sticker under the pointer
driftwm-stickers remove --pick   # choose one to remove from a menu
driftwm-stickers flip       # mirror the sticker under the pointer (again to undo)
driftwm-stickers grow       # make it bigger (shrink: smaller), keeping its centre
driftwm-stickers list
```

Four things go in `~/.config/driftwm/config.toml`. The rule turns the sticker windows into
movable widgets and opens them invisible, so a sticker never flashes at the wrong spot
before it is placed:

```toml
# Top-level key: keep it above the [[window_rules]] tables.
autostart = ["driftwm-stickers restore", "driftwm-stickers watch"]

[keybindings]
"mod+s" = "spawn driftwm-stickers"
"mod+x" = "spawn driftwm-stickers remove"
"mod+z" = "spawn driftwm-stickers flip"
# Resize the sticker under the pointer (quiet when there is none). Works on any keyboard.
"mod+shift+equal" = "spawn driftwm-stickers grow"
"mod+shift+minus" = "spawn driftwm-stickers shrink"

# And with a mouse that has a notched wheel, Mod+Shift+scroll does the same. A touchpad or
# TrackPoint scrolls continuously and never triggers wheel-up/down: use the keys above.
[mouse.anywhere]
"mod+shift+wheel-up" = "spawn driftwm-stickers grow"
"mod+shift+wheel-down" = "spawn driftwm-stickers shrink"

[[window_rules]]
app_id = "org.driftwm.Sticker"
widget = "movable"
decoration = "none"
opacity = 0
preserve_aspect_ratio = true  # a resize drag keeps the picture's proportions
# Not in stock driftwm yet (see Known issues): an unknown key drops the whole config, so
# uncomment these two only on a driftwm that has them.
# snap = false              # stickers do not dock to each other
# resize_on_border = false  # no edge cursors on a sticker (it is a picture)
```

**Resizing by dragging** is the compositor's own window resize: whatever you bind `resize-window` to
(`"mod+middle" = "resize-window"` in the default config; with a keyd that turns a key into a middle
button, that key). The picture is redrawn as you drag, quickly while it moves and properly when you
pause, and the new size is saved for the next login. `grow` and `shrink` are the keyboard way.

The drop point is the pointer's spot when the menu opens, so aim first, then pick
with the mouse or keyboard.

## Staying put across restarts

driftwm forgets widgets when it exits. The placed stickers are kept in
`~/.local/state/driftwm-stickers/placed.json` (`DRIFTWM_STICKERS_STATE`).
`restore` opens the ones that are missing, where they were; `watch` follows driftwm
and saves each sticker's new spot after you move it. Both belong in `autostart`.
A sticker is only forgotten by `remove`, never by logging out.

Stickers are PNG or JPEG files in `~/.local/share/driftwm-stickers/` (override
with `DRIFTWM_STICKERS_DIR`), plus the presets that ship with the package. A
sticker of yours hides a preset with the same name. Subfolders are read, three
levels down, and become part of the name (`work/rocket`). Every sticker is sized
so its longest side is 256 canvas units (`DRIFTWM_STICKERS_SIZE`), whatever the
file's own size.

The menu is [wofi](https://hg.sr.ht/~scoopta/wofi) with image previews. wofi decodes every image
each time it opens, so the menu shows 128px thumbnails cached in
`~/.cache/driftwm-stickers/thumbs/` (`DRIFTWM_STICKERS_THUMB` sets the size; needs ImageMagick). The
first open after adding stickers makes the missing ones, a few seconds for a big folder; after that
it is instant, and an edited sticker gets a fresh thumbnail. Set
`DRIFTWM_STICKERS_MENU` to another dmenu-style command (`fuzzel --dmenu`,
`rofi -dmenu`) to swap it; those show names without previews.

`remove`, `flip`, `grow` and `shrink` act on the sticker under the pointer. Where several overlap, that is
the smallest one, and of equal size the newest. `remove --pick` chooses from a menu. A
sticker is a window you can't focus, so `mod+q` does not remove it.

Things to know about windows as stickers: a sticker appears in a fraction of a second (a big one a
little longer), it takes clicks like any widget, and it is not animated. Each one is its own tiny
process, about 1 MB of private memory however big it is shown (the window talks Wayland directly,
with no toolkit, and hands the memory it used for decoding back after each redraw). Flip and
resize are done by the running window itself, so they take well under 100 ms and never flash.
A sticker is drawn at twice its size when it is small and the picture has the detail, and 1:1 when
it is big, so a huge sticker costs the pixels you see.

## Known issues

Two window rules make stickers behave better, and stock driftwm does not have them yet. Both are
proposed upstream as draft pull requests and are in the
[Granitosaurus fork](https://github.com/Granitosaurus/driftwm):

- `snap = false` ([#363](https://github.com/malbiruk/driftwm/pull/363)): without it, a sticker docks
  to other stickers and widgets when you drag it close to one.
- `resize_on_border = false` ([#364](https://github.com/malbiruk/driftwm/pull/364)): without it, a
  sticker shows resize cursors at its edges and has an invisible resize margin. The `resize-window`
  binding resizes it either way.

Everything else works on stock driftwm. Keep the two lines out of your config until your driftwm has
them: it rejects unknown rule keys and drops the whole config (`driftwm --check-config --config FILE`
tells you before you reload).

## Install

```nix
# flake.nix inputs
driftwm-stickers.url = "github:Granitosaurus/driftwm-stickers";
driftwm-stickers.inputs.nixpkgs.follows = "nixpkgs";

# then, in a module
environment.systemPackages = [ inputs.driftwm-stickers.packages.${pkgs.system}.default ];
```

Or without nix, download `driftwm-stickers-<version>-x86_64-linux.tar.gz` from the
[latest release](https://github.com/Granitosaurus/driftwm-stickers/releases/latest), unpack it and put
its `bin/` on your `PATH`. The window in it is a static binary; you still need `bash`, `jq`, `wofi`,
`imagemagick`, `findutils`, `gawk` and `setsid` (util-linux) from your distro. To build the window
yourself it is `client/`, a Rust crate (`cargo build --release`).

## Develop

```
bash tests/smoke.sh          # stubs driftwm, the menu and the window; checks the calls and the registry
(cd client && cargo test)    # the window: scaling, premultiplied alpha, flip
python3 tools/make-presets.py   # regenerate presets/
inv release 0.3.0            # bump versions, test, tag, push, GitHub release + tarball (see tasks.py)
```

## Coming from the decal version

The earlier version drew stickers in the compositor (`msg decal`). To carry the stickers you
had placed over, run `python3 tools/import-decals.py` once (add `--dry-run` to look first). It
reads driftwm's `decals.json`, converts each position, size and flip, and writes the registry
that `restore` reads. It refuses to overwrite an existing registry and never touches the old file.
