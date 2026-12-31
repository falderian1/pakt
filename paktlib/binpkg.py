"""Prebuilt package manifests and downloads (`bin:<manifest-url>` tokens)."""

import hashlib
import json
import os
import re
import shutil
import urllib.parse
import urllib.request
from pathlib import Path

from . import core as _core


PKGNAME_RE = re.compile(r"^[0-9A-Za-z@._+-]+$")
VERSION_RE = re.compile(r"^[0-9A-Za-z._+~:-]+$")
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")


def looks_like_bin(tok):
    return tok.startswith("bin:")


def manifest_url(tok):
    return tok[4:] if looks_like_bin(tok) else None


def valid_url(url):
    """HTTPS URLs, plus plain HTTP for localhost tests only."""
    if not isinstance(url, str) or not url:
        return False
    if any(c.isspace() or c in "{}#" for c in url):
        return False
    if url.startswith("https://"):
        return True
    parsed = urllib.parse.urlparse(url)
    return parsed.scheme == "http" and parsed.hostname in ("127.0.0.1", "localhost")


def cache_dir():
    return _core.ROOT / "cache" / "bin"


def cache_path(url):
    name = hashlib.sha256(url.encode("utf-8")).hexdigest() + ".json"
    return cache_dir() / name


def validate_manifest(data):
    if not isinstance(data, dict):
        raise RuntimeError("bin manifest must be a JSON object")
    required = ("pkgname", "pkgver", "pkgrel", "arch", "url", "sha256")
    for key in required:
        if key not in data:
            raise RuntimeError(f"bin manifest missing '{key}'")
    name = str(data["pkgname"])
    ver = str(data["pkgver"])
    rel = str(data["pkgrel"])
    arch = str(data["arch"])
    url = str(data["url"])
    sha = str(data["sha256"]).lower()
    if not PKGNAME_RE.match(name) or name.startswith(("-", ".")):
        raise RuntimeError(f"bin manifest has invalid pkgname '{name}'")
    if not VERSION_RE.match(ver) or not VERSION_RE.match(rel):
        raise RuntimeError(f"bin manifest has invalid version for '{name}'")
    if not arch:
        raise RuntimeError(f"bin manifest missing arch for '{name}'")
    if not valid_url(url):
        raise RuntimeError(f"bin manifest has invalid package URL for '{name}'")
    if not SHA256_RE.match(sha):
        raise RuntimeError(f"bin manifest has invalid sha256 for '{name}'")
    return {
        "pkgname": name,
        "pkgver": ver,
        "pkgrel": rel,
        "version": f"{ver}-{rel}",
        "arch": arch,
        "url": url,
        "sha256": sha,
    }


def read_cache(url):
    p = cache_path(url)
    try:
        raw = p.read_text()
    except OSError:
        return None
    try:
        return validate_manifest(json.loads(raw))
    except Exception:
        return None


def write_cache(url, data):
    d = cache_dir()
    d.mkdir(parents=True, exist_ok=True)
    p = cache_path(url)
    tmp = p.with_name(p.name + f".tmp.{os.getpid()}")
    tmp.write_text(json.dumps(data, indent=2, sort_keys=True) + "\n")
    tmp.replace(p)


def fetch_manifest(url):
    if not valid_url(url):
        raise RuntimeError(f"invalid bin manifest URL '{url}'")
    _core.log(f"bin: fetching manifest {url}")
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": f"pakt/{_core.PAKT_VERSION}",
            "Cache-Control": "no-cache",
        },
    )
    try:
        with urllib.request.urlopen(req, timeout=20) as r:
            data = json.load(r)
    except Exception as e:
        raise RuntimeError(f"cannot fetch bin manifest {url}: {e}") from e
    return validate_manifest(data)


def refresh(tok):
    url = manifest_url(tok)
    old = read_cache(url)
    new = fetch_manifest(url)
    write_cache(url, new)
    if old is not None and (old["pkgver"], old["pkgrel"]) != (new["pkgver"], new["pkgrel"]):
        print(f"refresh   {new['pkgname']} {new['version']}")
    return new


def load(tok):
    url = manifest_url(tok)
    if not url:
        raise RuntimeError(f"invalid bin token '{tok}'")
    cached = read_cache(url)
    if cached is not None:
        return cached
    data = fetch_manifest(url)
    write_cache(url, data)
    return data


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def download(info):
    """Download and verify the package archive into <root>/store; return its path."""
    parsed = urllib.parse.urlparse(info["url"])
    filename = urllib.parse.unquote(Path(parsed.path).name)
    if ".pkg.tar." not in filename or filename.endswith(".sig"):
        raise RuntimeError(f"bin package URL has invalid archive name '{filename}'")
    dest = _core.STORE / filename
    if dest.is_file() and sha256_file(dest) == info["sha256"]:
        return dest
    _core.STORE.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_name(dest.name + f".part.{os.getpid()}")
    print(f"bin: downloading {info['pkgname']} {info['version']}")
    req = urllib.request.Request(
        info["url"],
        headers={"User-Agent": f"pakt/{_core.PAKT_VERSION}"},
    )
    try:
        with urllib.request.urlopen(req, timeout=60) as r, open(tmp, "wb") as f:
            shutil.copyfileobj(r, f)
        actual = sha256_file(tmp)
        if actual != info["sha256"]:
            raise RuntimeError(
                f"sha256 mismatch for {info['pkgname']} {info['version']}: "
                f"expected {info['sha256']}, got {actual}"
            )
        tmp.replace(dest)
    except Exception:
        try:
            tmp.unlink()
        except OSError:
            pass
        raise
    return dest
