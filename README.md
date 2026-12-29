# pakt

Tiny declarative package-set manager for Arch Linux. `pacman` stays authoritative:
pakt only reads your config, diffs it against the installed system, and calls
`pacman` / `makepkg` / `systemctl --user`.

Single Python 3 script (`pakt`), one config file (`~/.pakt/pakt.conf`).

## Config

`~/.pakt/pakt.conf` — line oriented, whitespace separated, no quotes,
`#` starts a comment:

```sh
# active groups
use { base dev }

group base {
  base linux linux-firmware linux-headers
  jq=1.8.1-2          # version pin
  aur:spotify          # force AUR build
  local:~/Projects/ai-apps/pakt
}

group dev {
  helix rust git
}

# per-user systemd units (systemctl --user)
services {
  enable pipewire.socket
}

# rendered to ~/.pakt/pakt.bashrc
aliases {
  ll=ls -l
}
bashrc {
  export EDITOR=helix
  comfy-run() {
    systemctl start docker && docker run --rm docker.io/yanwk/comfyui-boot:rocm
  }
}
```

- `use { ... }` — groups applied by `pakt apply`.
- `group NAME { ... }` — package tokens: `name`, `aur:name`, `name=version`,
  `local:<PKGBUILD dir>`. A name not in the sync repos is treated as AUR.
- `services { enable|disable|mask|unmask UNIT }` — user units.
- `aliases { name=value }` and `bashrc { ... }` — raw shell, written to
  `~/.pakt/pakt.bashrc`. Add one line to your own `~/.bashrc`:
  `. ~/.pakt/pakt.bashrc`  (pakt never edits `~/.bashrc`.)

## Commands

```
pakt apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local]
pakt upgrade [-n|--dry-run] [-y|--yes] [--check]
pakt install [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] <pkg|dir>...
pakt uninstall [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...
pakt status
pakt doctor
pakt clean [-n|--dry-run] [-y|--yes] [--all] [--orphans]
pakt why <pkg>...
pakt list [--all] [--sort name|size|installed|group|help] [--limit N] [--filter Q]
pakt use <group>...
pakt search [--aur|--repo] <term>...
pakt pin [--apply] [-y|--yes] <pkg>=<pkgver>-<pkgrel>...
pakt unpin <pkg>...
pakt rollback [-y|--yes]
pakt export [--force|--stdout]
pakt init
pakt edit [-y|--yes]
pakt completions bash
pakt help [command] | version
```

Root defaults to `~/.pakt` (override with `--root DIR` or `PAKT_ROOT`).

- `apply` installs missing repo packages (`pacman -S --needed`), pins from
  cached archives (`pacman -U`), builds AUR (`git clone` + `.SRCINFO` deps +
  `makepkg` + `pacman -U`) and local `PKGBUILD` dirs, applies `services`,
  `aliases`, `bashrc`. `--prune` removes explicit
  packages not declared in active groups.
- `install` edits the config and installs only the named items.
- `pin`/`unpin` rewrite `name=version` tokens in the config.
- `edit` opens the config in `$VISUAL`/`$EDITOR` (fallback nano/vim/vi),
  validates it, and offers to apply.
- `rollback` restores `~/.pakt/state.prev` (snapshot taken before each
  apply/install): removes packages added since, restores old versions from
  `~/.pakt/store` or pacman's cache (`pacman -U`).

## State

```
~/.pakt/state          name<TAB>version<TAB>E|D   snapshot after apply/install
~/.pakt/state.prev     snapshot before
~/.pakt/store          built package archives (rollback source)
~/.pakt/build          AUR / local build dirs
```

## Packaging

`PKGBUILD` installs the script, README and bash completion:

```sh
cd ~/Projects/ai-apps/pakt && makepkg -si
```

`pakt` is `arch=(any)`, `depends=(pacman python)`, no build step.

## Notes / limits

- AUR builds run `makepkg` in `~/.pakt/build/<name>` as your user, no sandbox.
- AUR `upgrade`/`search --aur` use the AUR RPC (JSON, `urllib`).
- No `--json`/`--tsv` output; `list` is human-facing.
- `apply` does not rebuild an already installed `local:` package unless
  `--rebuild-local` is given.
