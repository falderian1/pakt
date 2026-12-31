"""Managed git clones of PKGBUILD repositories."""

import os
import shutil
from pathlib import Path

from . import binpkg
from . import core as _core
from .tokens import local_dir, looks_like_bin, looks_like_git_url, remote_name_for_url


def is_remote_path(path):
    """True when `path` is inside <root>/remote (a pakt-managed clone)."""
    try:
        p = Path(os.path.expanduser(path)).resolve()
        base = (_core.ROOT / "remote").resolve()
    except OSError:
        return False
    return p == base or base in p.parents

def fetch_remote(url):
    """Clone or update a PKGBUILD git repo under <root>/remote/<name>; returns its token.

    Fallbacks: existing checkout is used when the pull fails; an existing plain
    directory with a PKGBUILD is used as-is; a failed fresh clone is cleaned up.
    """
    name = remote_name_for_url(url)
    base = _core.ROOT / "remote"
    d = base / name
    if (d / ".git").exists():
        _core.log(f"remote: updating {name}")
        r = _core.capture(["git", "-C", str(d), "pull", "--ff-only", "--quiet"])
        if r.returncode != 0:
            r = _core.capture(["git", "-C", str(d), "fetch", "--depth", "1", "--quiet", "origin"])
            if r.returncode == 0:
                r = _core.capture(["git", "-C", str(d), "reset", "--hard", "--quiet", "FETCH_HEAD"])
        if r.returncode != 0:
            _core.warn(f"cannot update {name} from {url} — using existing checkout")
            if not (d / "PKGBUILD").is_file():
                _core.die(f"no PKGBUILD in {d} (update failed: {(r.stderr or r.stdout).strip()})")
            return "local:" + str(d.resolve())
        print(f"remote: updated {name} ({d})")
    elif d.exists():
        if (d / "PKGBUILD").is_file():
            _core.warn(f"{d} is not a git checkout — using it as a local package")
            return "local:" + str(d.resolve())
        _core.die(f"{d} exists, is not a git checkout and has no PKGBUILD")
    else:
        base.mkdir(parents=True, exist_ok=True)
        _core.log(f"remote: cloning {name} from {url}")
        try:
            _core.run(["git", "clone", "--depth", "1", "--quiet", url, str(d)])
        except RuntimeError as e:
            if d.exists():
                shutil.rmtree(d, ignore_errors=True)
            _core.die(str(e))
        print(f"remote: cloned {name} → {d}")
    if not (d / "PKGBUILD").is_file():
        _core.die(f"no PKGBUILD in {url} (cloned to {d})")
    return "local:" + str(d.resolve())

def ensure_remote(tok):
    """Clone a git-URL token under <root>/remote when it isn't there yet."""
    if not looks_like_git_url(tok):
        return
    d = _core.ROOT / "remote" / remote_name_for_url(tok)
    if (d / "PKGBUILD").is_file():
        return
    try:
        fetch_remote(tok)
    except RuntimeError:
        pass

def refresh_remote(tokens):
    """Update pakt-managed remote PKGBUILD clones (`local:` under <root>/remote)."""
    for tok in tokens:
        if looks_like_bin(tok):
            try:
                binpkg.refresh(tok)
            except (RuntimeError, OSError, ValueError) as e:
                _core.warn(f"cannot refresh bin package {tok[4:]}: {e}")
            continue
        lp = local_dir(tok)
        if lp is None or not is_remote_path(lp):
            continue
        d = Path(os.path.expanduser(lp))
        if not (d / ".git").exists():
            continue
        _core.log(f"remote: checking {d.name}")
        before = _core.capture(["git", "-C", str(d), "rev-parse", "HEAD"]).stdout.strip()
        r = _core.capture(["git", "-C", str(d), "pull", "--ff-only", "--quiet"])
        if r.returncode != 0:
            r = _core.capture(["git", "-C", str(d), "fetch", "--depth", "1", "--quiet", "origin"])
            if r.returncode == 0:
                r = _core.capture(["git", "-C", str(d), "reset", "--hard", "--quiet", "FETCH_HEAD"])
        if r.returncode != 0:
            _core.warn(f"cannot update remote package {d.name}: {(r.stderr or r.stdout).strip()}")
            continue
        after = _core.capture(["git", "-C", str(d), "rev-parse", "HEAD"]).stdout.strip()
        if before and after and before != after:
            print(f"refresh   {d.name}")
