# pakt

Tiny declarative package-set manager for Arch Linux. Single static-ish Rust binary, std-only (no crates), no daemon, no own package store — **pacman stays authoritative** and executes every system change.

## Config: `~/.pakt/pakt.conf`

Plain text, no quotes. `#` comments, whitespace-separated packages, `{ }` blocks.

```text
# active groups (switch DE by editing this line)
use { base kde }

group base {
  base linux linux-firmware base-devel networkmanager
  helix git btop starship
}

group kde {
  plasma-desktop bluedevil kscreen plasma-pa dolphin konsole sddm
  # pin an exact version with name=version (full pkgver-pkgrel):
  # jq=1.8.1-2
}

group gnome {
  gnome gdm
}

# AUR packages are auto-detected. Prefix with aur: to force an AUR build
# when the same name exists in the official repos.
group extra {
  floorp-bin vscodium-bin telegram-desktop-bin slack-desktop-bin
  aur:spotify
}

# Per-user systemd units (systemctl --user only; no system units):
services {
  enable pipewire.socket
  disable bluetooth.service
}

# Managed shell block: aliases + raw bashrc lines (written to
# ~/.config/pakt/shell.sh and sourced from ~/.bashrc).
aliases {
  ll=ls -l
  gs=git status
}

bashrc {
  export EDITOR=helix
}
```

Rules:
- `use { ... }` selects the active groups; can span lines. Entries can carry an
  env condition: `laptop if PAKT_LAPTOP=1`, `work if PAKT_MODE=work`, `desktop if !PAKT_LAPTOP`.
  A bare `VAR` is true when set and not empty/`0`/`false`/`no`/`off`; `VAR=value` is exact;
  `!` negates. Disabled groups stay declared but contribute no packages.
- `group NAME { ... }` defines a group; packages may be on one or many lines.
- Resolution: official sync repos first; otherwise AUR.
- Local packages: `local:<dir>` points at a PKGBUILD directory (e.g. `local:~/Projects/ai-apps/pakt`). `pakt install .` (or `./dir`, absolute/`~` path, or a directory containing `PKGBUILD`) adds it as `local:<abs-path>` automatically; `pakt install --no-apply .` only edits config. `pakt apply` builds it with `makepkg` inside the same `bwrap` sandbox and installs with `pacman -U`; it is rebuilt when the PKGBUILD version differs from installed (or force with `pakt apply --rebuild-local`). `pakt list` shows them as `SRC=local`.
- Version pins: append `=<pkgver>-<pkgrel>` to a package (e.g. `jq=1.8.1-2`). Unversioned = latest available. Pinned versions are fetched from `packages/<name>/`, pacman's cache, or downloaded from the Arch Linux Archive and installed with `pacman -U`.
- `apply` only installs what is missing — it never removes. Removing explicit packages that are not declared is explicit: `pakt apply --prune`.

## Commands

```
pakt apply [-n] [-y] [--prune] [--rebuild-local] [--interactive]
                                      install missing, build AUR/local, services/shell
                                      -i/--interactive picks each planned step
pakt upgrade [-n] [-y] [--check]      pacman -Syu (pins held) + AUR/local upgrades + reconcile
                                      --check lists repo/AUR updates without root; upgrade checks Arch news
pakt install [-g GROUP] [-y] [--no-apply] [--path DIR] <pkg|dir>...
                                      add to config and install only named package(s)
pakt install -y --curl NAME=URL | --curl NAME COMMAND [--curl-check CMD]
                                      run external installer in isolated HOME
                                      (~/.pakt/curl/NAME/home); rollback removes it
pakt uninstall [-n] [-y] [--config-only] <pkg|dir>...
                                      remove from config and uninstall (pacman -Rns)
pakt status                            show what apply would do (and undeclared count)
pakt doctor                            validate config + check tools, conflicts, AUR, disk (+ fix hints)
pakt clean [-n] [-y] [--all] [--orphans]  clean build dirs/cache/archives; --orphans removes orphans
pakt why <pkg>...                      declaration, install reason, reverse + forward deps
pakt list [opts]                      declared packages: version, size, ↑ update, date, group
      --all --repo --aur --local --updates --missing --pinned
      --sort name|src|size|installed|latest|updated|group|update [--reverse]
      --limit N | --top N   --filter TEXT | --grep TEXT   --tsv --json --no-header --no-summary
pakt list --versions [--all] <pkg>...  versions: installed, cached, Arch Linux Archive
pakt use <group>...                    rewrite the 'use' line
pakt search [--aur|--repo] [--json] [--install] <term>...  official repos (pacman -Ss) + AUR (RPC search)
pakt pin [--apply] [-y] <pkg>=<ver>... pin exact versions; --apply installs them (ALA fallback)
pakt unpin <pkg>...                    drop version pins
pakt rollback [-y]                     replay the previous package set (state.prev)
pakt export [--force|--stdout]         write pakt.conf from current explicit packages (keeps groups/pins/aur:/local:)
pakt init                              write a starter pakt.conf
pakt edit [-y]                         edit pakt.conf in $EDITOR, validate, offer apply
pakt completions bash                  print shell completion script
pakt version | help
```

`pakt.conf` is designed to be edited directly; `pakt doctor` validates it and the
environment, and `pakt apply` converges the system to it. `pakt edit` opens
`pakt.conf` in `$VISUAL`/`$EDITOR` (fallback `nano`/`vim`/`vi`), validates the
result, and asks to apply; `-y` applies without asking. The generated
`~/.config/pakt/shell.sh` installs a `PROMPT_COMMAND` hook: open shells reload
changed aliases at the next prompt (one `source ~/.bashrc` needed the first
time the hook is installed). Largest installed packages:
`pakt list --all --sort size --limit 20`.

`pakt install` only builds/installs the package(s) named on the command line (other
declared packages are left to `pakt apply`). `--curl NAME=URL` runs
`curl -fsSL URL | bash`; `--curl NAME COMMAND` runs an arbitrary shell command.
Installers get an isolated `HOME=<root>/curl/NAME/home`, `XDG_*` dirs under it,
`PAKT_PREFIX` and `PAKT_HOME`; `--curl-check CMD` skips when already installed.
Rollback diffs `curl.state.prev` with `curl.state`: entries added/changed by the
last apply/install are removed in reverse order by deleting their isolated
`curl/<name>/` directories automatically — no uninstall command is needed.

`apply` only converges the config (missing packages, pins, AUR/local, services,
shell); it does not upgrade already-installed repo packages. `upgrade` runs
`pacman -Syu` (holding pins), rebuilds/upgrades AUR/local packages, then applies.
`upgrade --check` lists available repo/AUR updates without root, and `status`
prints a hint when updates exist. `upgrade` also fetches the Arch Linux news
feed with `curl` and prints unread headlines before major upgrades; `news.seen`
records the last successful news check.
`pakt clean --orphans` removes orphaned dependency packages (`pacman -Qdtq`).

`--root DIR` or `PAKT_ROOT` changes `~/.pakt`.

Output is colored on a TTY and follows `NO_COLOR`; force with `PAKT_COLOR=always`
or disable with `PAKT_COLOR=never`. Pipes, `--tsv`, and `--json` stay plain.

## Footprint: `~/.pakt/`

```
pakt.conf                  single config (copy-paste between machines)
pakt.conf.bak              previous config (written on every config edit/export)
state                      last applied package set: name<TAB>version<TAB>E|D
state.prev                 previous package set (undo point)
news.seen                  Unix timestamp of the last successful Arch news check
packages/<name>/           cached .pkg.tar.zst archives
recipes/                   generated PKGBUILDs (reserved)
build/<name>/              temporary AUR/local build dirs (removed after apply)
logs/  cache/              reserved / transient download cache (cleaned after use)
```

Config edits are atomic (temp file + rename), keep the previous config as
`pakt.conf.bak`, and `pakt use` preserves comments. Package archives are kept
only for explicit/built packages (current + previous version); `pakt clean`
removes old versions, build dirs and download cache. `--all` drops all caches.

## Apply flow

1. Parse + validate config (syntax, conflicts, required tools, AUR names, disk).
2. `pacman -Q` / `-Qqe` / `-Slq` → compute missing (repo vs AUR) and extra.
3. Print plan, ask for confirmation (unless `-y`); save `state.prev`.
4. `pacman -S --needed` missing repo packages.
5. AUR: `git clone` PKGBUILD to `build/<name>`, resolve deps (`pacman -T`, official via pacman, others recursively AUR), run `makepkg --nodeps` inside rootless `bwrap` (`--ro-bind / /`, writable build dir, private `/tmp` + `HOME`), install with `pacman -U`.
6. Only with `--prune`: `pacman -Rns` undeclared explicit packages.
7. Reconcile per-user services (`systemctl --user`) and managed `.bashrc`/aliases.
8. Save `state`, cache archives for explicit/built packages (current + previous
   version), remove build dirs, print missing optional dependencies.

Kernel, initramfs, hooks, scriptlets and keyring all stay pacman's job.

## Rollback

`state.prev` lists `name version E|D`. `pakt rollback`:
- removes packages added since then (`pacman -R`, or `-Rdd` when downgrades follow),
- restores changed/missing versions with `pacman -U` using archives from `packages/<name>/` or `/var/cache/pacman/pkg` (if any required archive is missing, version changes are skipped with a warning),
- restores dependency marks with `pacman -D --asdeps`,
- undoes curl entries added/changed since `curl.state.prev`: removes their
  isolated `curl/<name>/` directories in reverse order and restores the
  previous `curl.state` automatically (no uninstall flag/command),
- drops `state.prev` and `curl.state.prev`.

## Build

```sh
cargo build --release   # target/release/pakt (~0.5 MB, no dependencies)
cargo test
```

## Not in scope (yet)

Own package store/overlay, multi-version, isolated user profiles, generations/history, `/etc` or dotfiles management (only user `.bashrc` managed block + aliases), system systemd units, btrfs snapshots, SQLite/FTS index, git transport.
