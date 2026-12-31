"""AUR/local builds and applying a plan."""

import os
import shutil
from pathlib import Path

from . import binpkg
from . import core as _core
from . import remotes
from . import state as _state
from .plan import apply_services
from .tokens import dep_base, local_path, looks_like_git_url


def srcinfo_deps(srcinfo: Path):
    deps = []
    if not srcinfo.exists():
        return deps
    for line in srcinfo.read_text().splitlines():
        if "=" not in line:
            continue
        k, v = line.split("=", 1)
        if k.strip() in ("depends", "makedepends"):
            deps.append(v.strip())
    return deps

def install_aur(name, force=False, _visiting=None):
    if not force and name in _core.installed():
        return
    visiting = set() if _visiting is None else _visiting
    if name in visiting:
        raise RuntimeError(f"AUR dependency cycle involving '{name}'")
    visiting.add(name)
    try:
        _core.BUILD.mkdir(parents=True, exist_ok=True)
        d = _core.BUILD / name
        if d.exists():
            shutil.rmtree(d)
        _core.log(f"AUR: {name}: cloning PKGBUILD")
        _core.run(["git", "clone", "--depth", "1", "--quiet", f"https://aur.archlinux.org/{name}.git", str(d)])
        _core.log(f"AUR: {name}: checking dependencies")
        missing = []
        for dep in srcinfo_deps(d / ".SRCINFO"):
            base = dep_base(dep)
            if not base or ".so" in base:
                continue
            if _core.out(["pacman", "-T", "--", base]).strip():
                if base in _core.repo_names():
                    if base not in missing:
                        missing.append(base)
                else:
                    install_aur(base, _visiting=visiting)
        if missing:
            _core.log(f"AUR: {name}: installing repo deps: {' '.join(missing)}")
            _core.run_priv(["pacman", "-S", "--needed", "--noconfirm", "--"] + missing)
        _core.log(f"AUR: {name}: building with makepkg")
        _core.run(["makepkg", "-f", "--noconfirm"], cwd=d)
        files = _state.built_archives(d)
        if not files:
            raise RuntimeError(f"no package built for '{name}'")
        _core.log(f"AUR: {name}: installing built package(s)")
        for f in files:
            _state.install_archive(f)
    finally:
        visiting.discard(name)

def install_local(tok):
    if looks_like_git_url(tok):
        tok = remotes.fetch_remote(tok)
    path = Path(os.path.expanduser(local_path(tok)))
    if not (path / "PKGBUILD").exists():
        raise RuntimeError(f"no PKGBUILD in {path}")
    _core.log(f"local: building {path}")
    _core.run(["makepkg", "-f", "--noconfirm"], cwd=path)
    files = _state.built_archives(path)
    if not files:
        raise RuntimeError(f"no package built in {path}")
    _core.log(f"local: installing built package(s) from {path}")
    for f in files:
        _state.install_archive(f)

def run_plan(p, cfg):
    if p.repo:
        _core.log(f"repo: installing {len(p.repo)} package(s): {' '.join(p.repo)}")
        _core.run_priv(["pacman", "-S", "--needed", "--noconfirm", "--"] + p.repo)
    for name, ver, arch in p.pinned:
        _core.log(f"pinned: installing {name} {ver}")
        _state.install_archive(arch)
    for _tok, info in p.bin:
        _core.log(f"bin: installing {info['pkgname']} {info['version']}")
        _state.install_archive(binpkg.download(info))
    for name in p.aur:
        install_aur(name)
    for tok in p.local:
        install_local(tok)
    apply_services(cfg)
