"""Lifecycle commands: init, status, apply, upgrade, rollback, clean, doctor."""

import shutil
import sys

from .. import core as _core
from ..args import parse_args
from ..config import load_config, parse_config
from ..packages import install_aur, run_plan
from ..plan import (
    aur_upgrade_plan,
    make_plan,
    pinned_error,
    print_extra,
    print_plan,
    services_pending,
)
from ..shell import bashrc_imports, shell_apply, shell_hint, shell_pending
from ..state import find_archive, load_state_file, save_state, snapshot_state
from ..tokens import looks_like_bin, token_key, tok_ver


INIT_SAMPLE = """\
# pakt.conf — active groups are chosen by the 'use' line.
# Whitespace separated names, no quotes. '#' starts a comment.

use { base }

group base {
  base linux linux-firmware base-devel
  # add your packages here, e.g.:
  # helix git btop
}

# AUR packages are auto-detected; prefix with aur: to force an AUR build
# when the name also exists in the official repos.
# group extra {
#   aur:spotify
# }

# Version pins:
#   jq=1.8.1-2

# Local PKGBUILD directories:
#   local:~/Projects/ai-apps/pakt

# Prebuilt package manifests (no compile on host):
#   bin:https://github.com/OWNER/REPO/releases/latest/download/REPO.json

# Optional per-user extras, rendered to ~/.pakt/pakt.bashrc
# (add this one line to your ~/.bashrc: . ~/.pakt/pakt.bashrc):
# services { enable pipewire.socket }
# aliases { ll=ls -l }
# bashrc { export EDITOR=helix }
"""

def cmd_init(args):
    if args:
        _core.die("usage: pakt init")
    if _core.CONF.exists():
        _core.die(f"{_core.CONF} already exists")
    _core.ROOT.mkdir(parents=True, exist_ok=True)
    _core.CONF.write_text(INIT_SAMPLE)
    print(f"wrote {_core.CONF}")

def cmd_status(args):
    if args:
        _core.die("usage: pakt status")
    cfg = load_config()
    p = make_plan(cfg)
    print_plan(p)
    print_extra(p)
    svc = services_pending(cfg)
    for act, unit in svc:
        print(_core.bold("service:"), f"systemctl --user {act} {unit}")
    if shell_pending(cfg):
        print(_core.bold("shell:"), f"write {_core.SHELL_SH}")
        if not bashrc_imports():
            print(_core.bold("shell:"), shell_hint())
    if p.empty() and not p.extra and not svc and not shell_pending(cfg):
        print(_core.green("up to date"))

def cmd_apply(args):
    opts, _ = parse_args("apply", args)
    if opts is None:
        return
    dry = opts["dry"]
    yes = opts["yes"]
    prune = opts["prune"]
    rebuild_local = opts["rebuild_local"]
    cfg = load_config()
    p = make_plan(cfg, rebuild_local, refresh=not dry)
    print_plan(p)
    if prune and p.extra:
        print(_core.bold("remove (prune):"), " ".join(p.extra))
    svc = services_pending(cfg)
    for act, unit in svc:
        print(_core.bold("service:"), f"systemctl --user {act} {unit}")
    shell_need = shell_pending(cfg)
    if shell_need:
        print(_core.bold("shell:"), f"write {_core.SHELL_SH}")
        if not bashrc_imports():
            print(_core.bold("shell:"), shell_hint())
    err = pinned_error(p)
    todo = not p.empty() or svc or shell_need or (prune and p.extra)
    if not todo:
        print(_core.green("up to date"))
        return
    if dry:
        if err:
            print(_core.red("error:"), err)
        if prune and p.extra:
            print("prune: pacman -Rns", " ".join(p.extra))
        return
    if err:
        _core.die(err)
    if not _core.confirm("Apply?", yes):
        print("aborted.")
        return
    _core.log("applying changes")
    snapshot_state()
    run_plan(p, cfg)
    shell_apply(cfg)
    if (cfg.aliases or cfg.bashrc) and not bashrc_imports():
        print(_core.bold("shell:"), shell_hint())
    if prune and p.extra:
        _core.log(f"prune: removing {' '.join(p.extra)}")
        _core.run_priv(["pacman", "-Rns", "--noconfirm", "--"] + p.extra)
    save_state()
    print("done")

def cmd_doctor(args):
    if args:
        _core.die("usage: pakt doctor")
    bad = 0
    print(f"config: {_core.CONF}")
    if not _core.CONF.exists():
        print("  " + _core.red("fail") + ": missing (run 'pakt init')")
        bad += 1
    else:
        cfg, errors, warnings = parse_config(_core.CONF.read_text())
        if errors:
            for line, msg in errors:
                print(f"  line {line}: {msg}" if line else f"  {msg}")
            bad += 1
        else:
            print(f"  {_core.green('ok')}: {len(cfg.groups)} groups, {len(cfg.uses)} active")
            for line, msg in warnings:
                print(f"  {_core.yellow('warn')}: line {line}: {msg}" if line else f"  {_core.yellow('warn')}: {msg}")
    print("tools:")
    for t in ("pacman", "git", "makepkg", "systemctl"):
        if shutil.which(t):
            print(f"  {_core.green('ok')}: {t}")
        else:
            print(f"  {_core.red('missing')}: {t}")
            if t in ("pacman", "git"):
                bad += 1
    if bad:
        print(f"result: {_core.red(str(bad) + ' problem(s)')}")
        sys.exit(1)
    print(f"result: {_core.green('ok')}")

def cmd_clean(args):
    opts, _ = parse_args("clean", args)
    if opts is None:
        return
    dry = opts["dry"]
    yes = opts["yes"]
    all_ = opts["all"]
    orphans_ = opts["orphans"]
    targets = []
    if _core.BUILD.is_dir():
        targets.append(_core.BUILD)
    if all_:
        for d in (_core.ROOT / "cache", _core.STORE):
            if d.is_dir():
                targets.append(d)
    for t in targets:
        print(f"remove: {t}")
    orph = _core.orphans() if orphans_ else []
    if orphans_:
        print("orphans:", " ".join(orph) if orph else "none")
    if not targets and not orph:
        print("nothing to clean")
        return
    if dry:
        return
    if not _core.confirm("Clean?", yes):
        print("aborted.")
        return
    for t in targets:
        shutil.rmtree(t)
    if orph:
        _core.run_priv(["pacman", "-Rns", "--noconfirm", "--"] + orph)
    print("done")

def cmd_rollback(args):
    opts, _ = parse_args("rollback", args)
    if opts is None:
        return
    yes = opts["yes"]
    if not _core.STATE_PREV.exists():
        _core.die("no state.prev to roll back to (run an apply/install first)")
    prev = load_state_file(_core.STATE_PREV)
    inst = _core.installed()

    added = sorted(n for n in inst if n not in prev)
    changed = sorted(n for n in prev if inst.get(n) != prev[n][0])
    restore = []
    lost = []
    for n in changed:
        ver = prev[n][0]
        arch = find_archive(n, ver)
        if arch:
            restore.append((n, ver, arch))
        else:
            lost.append(f"{n}-{ver}")

    print("rollback plan:")
    for n in added:
        print(f"  remove   {n}")
    if lost:
        print(f"  warning: missing archives (no versions will be changed): {', '.join(lost)}")
        restore = []
    else:
        for n, ver, _ in restore:
            print(f"  restore  {n} {ver}")
    if not added and not restore:
        if lost:
            _core.die("cannot roll back, required archive(s) missing: " + ", ".join(lost))
        _core.die("nothing that can be rolled back")
    if not _core.confirm("Roll back?", yes):
        print("aborted.")
        return
    if added:
        flag = "-Rdd" if restore else "-R"
        _core.run_priv(["pacman", flag, "--noconfirm", "--"] + added)
    if restore:
        paths = [str(a) for _, _, a in restore]
        _core.run_priv(["pacman", "-U", "--noconfirm", "--"] + paths)
        asdeps = [n for n, _, _ in restore if not prev[n][1]]
        if asdeps:
            _core.run_priv(["pacman", "-D", "--asdeps", "--"] + asdeps)
    save_state()
    try:
        _core.STATE_PREV.unlink()
    except OSError:
        pass
    print("done")

def cmd_upgrade(args):
    opts, _ = parse_args("upgrade", args)
    if opts is None:
        return
    dry = opts["dry"]
    yes = opts["yes"]
    check = opts["check"]
    cfg = load_config()
    pinned = sorted(
        {
            token_key(t)
            for u, _ in cfg.uses
            for t in cfg.groups.get(u, [])
            if not looks_like_bin(t) and tok_ver(t)
        }
    )
    inst = _core.installed()
    repos = _core.repo_names()
    if check:
        print("repo updates:")
        p = _core.capture(["pacman", "-Qu"])
        print(p.stdout.rstrip() if p.stdout.strip() else "  none")
        print("AUR updates:")
        ups = aur_upgrade_plan(cfg, inst, repos)
        print("\n".join(f"  {n} {o} -> {v}" for n, o, v in ups) if ups else "  none")
        return
    plan = make_plan(cfg)
    err = pinned_error(plan)
    if err:
        _core.die(err)
    cmd = ["pacman", "-Syu", "--noconfirm"]
    if pinned:
        cmd += ["--ignore", ",".join(pinned)]
    if dry:
        print(" ".join(cmd))
        print_plan(plan)
        for n, o, v in aur_upgrade_plan(cfg, inst, repos):
            print(f"upgrade (AUR): {n} {o} -> {v}")
        return
    if not _core.confirm("Upgrade system?", yes):
        print("aborted.")
        return
    snapshot_state()
    _core.log("upgrade: running pacman -Syu")
    _core.run_priv(cmd)
    _core.log("upgrade: reconciling declared packages")
    repos = _core.repo_names()
    inst = _core.installed()
    p = make_plan(cfg, refresh=True)
    ups = aur_upgrade_plan(cfg, inst, repos)
    print_plan(p)
    for n, o, v in ups:
        print(f"upgrade (AUR): {n} {o} -> {v}")
    run_plan(p, cfg)
    for n, _o, _v in ups:
        install_aur(n, force=True)
    shell_apply(cfg)
    save_state()
    print("done")
