"""Config DSL parser and in-place editors."""

import os
import sys

from . import core as _core
from .tokens import (
    local_dir,
    looks_like_bin,
    pkg_name,
    quick_local_name,
    spec,
    token_key,
    validate_pkg,
)


class ConfigError(Exception):
    pass

def tokenize(code):
    toks, cur = [], ""
    for ch in code:
        if ch in "{}":
            if cur:
                toks.append(cur)
                cur = ""
            toks.append(ch)
        elif ch.isspace():
            if cur:
                toks.append(cur)
                cur = ""
        else:
            cur += ch
    if cur:
        toks.append(cur)
    return toks

def strip_comment(line):
    i = line.find("#")
    return line if i < 0 else line[:i]

def leading_ws(s):
    return s[: len(s) - len(s.lstrip())]

def valid_name(s, allow_dash=True):
    return (
        bool(s)
        and not s.startswith("-")
        and all(c.isascii() and (c.isalnum() or c == "_" or (allow_dash and c == "-")) for c in s)
    )

def brace_delta(line):
    d = 0
    sq = dq = esc = False
    word_start = True
    for ch in line:
        if esc:
            esc = False
            word_start = False
            continue
        if sq:
            if ch == "'":
                sq = False
            word_start = False
            continue
        if dq:
            if ch == "\\":
                esc = True
            elif ch == '"':
                dq = False
            word_start = False
            continue
        if ch == "\\":
            esc = True
            word_start = False
            continue
        if ch == "#" and word_start:
            break
        if ch == "'":
            sq = True
        elif ch == '"':
            dq = True
        elif ch == "{":
            d += 1
        elif ch == "}":
            d -= 1
        word_start = ch.isspace() or ch in ";|&(){}"
    return d

def parse_alias_line(line):
    if "=" not in line:
        raise ConfigError("expected alias NAME=VALUE")
    name, value = line.split("=", 1)
    name, value = name.strip(), value.strip()
    if not name or name.startswith("-") or not all(c.isascii() and (c.isalnum() or c in "_-.") for c in name):
        raise ConfigError(f"invalid alias name '{name}'")
    if not value:
        raise ConfigError(f"alias '{name}' has an empty value")
    return name, value

SERVICE_ACTIONS = ("enable", "disable", "mask", "unmask")

def valid_unit(u):
    return bool(u) and not u.startswith("-") and all(c.isascii() and (c.isalnum() or c in "@_.:-") for c in u)

class Config:
    def __init__(self):
        self.uses = []  # [(name, line)]
        self.groups = {}  # name -> [tokens]
        self.group_lines = {}
        self.services = []  # [(action, unit)]
        self.aliases = []  # [(name, value)]
        self.bashrc = []
        self.warnings = []

    def group(self, name):
        return self.groups.get(name, [])

    def active(self):
        seen = set()
        out_toks = []
        for u, _ in self.uses:
            for tok in self.groups.get(u, []):
                key = token_key(tok)
                if key not in seen:
                    seen.add(key)
                    out_toks.append(tok)
        return out_toks

def parse_config(src):
    errors = []
    warnings = []
    cfg = Config()
    st = "top"
    open_line = 0
    cur_group = None
    bashrc_depth = 0

    def add_use(name, line):
        if not valid_name(name, True):
            errors.append((line, f"invalid group name '{name}'"))
        elif any(g == name for g, _ in cfg.uses):
            errors.append((line, f"group '{name}' listed twice in use"))
        else:
            cfg.uses.append((name, line))

    def add_pkg(tok, line, group):
        msg = validate_pkg(tok)
        if msg:
            errors.append((line, msg))
        elif tok in cfg.groups[group]:
            warnings.append((line, f"duplicate package '{tok}' in group '{group}'"))
        else:
            cfg.groups[group].append(tok)

    for i, raw in enumerate(src.splitlines(), 1):
        if st == "aliases":
            t = raw.strip()
            if not t or t.startswith("#"):
                continue
            if t == "}":
                st = "top"
                continue
            try:
                name, value = parse_alias_line(t)
            except ConfigError as e:
                errors.append((i, str(e)))
                continue
            old = next((v for n, v in cfg.aliases if n == name), None)
            if old is not None:
                warnings.append((i, f"alias '{name}' redefined (was '{old}')"))
                cfg.aliases = [(n, v) for n, v in cfg.aliases if n != name]
            cfg.aliases.append((name, value))
            continue
        if st == "bashrc":
            if raw.strip() == "}" and bashrc_depth == 0:
                st = "top"
                continue
            cfg.bashrc.append(raw.rstrip())
            bashrc_depth = max(0, bashrc_depth + brace_delta(raw.strip()))
            continue

        code = strip_comment(raw)
        toks = tokenize(code)
        if not toks:
            continue

        if st == "services":
            if toks == ["}"]:
                st = "top"
                continue
            parts = toks
            if len(parts) != 2:
                errors.append((i, "expected 'enable|disable|mask|unmask UNIT'"))
                continue
            act, unit = parts
            if act not in SERVICE_ACTIONS:
                errors.append((i, f"unknown service action '{act}' (expected enable|disable|mask|unmask)"))
            elif not valid_unit(unit):
                errors.append((i, f"invalid service unit '{unit}'"))
            else:
                cfg.services.append((act, unit))
            continue

        if st == "use":
            for t in toks:
                if t == "}":
                    st = "top"
                    if toks.index(t) != len(toks) - 1:
                        errors.append((i, "trailing tokens after '}'"))
                    break
                add_use(t, i)
            continue

        if st == "group":
            for j, t in enumerate(toks):
                if t == "}":
                    st = "top"
                    cur_group = None
                    if j != len(toks) - 1:
                        errors.append((i, "trailing tokens after '}'"))
                    break
                add_pkg(t, i, cur_group)
            continue

        # top level
        kw = toks[0]
        k = 1
        if kw == "use":
            if k >= len(toks) or toks[k] != "{":
                errors.append((i, "expected '{' after 'use'"))
                continue
            st = "use"
            open_line = i
            for t in toks[k + 1 :]:
                if t == "}":
                    st = "top"
                    if toks[-1] != "}":
                        errors.append((i, "trailing tokens after '}'"))
                    break
                add_use(t, i)
        elif kw == "group":
            if k + 1 >= len(toks) or toks[k + 1] != "{":
                errors.append((i, "expected 'group NAME {'"))
                continue
            name = toks[k]
            if not valid_name(name, True):
                errors.append((i, f"invalid group name '{name}'"))
                continue
            if name in cfg.groups:
                errors.append((i, f"duplicate group '{name}'"))
                continue
            cfg.groups[name] = []
            open_line = i
            rest = toks[k + 2 :]
            if "}" in rest:
                close_idx = rest.index("}")
                for t in rest[:close_idx]:
                    add_pkg(t, i, name)
                if close_idx != len(rest) - 1:
                    errors.append((i, "trailing tokens after '}'"))
            else:
                st = "group"
                cur_group = name
                for t in rest:
                    add_pkg(t, i, name)
        elif kw in ("services", "aliases", "bashrc"):
            if k >= len(toks) or toks[k] != "{":
                errors.append((i, f"expected '{{' after '{kw}'"))
                continue
            rest = toks[k + 1 :]
            open_line = i
            if rest:
                if rest == ["}"]:
                    continue
                errors.append((i, f"'{kw}' block must start on its own line"))
                continue
            st = kw
        else:
            errors.append((i, f"unknown keyword '{kw}' (expected 'use', 'group', 'services', 'aliases' or 'bashrc')"))

    if st == "use":
        errors.append((open_line, "unbalanced '{': 'use' block is never closed"))
    elif st == "group":
        errors.append((open_line, "unbalanced '{': group block is never closed"))
    elif st == "services":
        errors.append((open_line, "unbalanced '{': 'services' block is never closed"))
    elif st == "aliases":
        errors.append((open_line, "unbalanced '{': 'aliases' block is never closed"))
    elif st == "bashrc":
        errors.append((open_line, "unbalanced '{': 'bashrc' block is never closed"))

    for u, line in cfg.uses:
        if u not in cfg.groups:
            defined = ", ".join(cfg.groups)
            errors.append((line, f"unknown group '{u}' in use (defined: {defined})"))
    for g, pkgs in cfg.groups.items():
        if not pkgs:
            warnings.append((0, f"group '{g}' is empty"))

    # conflicting declarations across active groups
    seen = {}
    for u, _ in cfg.uses:
        for tok in cfg.groups.get(u, []):
            msg = validate_pkg(tok)
            if msg:
                continue
            key = token_key(tok)
            if key in seen and seen[key] != tok:
                errors.append((0, f"'{key}' declared twice with different specs ('{seen[key]}' and '{tok}')"))
            seen[key] = tok

    cfg.warnings = list(dict.fromkeys(warnings))
    return cfg, errors, warnings

def load_config():
    if not _core.CONF.exists():
        _core.die(f"cannot read {_core.CONF} — create it with your groups and a 'use {{ ... }}' line (or run 'pakt init')")
    try:
        text = _core.CONF.read_text()
    except OSError as e:
        _core.die(f"cannot read {_core.CONF}: {e}")
    cfg, errors, _ = parse_config(text)
    if errors:
        for line, msg in errors:
            print(f"line {line}: {msg}" if line else msg, file=sys.stderr)
        _core.die(f"invalid config: {_core.CONF}")
    for line, msg in cfg.warnings:
        if msg.startswith("group '") and msg.endswith("' is empty"):
            continue
        print(f"pakt: warning: line {line}: {msg}" if line else f"pakt: warning: {msg}", file=sys.stderr)
    return cfg

def edit_use(src, groups):
    lines = src.splitlines()
    start = end = None
    for i, l in enumerate(lines):
        t = tokenize(strip_comment(l))
        if t and t[0] == "use":
            start = i
            found = "}" in t
            j = i
            while not found and j + 1 < len(lines):
                j += 1
                found = "}" in tokenize(strip_comment(lines[j]))
            end = j
            break
    new_stmt = f"use {{ {' '.join(groups)} }}"
    if start is not None:
        indent = leading_ws(lines[start])
        repl = []
        stmt = f"{indent}{new_stmt}"
        if "#" in lines[start]:
            stmt += "  " + lines[start][lines[start].find("#") :].rstrip()
        repl.append(stmt)
        for l in lines[start + 1 : end + 1]:
            if "#" in l:
                c = l[l.find("#") :].rstrip()
                if c:
                    repl.append(f"{indent}{c}")
        lines[start : end + 1] = repl
    else:
        lines.insert(0, new_stmt)
    return "\n".join(lines) + "\n"

def find_group_header(lines, group):
    for i, l in enumerate(lines):
        t = tokenize(strip_comment(l))
        if len(t) >= 3 and t[0] == "group" and t[1] == group and t[2] == "{":
            return i
    return None

def edit_add(src, group, new_pkgs):
    if not valid_name(group, True):
        return src, 0
    cfg, errors, _ = parse_config(src)
    if errors:
        raise ConfigError("; ".join(f"line {l}: {m}" if l else m for l, m in errors))
    existing = {token_key(p) for p in cfg.group(group)}
    add = []
    for p in new_pkgs:
        if validate_pkg(p) is None and token_key(p) not in existing:
            add.append(p)
            existing.add(token_key(p))
    if not add:
        return src, 0
    lines = src.splitlines()
    header = find_group_header(lines, group)
    if header is None:
        body = "\n".join(f"  {p}" for p in add)
        out = src.rstrip() + f"\n\ngroup {group} {{\n{body}\n}}\n"
        return out, len(add)
    htoks = tokenize(strip_comment(lines[header]))
    if "}" in htoks:
        indent = leading_ws(lines[header])
        close = htoks.index("}")
        items = [t for t in htoks[3:close] if t not in "{}"] + add
        block = [f"{indent}group {group} {{"] + [f"{indent}  {t}" for t in items] + [f"{indent}}}"]
        lines[header : header + 1] = block
    else:
        close_line = None
        for i in range(header + 1, len(lines)):
            if tokenize(strip_comment(lines[i]))[:1] == ["}"]:
                close_line = i
                break
        if close_line is None:
            raise ConfigError(f"group '{group}' has no closing '}}'")
        foot = leading_ws(lines[close_line])
        new_lines = [f"{foot}  {p}" for p in add]
        lines[close_line:close_line] = new_lines
    return "\n".join(lines) + "\n", len(add)

def _rewrite_groups(src, transform):
    """Iterate over lines; transform tokens inside group blocks only.

    transform(tok) -> new token or None (drop). Returns (text, changed_count).
    """
    out = []
    changed_total = 0
    in_group = False
    in_block = False
    for line in src.splitlines():
        if in_block:
            out.append(line)
            if line.strip() == "}":
                in_block = False
            continue
        if "#" in line:
            code, comment = line[: line.find("#")], line[line.find("#") :]
        else:
            code, comment = line, None
        toks = tokenize(code)
        if not toks:
            out.append(line)
            continue
        first = toks[0]
        if not in_group and first in ("services", "aliases", "bashrc"):
            out.append(line)
            if "}" not in toks:
                in_block = True
            continue
        is_use = not in_group and first == "use"
        is_header = not in_group and first == "group"
        is_close = in_group and first == "}"
        if is_use or is_close:
            out.append(line)
            if is_close:
                in_group = False
            continue
        single = is_header and "}" in toks
        ws = leading_ws(line)
        start_idx = 3 if is_header else 0
        kept = []
        line_changed = False
        for idx, t in enumerate(toks):
            if idx < start_idx or t in "{}":
                kept.append(t)
                continue
            nt = transform(t)
            if nt is None:
                line_changed = True
                changed_total += 1
                continue
            if nt != t:
                line_changed = True
                changed_total += 1
            kept.append(nt)
        if not line_changed:
            out.append(line)
        else:
            s = ws + " ".join(kept)
            if comment:
                s += " " + comment
            if not is_header and not (kept and kept[0] == "group"):
                out.append(s if kept else "")
            else:
                out.append(s)
        if is_header:
            in_group = not single
    return "\n".join(out) + "\n", changed_total

def edit_remove(src, targets):
    names = {pkg_name(t) for t in targets}
    raw_targets = set(targets)

    def match(tok):
        lp = local_dir(tok)
        if lp is not None:
            return tok in raw_targets or quick_local_name(lp) in names
        return pkg_name(tok) in names

    def transform(tok):
        return None if match(tok) else tok

    new, n = _rewrite_groups(src, transform)
    if n == 0:
        return None, 0
    return new, n

def edit_pin(src, name, version):
    def transform(tok):
        if looks_like_bin(tok):
            return tok
        forced, base, _ = spec(tok)
        if base != name:
            return tok
        prefix = "aur:" if forced and not name.startswith("aur:") else ""
        if version:
            return f"{prefix}{name}={version}"
        return f"{prefix}{name}"

    return _rewrite_groups(src, transform)

def write_conf(text):
    _core.CONF.parent.mkdir(parents=True, exist_ok=True)
    tmp = _core.CONF.with_name(_core.CONF.name + f".tmp.{os.getpid()}")
    tmp.write_text(text)
    tmp.replace(_core.CONF)
