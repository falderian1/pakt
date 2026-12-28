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
```

Rules:
- `use { ... }` selects the active groups; can span lines.
- `group NAME { ... }` defines a group; packages may be on one or many lines.
- Resolution: official sync repos first; otherwise AUR.
- Local packages: `local:<dir>` points at a PKGBUILD directory (e.g. `local:~/Projects/ai-apps/pakt`). `pakt apply` builds it with `makepkg` inside the same `bwrap` sandbox and installs with `pacman -U`; it is rebuilt when the PKGBUILD version differs from installed (or force with `pakt apply --rebuild-local`). `pakt list` shows them as `SRC=local`.
- Version pins: append `=<pkgver>-<pkgrel>` to a package (e.g. `jq=1.8.1-2`). Unversioned = latest available. Pinned versions are fetched from `packages/<name>/`, pacman's cache, or downloaded from the Arch Linux Archive and installed with `pacman -U`.
- `apply` only installs what is missing — it never removes. Removing explicit packages that are not declared is an explicit `pakt prune` (or `pakt apply --prune`).

## Commands

```
pakt apply [-n] [-y] [--prune] [--rebuild-local]   install missing, build missing AUR/local (--prune also removes undeclared)
pakt prune [-n|--dry-run] [-y|--yes]   remove explicitly installed packages not in config
pakt status                            show install plan + count of undeclared explicit packages
pakt list [opts]                      declared packages: version, size, ↑ update, date, group
      --all --repo --aur --local --updates --missing --pinned
      --sort name|src|size|installed|latest|updated|group|update [--reverse]
      --limit N | --top N   --filter TEXT | --grep TEXT   --tsv   --no-header --no-summary
pakt orphans [-n] [--remove] [-y]      list/remove orphaned dependency packages (pacman -Qdtq)
pakt check                             validate pakt.conf
pakt add [-g GROUP] <pkg>...           append packages to a group (default: base)
pakt remove <pkg>...                   remove packages from every group
pakt use <group>...                    rewrite the 'use' line
pakt search [--aur|--repo] <term>...   official repos (pacman -Ss) + AUR (RPC search)
pakt versions [--all] <pkg>...         list versions: installed, cached, Arch Linux Archive
pakt pin <pkg>=<ver>...                pin exact versions in pakt.conf
pakt unpin <pkg>...                    drop version pins
pakt downgrade [-y] <pkg>=<ver>...     pin + apply (downloads from ALA when not cached)
pakt rollback [-y]                     replay the previous package set (state.prev)
pakt files [--all|--paths] <pkg>...    directory summary (counts/sizes); --all full list, --paths bare file paths
pakt usage [N]                         largest installed packages + pakt footprint
pakt export [--force|--stdout]         write pakt.conf from the current explicit packages
pakt init                              write a starter pakt.conf
pakt lsp                               LSP server for pakt.conf (editor completion)
```

`--root DIR` or `PAKT_ROOT` changes `~/.pakt`.

## Footprint: `~/.pakt/`

```
pakt.conf                  single config (copy-paste between machines)
state                      last applied package set: name<TAB>version<TAB>E|D
state.prev                 previous package set (undo point)
packages/<name>/           cached .pkg.tar.zst + files manifest + root/ symlink view
recipes/                   generated PKGBUILDs (reserved)
build/<name>/              temporary AUR build dirs (git clone + makepkg)
logs/  cache/              reserved
```

## Apply flow

1. Parse + validate config.
2. `pacman -Q` / `-Qqe` / `-Slq` → compute missing (repo vs AUR) and extra.
3. Print plan, ask for confirmation (unless `-y`); save `state.prev`.
4. `pacman -S --needed` missing repo packages.
5. AUR: `git clone` PKGBUILD to `build/<name>`, resolve deps (`pacman -T`, official via pacman, others recursively AUR), run `makepkg --nodeps` inside rootless `bwrap` (`--ro-bind / /`, writable build dir, private `/tmp` + `HOME`), install with `pacman -U`.
6. Only with `--prune` / `pakt prune`: `pacman -Rns` undeclared explicit packages.
7. Save `state`, copy changed package archives into `packages/<name>/`, write `files` + symlink view `root/`.

Kernel, initramfs, hooks, scriptlets and keyring all stay pacman's job.

## Rollback

`state.prev` lists `name version E|D`. `pakt rollback`:
- removes packages added since then (`pacman -R`, or `-Rdd` when downgrades follow),
- restores changed/missing versions with `pacman -U` using archives from `packages/<name>/` or `/var/cache/pacman/pkg` (if any required archive is missing, version changes are skipped with a warning),
- restores dependency marks with `pacman -D --asdeps`,
- drops `state.prev`.

## Editor autocompletion (LSP)

`pakt lsp` is a tiny built-in language server (stdio) that completes group names inside `use { ... }` and package names (official repos + full AUR list, cached 7 days in `cache/aur-packages.txt`, with an `aur:` prefix option) inside `group NAME { ... }`.

Helix (`~/.config/helix/languages.toml`):

```toml
[language-server.pakt]
command = "pakt"
args = ["lsp"]

[[language]]
name = "pakt"
scope = "source.pakt"
file-types = [{ glob = "**/pakt.conf" }]
comment-token = "#"
language-servers = ["pakt"]
```

Neovim (0.11+): `vim.lsp.config('pakt', { cmd = { 'pakt', 'lsp' }, filetypes = { 'pakt' } })` (`vim.filetype.add({ filename = { ['pakt.conf'] = 'pakt' } })`).

## Build

```sh
cargo build --release   # target/release/pakt (~0.5 MB, no dependencies)
cargo test
```

## Not in scope (yet)

Own package store/overlay, multi-version, isolated user profiles, generations/history, `/etc` or dotfiles management, btrfs snapshots, SQLite/FTS index, git transport.
