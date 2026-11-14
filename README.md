# driftwm-stickers

Drop image stickers onto your [driftwm](https://github.com/malbiruk/driftwm)
canvas, as landmarks and anchor points for clusters of windows.

<video src="demo.mp4" controls muted width="100%">
  <a href="demo.mp4">demo.mp4</a>
</video>

A sticker is a driftwm **decal**: a still image the compositor draws at a canvas
coordinate, below every window. It can't be dragged, snapped or tiled, stays out
of Alt-Tab, and survives restarts. This repo is the thin layer on top: a menu to
choose a sticker, preset images, and (later) generating new ones from a prompt.
It needs a driftwm with `msg decal` (branch `decals` in the
[Granitosaurus fork](https://github.com/Granitosaurus/driftwm)). Placing where
the pointer was when the menu opened needs `msg pointer` (branch `decals-move`);
without it the sticker lands under the pointer after you choose.

## Use

```
driftwm-stickers            # menu with previews, drops the choice where the pointer was
driftwm-stickers add FILE   # drop a specific image
driftwm-stickers remove     # remove the topmost sticker under the pointer
driftwm-stickers remove --pick   # choose one to remove from a menu
driftwm-stickers flip       # mirror the sticker under the pointer (again to undo)
driftwm-stickers list
```

Bind it in `~/.config/driftwm/config.toml`. The drop point is the pointer's spot
when the menu opens, so aim first, then pick with the mouse or keyboard:

```toml
[keybindings]
"mod+s" = "spawn driftwm-stickers"
"mod+x" = "spawn driftwm-stickers remove"
"mod+z" = "spawn driftwm-stickers flip"
```

Stickers are PNG or JPEG files in `~/.local/share/driftwm-stickers/` (override
with `DRIFTWM_STICKERS_DIR`), plus the presets that ship with the package. A
sticker of yours hides a preset with the same name. Subfolders are read, three
levels down, and become part of the name (`work/rocket`). Every sticker is sized
so its longest side is 256 canvas units (`DRIFTWM_STICKERS_SIZE`), whatever the
file's own size.

The menu is [wofi](https://hg.sr.ht/~scoopta/wofi) with image previews. Set
`DRIFTWM_STICKERS_MENU` to another dmenu-style command (`fuzzel --dmenu`,
`rofi -dmenu`) to swap it; those show names without previews.

Removing is not `mod+q`: a sticker is not a window, so it can't be focused. Point
at it and use `remove`, or `remove --pick`.

## Install

```nix
# flake.nix inputs
driftwm-stickers.url = "github:Granitosaurus/driftwm-stickers";
driftwm-stickers.inputs.nixpkgs.follows = "nixpkgs";

# then, in a module
environment.systemPackages = [ inputs.driftwm-stickers.packages.${pkgs.system}.default ];
```

Or without nix, copy `bin/driftwm-stickers` onto your `PATH` (needs `bash`, `jq`,
`wofi`, `findutils`, `gawk`).

## Develop

```
bash tests/smoke.sh          # stubs driftwm and the menu; checks the calls made
python3 tools/make-presets.py   # regenerate presets/
```

## Not yet

- Generating a sticker from a prompt (the plan: a `generate` command that writes
  into the sticker folder and drops the result, model pluggable).
- A "jump to sticker" picker (`driftwm msg camera X Y` on the chosen decal).
- Moving a placed sticker without removing and re-adding it.
