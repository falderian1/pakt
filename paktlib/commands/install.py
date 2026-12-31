"""Add/remove commands and package candidate resolution."""

import os
import sys
import urllib.parse
from pathlib import Path

from .. import binpkg
from .. import core as _core
from .. import plan
from .. import remotes
from .. import state
from .. import ui
from ..args import parse_args
from ..config import edit_add, edit_remove, edit_use, load_config, valid_name, write_conf
from ..packages import run_plan
from ..tokens import (
    local_dir,
    local_version,
    looks_like_bin,
    looks_like_git_url,
    pkg_name,
    quick_local_name,
    remote_name_for_url,
    same_target,
    spec,
    tok_base,
    tok_ver,
    token_key,
    validate_pkg,
)


def aur_missing(names):
    """Names not found in the AUR; None when the RPC lookup fails."""
    missing = []
    for i in range(0, len(names), 50):
        chunk = names[i : i + 50]
        q = "&".join("arg[]=" + urllib.parse.quote(n) for n in chunk)
        data = _core.aur_rpc(f"https://aur.archlinux.org/rpc/v5/info?{q}")
        if data is None:
            return None
        found = {r.get("Name", "") for r in data.get("results", [])}
        missing.extend(n for n in chunk if n not in found)
    return missing

def install_candidates(name, forced_aur=False):
    """Repo + AUR packages whose name contains `name` (for fuzzy install)."""
    term = name.lower()
    inst = _core.installed()
    cands = []
    seen = set()
    if not forced_aur:
        p = _core.capture(["pacman", "-Ss", "--", name])
        for it in ui.parse_repo_search(p.stdout):
            if term not in it["name"].lower():
                continue
            key = ("repo", it["name"])
            if key in seen:
                continue
            seen.add(key)
            cands.append(
                {
                    "source": "repo",
                    "label": f"{it['repo']}/{it['name']}",
                    "name": it["name"],
                    "ver": it["ver"],
                    "meta": "",
                    "desc": it["desc"],
                    "installed": it["installed"] or it["name"] in inst,
                }
            )
    results = ui.aur_search([name]) or []
    for r in results:
        n = r.get("Name", "")
        if term not in n.lower():
            continue
        key = ("aur", n)
        if key in seen:
            continue
        seen.add(key)
        votes, pop = r.get("NumVotes"), r.get("Popularity")
        meta = ""
        if votes is not None and pop is not None:
            meta = f"+{votes} {pop:.2f}"
        cands.append(
            {
                "source": "aur",
                "label": "aur/" + n,
                "name": n,
                "ver": r.get("Version", ""),
                "meta": meta,
                "desc": (r.get("Description") or "").strip(),
                "installed": n in inst,
            }
        )
    cands.sort(
        key=lambda c: (
            0 if c["name"].lower().startswith(term) else 1,
            0 if c["source"] == "repo" else 1,
            c["name"],
        )
    )
    return cands

def format_candidate(idx, c):
    head = f"  [{idx}] {c['label']} {c['ver']}"
    if c["meta"]:
        head += f" ({c['meta']})"
    if c["installed"]:
        head += " [installed]"
    width = max(40, ui.term_width() - 6)
    desc = c["desc"]
    if desc and len(head) + 3 + len(desc) > width:
        room = max(10, width - len(head) - 4)
        desc = desc[: room - 1].rstrip() + "…"
    if desc:
        head += f" — {desc}"
    return head

def pick_candidate(cands, answer):
    """1-based selection from cands; None when the answer is empty/invalid."""
    a = (answer or "").strip()
    if not a:
        return None
    if a.isdigit():
        i = int(a)
        if 1 <= i <= len(cands):
            return cands[i - 1]
    # allow picking by exact name too
    for c in cands:
        if c["name"] == a:
            return c
    return None

def choose_install_candidate(name):
    """Interactive picker for a non-exact package name; returns chosen name or None."""
    cands = install_candidates(name)
    if not cands:
        return None
    limit = 20
    shown = cands[:limit]
    for i, c in enumerate(shown, 1):
        print(format_candidate(i, c))
    if len(cands) > limit:
        print(f"  … and {len(cands) - limit} more (use 'pakt search {name}')")
    if not sys.stdin.isatty():
        print("hint: pick one with 'pakt add <name>'", file=sys.stderr)
        return None
    try:
        answer = input(f"select package for '{name}' [1-{len(shown)}, empty = cancel]: ")
    except EOFError:
        return None
    chosen = pick_candidate(shown, answer)
    if chosen is None:
        return None
    return chosen["name"]

def resolve_install_tokens(tokens):
    """Exact names pass through; unknown names fall back to an interactive chooser.

    Dies when nothing matches (or when non-interactive and nothing is exact).
    """
    inst = _core.installed()
    repos = None
    check_aur = []
    missing_index = {}
    for idx, tok in enumerate(tokens):
        if local_dir(tok) is not None:
            continue
        if looks_like_bin(tok):
            continue
        forced, name, _ver = spec(tok)
        if name in inst:
            continue
        if not forced:
            if repos is None:
                repos = _core.repo_names()
            if name in repos:
                continue
        if name not in check_aur:
            check_aur.append(name)
            missing_index[name] = idx
    if not check_aur:
        return tokens
    _core.log(f"checking AUR for: {' '.join(check_aur)}")
    missing = aur_missing(check_aur)
    if missing is None:
        _core.warn("cannot reach AUR to verify: " + " ".join(check_aur))
        return tokens
    if not missing:
        return tokens
    out_tokens = list(tokens)
    unresolved = []
    for name in missing:
        idx = missing_index[name]
        tok = tokens[idx]
        forced, _name, ver = spec(tok)
        chosen = choose_install_candidate(name)
        if chosen is None:
            unresolved.append(name)
            continue
        new_tok = ("aur:" if forced else "") + chosen + (f"={ver}" if ver else "")
        out_tokens[idx] = new_tok
        print(f"selected: {chosen} (from '{name}')")
    if unresolved:
        _core.die("package(s) not found in official repos or AUR: " + " ".join(unresolved))
    return out_tokens

def plan_selected_tokens(tokens, rebuild_local=False, refresh=False):
    """Plan only the requested tokens, independent of the active groups."""
    _core.log(f"planning {len(tokens)} selected item(s)")
    if refresh:
        remotes.refresh_remote(tokens)
    inst = _core.installed()
    repos = None
    p = plan.Plan()
    for tok in tokens:
        if looks_like_bin(tok):
            info = binpkg.load(tok)
            base = info["pkgname"]
            p.declared.add(base)
            if base not in inst or rebuild_local or inst.get(base) != info["version"]:
                p.bin.append((tok, info))
            continue
        remotes.ensure_remote(tok)
        base = tok_base(tok)
        p.declared.add(base)
        if local_dir(tok) is not None:
            lv = local_version(local_dir(tok))
            if base not in inst or rebuild_local or (lv is not None and inst.get(base) != lv):
                p.local.append(tok)
            continue
        ver = tok_ver(tok)
        if ver is not None:
            if inst.get(base) != ver:
                arch = state.find_archive(base, ver)
                if arch:
                    p.pinned.append((base, ver, arch))
                else:
                    p.pinned_nosrc.append((base, ver))
            continue
        if base in inst:
            continue
        if tok.startswith("aur:"):
            p.aur.append(base)
        else:
            if repos is None:
                repos = _core.repo_names()
            if base in repos:
                p.repo.append(base)
            else:
                p.aur.append(base)
    return p

def persist_install_edits(src, group, to_add):
    """Write queued install edits: add new tokens, then activate the group."""
    if to_add:
        new_src, _ = edit_add(src, group, to_add)
        if new_src != src:
            write_conf(new_src)
            for t in to_add:
                print(f"added to group '{group}': {t}")
    if not to_add:
        return
    cfg = load_config()
    uses = [u for u, _ in cfg.uses]
    if group not in uses:
        write_conf(edit_use(_core.CONF.read_text(), uses + [group]))
        print(f"activated group '{group}'")

def resolve_add_arg(raw):
    """Resolve one `pakt add` argument in a fixed order with fallbacks.

    1. `local:<dir>` token              → kept as-is (PKGBUILD must exist)
    2. https/ssh git URL                → clone/update under <root>/remote/<name>
    3. path-like or a dir with PKGBUILD → local:<abs>
    4. anything else                    → package name (repo / AUR / picker)
    """
    if raw.startswith("local:"):
        d = Path(os.path.expanduser(raw[6:]))
        if not (d / "PKGBUILD").is_file():
            _core.die(f"no PKGBUILD in {raw[6:]}")
        return "local:" + str(d.resolve())
    if looks_like_bin(raw):
        msg = validate_pkg(raw)
        if msg:
            _core.die(f"invalid bin package '{raw}': {msg}")
        binpkg.load(raw)
        return raw
    if looks_like_git_url(raw):
        # Cloned now, so the PKGBUILD is there and a bad URL fails at once; the config
        # keeps the URL, which pakt resolves to <root>/remote/<name> itself.
        remotes.fetch_remote(raw)
        return raw
    is_dir = Path(os.path.expanduser(raw)).is_dir()
    pathlike = raw in (".", "..") or raw.startswith(("./", "../", "/", "~/")) or "/" in raw
    if is_dir and (Path(os.path.expanduser(raw)) / "PKGBUILD").is_file():
        return "local:" + str(Path(os.path.expanduser(raw)).resolve())
    if pathlike or is_dir:
        _core.die(f"no PKGBUILD in {raw}")
    msg = validate_pkg(raw)
    if msg:
        _core.die(f"invalid package '{raw}': {msg}")
    return raw

def cmd_install(args):
    opts, names = parse_args("add", args)
    if opts is None:
        return
    group = opts["group"]
    yes = opts["yes"]
    no_apply = opts["no_apply"]
    rebuild_local = opts["rebuild_local"]
    paths = opts["paths"]

    if not valid_name(group, True):
        _core.die(f"invalid group name '{group}'")
    cfg = load_config()
    if not names and not paths:
        _core.die("usage: pakt add [-g GROUP] [--no-apply] [--rebuild-local] <pkg|dir>...")

    tokens = []
    for pth in paths:
        d = Path(os.path.expanduser(pth))
        if not (d / "PKGBUILD").is_file():
            _core.die(f"no PKGBUILD in {pth}")
        tokens.append("local:" + str(d.resolve()))
    for n in names:
        tokens.append(resolve_add_arg(n))

    # Exact names pass; unknown ones are offered as a pick list (like yay -S).
    # --no-apply stays an offline config-only edit and skips the existence check.
    if not no_apply:
        tokens = resolve_install_tokens(tokens)

    # Skip tokens already declared (same spec) in any group; conflicting specs
    # are refused instead of silently producing an unusable config.
    existing = {}
    for g in cfg.groups:
        for tok in cfg.group(g):
            existing.setdefault(token_key(tok), []).append((g, tok))
    to_add = []
    pending = {}
    for t in tokens:
        key = token_key(t)
        if key in pending:
            if spec(pending[key]) != spec(t):
                _core.die(f"conflicting specs for '{key}': '{pending[key]}' and '{t}'")
            continue
        hits = existing.get(key)
        if hits:
            g, old = hits[0]
            if spec(old) != spec(t) and not same_target(old, t):
                _core.die(f"'{key}' already declared in group '{g}' as '{old}'")
            if g in {u for u, _ in cfg.uses}:
                print(f"already in group '{g}': {t}")
            else:
                print(f"already in group '{g}' (inactive — 'pakt use {g}' to manage it): {t}")
            continue
        to_add.append(t)
        pending[key] = t

    src = _core.CONF.read_text()
    if no_apply:
        persist_install_edits(src, group, to_add)
        return
    sel = plan_selected_tokens(tokens, rebuild_local, refresh=True)
    if sel.empty() and not sel.pinned_nosrc:
        persist_install_edits(src, group, to_add)
        installed_now = _core.installed()
        for tok in tokens:
            if local_dir(tok) is not None:
                continue
            name = tok_base(tok)
            ver = installed_now.get(name)
            if ver:
                print(f"already installed: {name} {ver}")
        print("nothing to install")
        return
    plan.print_plan(sel)
    err = plan.pinned_error(sel)
    if err:
        _core.die(err)
    if not _core.confirm("Install?", yes):
        print("aborted.")
        return
    # Two-phase: config is only touched after the user agreed to install.
    persist_install_edits(src, group, to_add)
    try:
        state.snapshot_state()
        run_plan(sel, cfg)
        state.save_state()
    except Exception:
        if _core.CONF.read_text() != src:
            write_conf(src)
            _core.warn("install failed — config restored")
        raise
    print("done")

def normalize_uninstall_target(arg):
    """Real package name from `pakt remove` args (name, aur:x, x=ver, dir, URL or local:)."""
    if looks_like_bin(arg):
        return pkg_name(arg)
    if looks_like_git_url(arg):
        d = _core.ROOT / "remote" / remote_name_for_url(arg)
        return quick_local_name(str(d))
    if arg.startswith("local:"):
        return quick_local_name(arg[6:])
    p = Path(os.path.expanduser(arg))
    if p.is_dir() and (p / "PKGBUILD").exists():
        return quick_local_name(str(p))
    return pkg_name(os.path.basename(arg.rstrip("/")))

def cmd_uninstall(args):
    opts, raw_targets = parse_args("remove", args)
    if opts is None:
        return
    dry = opts["dry"]
    yes = opts["yes"]
    config_only = opts["config_only"]
    targets = []
    for a in raw_targets:
        name = normalize_uninstall_target(a)
        if name not in targets:
            targets.append(name)
    if not targets:
        _core.die("usage: pakt remove [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...")
    load_config()
    src = _core.CONF.read_text()
    new_src, removed = edit_remove(src, targets)
    if not removed:
        _core.die(f"not found in config: {' '.join(targets)}")
    if config_only:
        if dry:
            print("config: remove", " ".join(targets))
            return
        write_conf(new_src)
        print("removed from config:", " ".join(targets))
        return
    inst = _core.installed()
    to_remove = [t for t in targets if t in inst]
    not_installed = [t for t in targets if t not in inst]
    if not to_remove:
        write_conf(new_src)
        print("removed from config:", " ".join(targets))
        if not_installed:
            print("not installed:", " ".join(not_installed))
        print("nothing to uninstall")
        return
    if not_installed:
        print("not installed:", " ".join(not_installed))
    if dry:
        print("remove: pacman -Rns", " ".join(to_remove))
        print("config: remove", " ".join(targets))
        return
    if not _core.confirm(f"Uninstall {' '.join(to_remove)}?", yes):
        print("aborted.")
        return
    state.snapshot_state()
    _core.log(f"remove: running pacman -Rns {' '.join(to_remove)}")
    _core.run_priv(["pacman", "-Rns", "--noconfirm", "--"] + to_remove)
    write_conf(new_src)
    print("removed from config:", " ".join(targets))
    state.save_state()
    print("done")

def cmd_install_alias(args):
    _core.warn("'pakt install' is deprecated — use 'pakt add'")
    cmd_install(args)

def cmd_uninstall_alias(args):
    _core.warn("'pakt uninstall' is deprecated — use 'pakt remove'")
    cmd_uninstall(args)
