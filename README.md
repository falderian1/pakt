# pakt

Tiny declarative package-set manager for Arch Linux. `pacman` stays authoritative:
pakt only reads your config, diffs it against the installed system, and calls
`pacman` / `makepkg` / `systemctl --user`.

Thin Python 3 entrypoint (`pakt`) with its modules in `paktlib/`, one config file
(`~/.pakt/pakt.conf`).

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
  https://github.com/you/a-pkgbuild-repo   # git PKGBUILD repo (GitHub/GitLab/any https/ssh)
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
  `local:<PKGBUILD dir>`, a git PKGBUILD repo URL (`https://…`, `ssh://…`,
  `git@host:…`) — cloned/updated at `<root>/remote/<repo>` like `pakt add <url>` does —
  or `bin:<manifest-url>` for a prebuilt `.pkg.tar.zst` (no compile on host; pakt
  verifies sha256 and runs `pacman -U`). A name not in the sync repos is treated as AUR.
  Bin manifest JSON: `pkgname`, `pkgver`, `pkgrel`, `arch`, `url`, `sha256`;
  CI publishes it as `<repo>.json` in the release. `apply` refreshes the manifest.
- `services { enable|disable|mask|unmask UNIT }` — user units.
- `aliases { name=value }` and `bashrc { ... }` — raw shell, written to
  `~/.pakt/pakt.bashrc`. Add one line to your own `~/.bashrc`:
  `. ~/.pakt/pakt.bashrc`  (pakt never edits `~/.bashrc`.)

## Commands

```
pakt apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local]
pakt upgrade [-n|--dry-run] [-y|--yes] [--check]
pakt add [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] [--rebuild-local] <pkg|dir|git-url>...
pakt remove [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...
pakt status
pakt doctor
pakt clean [-n|--dry-run] [-y|--yes] [--all] [--orphans]
pakt why <pkg>...
pakt list [--all] [--sort name|size|installed|group|help] [--limit N] [--filter Q]
pakt use <group>...
pakt groups
pakt search [--aur|--repo] <term>...
pakt pin [--apply] [-y|--yes] <pkg>=<pkgver>-<pkgrel>...
pakt unpin <pkg>...
pakt rollback [-y|--yes]
pakt export [--force|--stdout]
pakt init
pakt edit [-y|--yes]
pakt completions bash
pakt docs [--path]                    open the HTML cheatsheet (cheat sheet: docs/pakt-cheatsheet.html)
pakt help [command] | version
```

Root defaults to `~/.pakt` (override with `--root DIR` or `PAKT_ROOT`).

- `apply` installs missing repo packages (`pacman -S --needed`), pins from
  cached archives (`pacman -U`), builds AUR (`git clone` + `.SRCINFO` deps +
  `makepkg` + `pacman -U`) and local `PKGBUILD` dirs, applies `services`,
  `aliases`, `bashrc`. `--prune` removes explicit
  packages not declared in active groups.
- `add` verifies the names exist in the repos or AUR, plans only the named
  items, asks before changing anything, then writes the config (activating the
  target group in `use`) and installs. Already-declared tokens are reported, not
  duplicated; declining leaves `pakt.conf` untouched.
- `add` matches names exactly first (installed, repos, then AUR). If a name has
  no exact match, matching repo/AUR packages are listed and you pick one by
  number (`yay -S`-style) — non-interactively the list is printed with an exit 1.
- `remove` deletes declarations and runs `pacman -Rns` only for packages that are
  actually installed.
- `add <git-url>` (https:// or ssh / git@) clones a public PKGBUILD repo's default branch
  (`--depth 1`, no branch selection) to `~/.pakt/remote/<name>` and records the URL in
  the config (it resolves to that clone; an older `local:<root>/remote/<name>` line still
  works and means the same package). `apply` / `upgrade` / repeated `add` run `git pull --ff-only` in that
  clone first, so a new `pkgver-pkgrel` triggers a rebuild. `remove <git-url>` resolves the
  same name. Manage the git remote like any other repo; pakt never force-pushes anything.
- `add bin:<manifest-url>` records a prebuilt package token and installs it with
  `pacman -U`; `apply`/`upgrade` refresh its JSON manifest and compare the installed
  version. No PKGBUILD or compiler is needed on the host.
- `add` resolves each argument in a fixed order: `local:<dir>` token → https/ssh git URL
  → path or directory containing a PKGBUILD → bare package name (installed → repo →
  AUR → picker). `--path DIR` is always local and has no name fallback. Fallbacks:
  failed pull → existing clone; failed clone → cleaned up and error; non-git dir with
  a PKGBUILD under `remote/` → used as a local package with a warning.
- `install` / `uninstall` still work as deprecated aliases of `add` / `remove`.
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
~/.pakt/remote/<name>  clones of PKGBUILD git repos added by URL
```

## Packaging

`PKGBUILD` installs the script, README and bash completion:

```sh
cd ~/Projects/ai-apps/pakt && makepkg -si
```

`pakt` is `arch=(any)`, `depends=(pacman python)`, no build step. The package
installs the `pakt` launcher plus `paktlib/` under `/usr/lib/pakt/`.

## Notes / limits

- AUR builds run `makepkg` in `~/.pakt/build/<name>` as your user, no sandbox.
- AUR `upgrade`/`search --aur` use the AUR RPC (JSON, `urllib`).
- Progress/status lines go to stderr; set `PAKT_QUIET=1` to suppress them.
- No `--json`/`--tsv` output; `list` is human-facing.
- `apply` rebuilds a `local:` package when its literal `pkgver-pkgrel` differs from
  the installed version; `--rebuild-local` forces a rebuild anyway (`install
  --rebuild-local` does the same for one package).
- `upgrade` also reinstalls installed AUR packages whose upstream AUR version is
  newer (compared with `pacman`'s `vercmp`).
