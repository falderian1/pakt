"""Package token parsing and naming rules."""

import os
import re
from pathlib import Path

from . import binpkg as _binpkg
from . import core as _core


def split_aur(tok):
    if tok.startswith("aur:"):
        return True, tok[4:]
    return False, tok

def looks_like_bin(tok):
    return _binpkg.looks_like_bin(tok)

def bin_url(tok):
    return _binpkg.manifest_url(tok)

def spec(tok):
    if looks_like_bin(tok):
        return False, tok, None
    forced, rest = split_aur(tok)
    if "=" in rest:
        name, ver = rest.split("=", 1)
        return forced, name, ver
    return forced, rest, None

def pkg_name(tok):
    if looks_like_bin(tok):
        return _binpkg.load(tok)["pkgname"]
    if looks_like_git_url(tok):
        d = _core.ROOT / "remote" / remote_name_for_url(tok)
        return quick_local_name(str(d)) if (d / "PKGBUILD").is_file() else remote_name_for_url(tok)
    return spec(tok)[1]

def local_path(tok):
    return tok[6:] if tok.startswith("local:") else None

def local_dir(tok):
    """PKGBUILD directory of a `local:` or git-URL token; None for a plain package."""
    lp = local_path(tok)
    if lp is not None:
        return lp
    if looks_like_git_url(tok):
        return str(_core.ROOT / "remote" / remote_name_for_url(tok))
    return None

def token_key(tok):
    # A git URL and the `local:` clone it resolves to are the same package.
    if looks_like_bin(tok):
        return tok
    if looks_like_git_url(tok):
        return "local:" + local_dir(tok)
    return tok if local_path(tok) is not None else pkg_name(tok)

def same_target(a, b):
    """Same token, or the git URL and the `local:` clone it resolves to."""
    return a == b or token_key(a) == token_key(b)

def validate_pkg(tok):
    """Return an error message or None."""
    if not tok:
        return "empty package name"
    if looks_like_bin(tok):
        url = bin_url(tok)
        if not url:
            return "missing manifest URL after 'bin:'"
        if not _binpkg.valid_url(url):
            return f"invalid bin manifest URL '{url}': expected https://"
        return None
    if looks_like_git_url(tok):
        return None
    lp = local_path(tok)
    if lp is not None:
        if not lp:
            return "missing path after 'local:'"
        if lp.startswith("-"):
            return f"invalid local package '{tok}'"
        if not all(c.isascii() and (c.isalnum() or c in "/~._+-") for c in lp):
            return f"invalid local package path '{lp}': bad character"
        return None
    _, rest = split_aur(tok)
    if not rest:
        return "missing package name after 'aur:'"
    if rest.count("=") > 1:
        return f"invalid package '{tok}': more than one '='"
    _, name, ver = spec(tok)
    if not name:
        return f"invalid package '{tok}': missing package name"
    if ":" in name:
        return f"invalid package '{tok}': ':' only allowed as a leading 'aur:' prefix"
    if name.startswith("-") or name.startswith("."):
        return f"invalid package '{tok}'"
    if not all(c.isascii() and (c.isalnum() or c in "@._+-") for c in name):
        return f"invalid package '{tok}': bad character in name"
    if ver is not None:
        if not ver:
            return f"invalid package '{tok}': empty version after '='"
        if not all(c.isascii() and (c.isalnum() or c in "@._+-:~") for c in ver):
            return f"invalid package '{tok}': bad character in version"
    return None

def quick_local_name(path):
    """Package name for local:<dir>: PKGBUILD pkgname if readable, else dir basename."""
    p = Path(os.path.expanduser(path))
    try:
        text = (p / "PKGBUILD").read_text()
        m = re.search(r"^\s*pkgname=([^\s#]+)", text, re.M)
        if m:
            return m.group(1).strip("'\"")
    except OSError:
        pass
    return p.name

LITERAL_VER = re.compile(r"^[0-9A-Za-z._+~:-]+$")

def local_version(path):
    """Literal pkgver-pkgrel from a PKGBUILD, or None when not statically known."""
    p = Path(os.path.expanduser(path))
    try:
        text = (p / "PKGBUILD").read_text()
    except OSError:
        return None
    mv = re.search(r"^\s*pkgver=([^\s#]+)", text, re.M)
    if not mv:
        return None
    ver = mv.group(1).strip("'\"")
    if not LITERAL_VER.match(ver):
        return None
    mr = re.search(r"^\s*pkgrel=([^\s#]+)", text, re.M)
    rel = mr.group(1).strip("'\"") if mr else "1"
    if not LITERAL_VER.match(rel):
        return None
    return f"{ver}-{rel}"

def looks_like_git_url(s):
    """https:// or ssh (ssh://, git@host:path) git URLs only; plain http/git:// rejected."""
    if s.startswith(("https://", "ssh://", "git@")):
        return True
    return s.endswith(".git") and "@" in s

def remote_name_for_url(url):
    """Directory name for a cloned package repo, derived from the URL."""
    u = url.rstrip("/")
    if u.endswith(".git"):
        u = u[:-4]
    part = re.split(r"[/:]", u)[-1] or "pkg"
    name = re.sub(r"[^A-Za-z0-9@._+-]", "-", part).lstrip(".-") or "pkg"
    return name

def tok_base(tok):
    lp = local_dir(tok)
    if lp is not None:
        return quick_local_name(lp)
    return pkg_name(tok)

def tok_ver(tok):
    if looks_like_bin(tok):
        return None
    return spec(tok)[2]

def dep_base(dep):
    return re.split(r"[<>=]", dep, maxsplit=1)[0]
