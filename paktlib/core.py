"""Core runtime: paths, logging, subprocess helpers, system queries."""

import json
import os
import re
import shutil
import subprocess
import sys
import urllib.parse
import urllib.request
from pathlib import Path

PROGRAM_DIR = Path(__file__).resolve().parent.parent


PAKT_VERSION = "0.2.0"

ROOT = Path(os.environ.get("PAKT_ROOT") or (Path.home() / ".pakt"))

CONF = ROOT / "pakt.conf"

STATE = ROOT / "state"

STATE_PREV = ROOT / "state.prev"

STORE = ROOT / "store"

BUILD = ROOT / "build"

SHELL_SH = ROOT / "pakt.bashrc"

PACMAN_CACHE = Path(os.environ.get("PAKT_PACMAN_CACHE", "/var/cache/pacman/pkg"))

def die(msg):
    print(f"pakt: {msg}", file=sys.stderr)
    sys.exit(1)

def warn(msg):
    print(f"pakt: {msg}", file=sys.stderr)

def log(msg):
    """Progress line for humans; stderr keeps stdout parseable."""
    if os.environ.get("PAKT_QUIET"):
        return
    print(f"{dim('pakt:')} {msg}", file=sys.stderr, flush=True)

def _tty():
    return sys.stdout.isatty() and not os.environ.get("NO_COLOR")

def c(text, code):
    return f"\x1b[{code}m{text}\x1b[0m" if _tty() else text

def bold(t):
    return c(t, "1")

def dim(t):
    return c(t, "2")

def red(t):
    return c(t, "31")

def green(t):
    return c(t, "32")

def yellow(t):
    return c(t, "33")

def cyan(t):
    return c(t, "36")

def is_root():
    return os.geteuid() == 0

def priv_prefix():
    if is_root():
        return []
    override = os.environ.get("PAKT_SUDO", "").strip()
    if override:
        return override.split()
    for prog in ("sudo", "doas"):
        if shutil.which(prog):
            return [prog]
    return ["sudo"]

def c_env(extra=None):
    """Env for external tools: C locale so their output is stable to parse."""
    e = dict(os.environ)
    e["LC_ALL"] = "C"
    e["LANG"] = "C"
    if extra:
        e.update(extra)
    return e

def capture(cmd, cwd=None):
    """Run a command, capture stdout/stderr, never raise on non-zero exit."""
    return subprocess.run(
        cmd,
        text=True,
        capture_output=True,
        env=c_env(),
        cwd=cwd,
        stdin=subprocess.DEVNULL,
    )

def run(cmd, check=True, quiet=False, capture_output=False, cwd=None):
    if capture_output:
        p = subprocess.run(cmd, text=True, capture_output=True, env=c_env(), cwd=cwd)
        if check and p.returncode != 0:
            raise RuntimeError(f"{' '.join(cmd)} failed: {p.stderr.strip()}")
        return p.stdout
    if quiet:
        p = subprocess.run(
            cmd,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
            env=c_env(),
            cwd=cwd,
        )
        if check and p.returncode != 0:
            raise RuntimeError(f"{' '.join(cmd)} failed: {p.stderr.strip()}")
        return ""
    p = subprocess.run(cmd, env=c_env(), cwd=cwd)
    if check and p.returncode != 0:
        raise RuntimeError(f"{' '.join(cmd)} failed (exit {p.returncode})")
    return ""

def out(cmd, env=None):
    e = c_env(env)
    p = subprocess.run(cmd, text=True, capture_output=True, env=e, stdin=subprocess.DEVNULL)
    return p.stdout

def run_priv(cmd, quiet=True):
    return run(priv_prefix() + cmd, quiet=quiet)

def confirm(question, assume_yes=False):
    if assume_yes:
        return True
    if not sys.stdin.isatty():
        return False
    try:
        a = input(f"{question} [y/N] ")
    except EOFError:
        return False
    return a.strip().lower() in ("y", "yes")

def installed():
    res = {}
    for line in out(["pacman", "-Q"]).splitlines():
        if " " in line:
            n, v = line.split(" ", 1)
            res[n] = v.strip()
    return res

def parse_size(text):
    """Bytes from pacman's human size like '105.91 MiB'."""
    m = re.match(r"([0-9.]+)\s*([KMGTP]?i?B)", text.strip())
    if not m:
        return 0
    mult = {"B": 1, "KiB": 1024, "MiB": 1024**2, "GiB": 1024**3, "TiB": 1024**4}
    return int(float(m.group(1)) * mult.get(m.group(2), 1))

def human_size(n):
    if not n:
        return "-"
    val = float(n)
    for unit in ("B", "KiB", "MiB", "GiB", "TiB"):
        if val < 1024 or unit == "TiB":
            return f"{int(val)} B" if unit == "B" else f"{val:.1f} {unit}"
        val /= 1024
    return "-"

def installed_info():
    """Parsed `pacman -Qi`: name -> {version, size, reason, depends, required_by}."""
    info = {}
    cur = None
    for line in out(["pacman", "-Qi"]).splitlines():
        if not line.strip():
            cur = None
            continue
        if ":" not in line:
            continue
        key, val = line.split(":", 1)
        key = key.strip()
        val = val.strip()
        if key == "Name":
            cur = {"name": val}
            info[val] = cur
        elif cur is not None:
            if key == "Version":
                cur["version"] = val
            elif key == "Installed Size":
                cur["size"] = parse_size(val)
            elif key == "Install Reason":
                cur["reason"] = val
            elif key == "Depends On":
                cur["depends"] = val
            elif key == "Required By":
                cur["required_by"] = val
    return info

def explicit():
    return {l.strip() for l in out(["pacman", "-Qqe"]).splitlines() if l.strip()}

def repo_names():
    return {l.strip() for l in out(["pacman", "-Slq"]).splitlines() if l.strip()}

def orphans():
    p = capture(["pacman", "-Qdtq"])
    return [l.strip() for l in p.stdout.splitlines() if l.strip()]

def vercmp(a, b):
    """Compare two pacman versions: -1 if a<b, 0 if equal, 1 if a>b."""
    a, b = str(a), str(b)
    if a == b:
        return 0
    exe = shutil.which("vercmp")
    if exe:
        r = capture([exe, a, b])
        if r.returncode == 0 and r.stdout.strip() in ("-1", "0", "1"):
            return int(r.stdout.strip())

    def parts(v):
        out_parts = []
        for tok in re.findall(r"[0-9]+|[^0-9]+", v):
            out_parts.append((0, int(tok), "") if tok.isdigit() else (1, 0, tok))
        return out_parts

    pa, pb = parts(a), parts(b)
    return (pa > pb) - (pa < pb)

def aur_rpc(url):
    try:
        with urllib.request.urlopen(url, timeout=20) as r:
            return json.load(r)
    except Exception:
        return None

def aur_versions(names):
    """name -> latest AUR version; None when the RPC lookup failed."""
    res = {}
    failed = False
    for i in range(0, len(names), 50):
        chunk = names[i : i + 50]
        q = "&".join("arg[]=" + urllib.parse.quote(n) for n in chunk)
        data = aur_rpc(f"https://aur.archlinux.org/rpc/v5/info?{q}")
        if data is None:
            failed = True
            continue
        for r in data.get("results", []):
            res[r.get("Name", "")] = r.get("Version", "")
    return None if failed else res
