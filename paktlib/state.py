"""Snapshots, built-package store, and archive helpers."""

import os
import re
import shutil
from pathlib import Path

from . import core as _core


def capture_state():
    exp = _core.explicit()
    lines = []
    for n, v in sorted(_core.installed().items()):
        lines.append(f"{n}\t{v}\t{'E' if n in exp else 'D'}")
    return "\n".join(lines) + ("\n" if lines else "")

def save_state():
    text = capture_state()
    tmp = _core.STATE.with_name(_core.STATE.name + f".tmp.{os.getpid()}")
    tmp.write_text(text)
    tmp.replace(_core.STATE)

def snapshot_state():
    _core.ROOT.mkdir(parents=True, exist_ok=True)
    if _core.STATE.exists():
        shutil.copyfile(_core.STATE, _core.STATE_PREV)
    else:
        tmp = _core.STATE_PREV.with_name(_core.STATE_PREV.name + f".tmp.{os.getpid()}")
        tmp.write_text(capture_state())
        tmp.replace(_core.STATE_PREV)

def load_state_file(path):
    pkgs = {}
    if not path.exists():
        return pkgs
    for line in path.read_text().splitlines():
        parts = line.split("\t")
        if len(parts) < 2:
            continue
        name, ver = parts[0], parts[1]
        exp = (parts[2] if len(parts) > 2 else "E") == "E"
        pkgs[name] = (ver, exp)
    return pkgs

def is_pkg_file(p: Path):
    return ".pkg.tar." in p.name and not p.name.endswith(".sig")

def archive_pkgname(path: Path):
    """Package name encoded in an archive filename (name-ver-rel-arch.pkg.tar.*)."""
    m = re.match(r"^(.+)-[^-]+-[^-]+-[^-]+\.pkg\.tar\.", path.name)
    return m.group(1) if m else None

def find_archive(name, ver):
    dirs = [_core.STORE, _core.PACMAN_CACHE]
    for d in dirs:
        if not d.is_dir():
            continue
        for f in sorted(d.glob(f"{name}-{ver}-*.pkg.tar.*")):
            if f.name.endswith(".sig"):
                continue
            return f
    return None

def store_artifact(archive: Path):
    name = None
    p = _core.capture(["pacman", "-Qp", "--print-format", "%n", "--", str(archive)])
    if p.returncode == 0 and p.stdout.strip():
        name = p.stdout.strip()
    else:
        name = archive_pkgname(archive) or archive.name
    _core.STORE.mkdir(parents=True, exist_ok=True)
    dest = _core.STORE / archive.name
    if archive.resolve() != dest.resolve():
        shutil.copyfile(archive, dest)
    keep_versions = {_core.installed().get(name)}
    for state_file in (_core.STATE, _core.STATE_PREV):
        entry = load_state_file(state_file).get(name)
        if entry:
            keep_versions.add(entry[0])
    for old in _core.STORE.glob("*.pkg.tar.*"):
        if old.name == archive.name:
            continue
        # prefix globbing is not enough: 'ytm-rs-*' also matches 'ytm-rs-bin-*'
        if archive_pkgname(old) != name:
            continue
        if any(old.name.startswith(f"{name}-{v}-") for v in keep_versions if v):
            continue
        old.unlink()

def built_archives(d: Path):
    """Archives makepkg produced for d's PKGBUILD, never downloaded sources.

    AUR PKGBUILDs sometimes ship a prebuilt upstream package in `source=(...)`.
    Those land in the build dir as *.pkg.tar.* too; installing one is wrong and
    can even conflict with the package that was just built.
    """
    p = _core.capture(["makepkg", "--packagelist"], cwd=d)
    if p.returncode == 0:
        files = []
        for line in p.stdout.splitlines():
            line = line.strip()
            if not line:
                continue
            f = Path(line)
            if not f.is_absolute():
                f = d / f
            if f.is_file() and is_pkg_file(f):
                files.append(f)
        return files
    return [f for f in d.glob("*.pkg.tar.*") if is_pkg_file(f)]

def install_archive(path: Path):
    if not is_pkg_file(path):
        raise RuntimeError(f"not a package archive: {path}")
    store_artifact(path)
    _core.run_priv(["pacman", "-U", "--noconfirm", "--", str(path)])
