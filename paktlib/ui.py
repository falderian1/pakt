"""Terminal formatting and search result rendering."""

import re
import shutil
import sys
import urllib.parse

from . import core as _core


def aur_search(terms):
    q = urllib.parse.quote("+".join(terms), safe="")
    data = _core.aur_rpc(f"https://aur.archlinux.org/rpc/v5/search/{q}?by=name-desc")
    if data is None:
        return None
    return data.get("results", [])

def human_age(ts):
    import time

    if not ts:
        return ""
    d = max(0, int(time.time()) - int(ts))
    if d < 3600:
        return f"{d // 60}m"
    if d < 86400:
        return f"{d // 3600}h"
    if d < 86400 * 30:
        return f"{d // 86400}d"
    if d < 86400 * 365:
        return f"{d // 86400 // 30}mo"
    return f"{d // 86400 // 365}y"

def pad(text, width):
    """Left-justify by visible width (ignores ANSI codes)."""
    visible = len(re.sub(r"\x1b\[[0-9;]*m", "", text))
    return text + " " * max(0, width - visible)

def vlen(text):
    return len(re.sub(r"\x1b\[[0-9;]*m", "", text))

def term_width(default=100):
    try:
        return shutil.get_terminal_size((default, 24)).columns
    except OSError:
        return default

def wrap_words(text, width, indent=""):
    """Word-wrap plain text to `width` columns; continuation lines get `indent`."""
    words = text.split()
    if not words:
        return []
    lines, cur = [], ""
    for w in words:
        cand = w if not cur else cur + " " + w
        if len(cand) <= width or not cur:
            cur = cand
        else:
            lines.append(indent + cur)
            cur = w
    if cur:
        lines.append(indent + cur)
    return lines

def highlight_terms(text, terms, base="cat"):
    """Bold+color every query term occurrence (case-insensitive, TTY only)."""
    clean = [t for t in sorted(set(terms), key=len, reverse=True) if t]
    if not clean or not _core._tty():
        return text
    suffix = "\x1b[36m" if base == "cyan" else ""
    pat = re.compile("(" + "|".join(re.escape(t) for t in clean) + ")", re.I)
    return pat.sub(lambda m: _core.bold(_core.yellow(m.group(0))) + suffix, text)

def print_desc(desc, terms):
    """Indented, wrapped, query-highlighted description block."""
    width = max(40, term_width() - 4)
    for line in wrap_words(desc, width):
        print("    " + highlight_terms(line, terms))

def parse_repo_search(raw):
    """Parse `pacman -Ss` output into dicts (repo, name, ver, desc)."""
    items = []
    cur = None
    for line in raw.splitlines():
        if not line.strip():
            continue
        if line[0] in " \t":
            if cur is not None:
                piece = line.strip()
                if piece.startswith("[installed"):
                    cur["installed"] = True
                else:
                    cur["desc"] = (cur["desc"] + " " + piece).strip()
            continue
        m = re.match(r"^(\S+?)/(\S+)\s+(\S+)(.*)$", line)
        if m:
            repo, name, ver, rest = m.groups()
            cur = {
                "repo": repo,
                "name": name,
                "ver": ver,
                "installed": "[installed" in rest,
                "desc": "",
            }
            items.append(cur)
        elif cur is not None:
            cur["desc"] = (cur["desc"] + " " + line.strip()).strip()
    return items

def print_repo(items, terms):
    inst = _core.installed()
    for it in items:
        head = [_core.cyan(f"{it['repo']}/{highlight_terms(it['name'], terms, 'cyan')}"), _core.bold(it["ver"])]
        if it["installed"] or it["name"] in inst:
            head.append(_core.yellow("[installed]"))
        print(" ".join(head))
        if it["desc"]:
            print_desc(it["desc"], terms)

def aur_rank(r, terms):
    """Relevance bucket: exact name, then prefix, then substring, then rest."""
    name = (r.get("Name") or "").lower()
    lows = [t.lower() for t in terms if t]
    if not lows:
        return 2
    if any(name == t for t in lows):
        return 0
    if any(name.startswith(t) for t in lows):
        return 1
    return 2

def print_aur(results, terms=()):
    """repo/name version (+votes pop) [age] [installed] [out-of-date] / description."""
    inst = _core.installed()
    ranked = sorted(
        results,
        key=lambda r: (
            aur_rank(r, terms),
            -float(r.get("Popularity") or 0),
            (r.get("Name") or "").lower(),
        ),
    )
    for r in ranked:
        name = r.get("Name", "")
        ver = r.get("Version", "")
        head = [_core.cyan("aur/" + highlight_terms(name, terms, "cyan")), _core.bold(ver)]
        votes, pop = r.get("NumVotes"), r.get("Popularity")
        if votes is not None and pop is not None:
            head.append(_core.green(f"(+{votes} {pop:.2f})"))
        elif votes is not None:
            head.append(_core.green(f"(+{votes})"))
        age = human_age(r.get("LastModified"))
        if age:
            head.append(_core.dim(f"[{age}]"))
        if name in inst:
            head.append(_core.yellow("[installed]"))
        if r.get("OutOfDate"):
            head.append(_core.red("[out-of-date]"))
        print(" ".join(head))
        desc = (r.get("Description") or "").strip()
        if desc:
            print_desc(desc, terms)
