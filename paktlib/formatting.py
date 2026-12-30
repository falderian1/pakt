"""Canonical config formatter."""

import re

from .config import brace_delta, parse_config, strip_comment, tokenize


def format_config(src, width=88):
    """Canonical layout: 2-space indent, 88-col wrapping, comments kept.

    `bashrc {}` stays verbatim (shell functions are never reflowed).
    Returns (text, errors).
    """
    cfg, errors, _ = parse_config(src)
    if errors:
        return None, errors
    lines = src.splitlines()
    out = []
    blank = [False]

    def push(s):
        if blank[0] and out:
            out.append("")
        blank[0] = False
        out.append(s)

    def comment_of(raw):
        idx = raw.find("#")
        return raw[idx:].rstrip() if idx >= 0 else None

    def wrap_tokens(tokens, comment):
        cur = ""
        for t in tokens:
            if not cur:
                cur = t
            elif 2 + len(cur) + 1 + len(t) <= width:
                cur += " " + t
            else:
                push("  " + cur)
                cur = t
        if cur and comment and 2 + len(cur) + 2 + len(comment) <= width:
            push("  " + cur + "  " + comment)
        elif cur:
            push("  " + cur)
            if comment:
                push("  " + comment.strip())
        elif comment:
            push("  " + comment.strip())

    i = 0
    while i < len(lines):
        raw = lines[i]
        i += 1
        code = strip_comment(raw)
        toks = tokenize(code)
        if not toks:
            t = raw.strip()
            if t:
                push(t)
            else:
                blank[0] = True
            continue
        kw = toks[0]

        if kw == "use":
            items = []
            inner_comments = []
            done = "}" in toks
            items.extend(t for t in toks[1:] if t not in "{}")
            while not done and i < len(lines):
                nxt = lines[i]
                i += 1
                c = comment_of(nxt)
                if c and not strip_comment(nxt).strip():
                    inner_comments.append(c.strip())
                    continue
                for t in tokenize(strip_comment(nxt)):
                    if t == "}":
                        done = True
                        break
                    items.append(t)
            hcomment = comment_of(raw)
            one = "use { " + " ".join(items) + " }"
            if len(one) <= width:
                if hcomment and len(one) + 2 + len(hcomment) <= width:
                    push(one + "  " + hcomment)
                else:
                    push(one)
                    if hcomment:
                        push(hcomment)
            else:
                push("use {")
                for it in items:
                    push("  " + it)
                push("}")
                if hcomment:
                    push(hcomment)
            for c in inner_comments:
                push(c)

        elif kw == "group":
            name = toks[1] if len(toks) > 1 else ""
            hcomment = comment_of(raw)
            push(f"group {name} {{" + (f"  {hcomment}" if hcomment else ""))
            buf = []

            def flush(comment=None):
                if not buf:
                    if comment:
                        push("  " + comment)
                    return
                rows, cur = [], ""
                for t in buf:
                    if not cur:
                        cur = t
                    elif 2 + len(cur) + 1 + len(t) <= width:
                        cur += " " + t
                    else:
                        rows.append("  " + cur)
                        cur = t
                rows.append("  " + cur)
                del buf[:]
                if comment:
                    if len(rows[-1]) + 2 + len(comment) <= width:
                        rows[-1] += "  " + comment
                    else:
                        rows.append("  " + comment)
                for r in rows:
                    push(r)

            rest = [t for t in toks[3:] if t not in "{}"]
            buf.extend(rest)
            if "}" in toks[3:]:
                flush()
                push("}")
                continue
            while i < len(lines):
                nxt = lines[i]
                i += 1
                ntoks = tokenize(strip_comment(nxt))
                nc = comment_of(nxt)
                if ntoks == ["}"]:
                    break
                if not ntoks:
                    if nc:
                        flush()
                        push("  " + nc.strip())
                    else:
                        flush()
                        blank[0] = True
                    continue
                buf.extend(t for t in ntoks if t not in "{}")
                if nc:
                    flush(nc.strip())
            flush()
            push("}")

        elif kw in ("services", "aliases"):
            push(f"{kw} {{")
            while i < len(lines):
                nxt = lines[i]
                i += 1
                t = nxt.strip()
                if not t:
                    continue
                if t == "}":
                    break
                if t.startswith("#"):
                    push("  " + t)
                    continue
                if kw == "aliases":
                    # alias values may contain '#'; parser keeps the raw line
                    push("  " + re.sub(r"\s*=\s*", "=", t, count=1))
                    continue
                c = comment_of(nxt)
                body = " ".join(strip_comment(nxt).split())
                push("  " + body + (f"  {c}" if c else ""))
            push("}")

        elif kw == "bashrc":
            push("bashrc {")
            depth = 0
            heredoc = None
            while i < len(lines):
                l = lines[i].rstrip()
                i += 1
                t = l.strip()
                if heredoc is not None:
                    out.append(l)
                    if t == heredoc:
                        heredoc = None
                    continue
                if t == "}" and depth == 0:
                    break
                if not t:
                    blank[0] = True
                    continue
                if t.startswith("#"):
                    push("  " * (depth + 1) + t)
                    continue
                if t.startswith("}"):
                    depth = max(0, depth - 1)
                push("  " * (depth + 1) + t)
                m = re.search(r"<<-?\s*['\"]?([A-Za-z_][A-Za-z0-9_]*)['\"]?", t)
                if m:
                    heredoc = m.group(1)
                else:
                    depth = max(0, depth + brace_delta(t))
            push("}")

        else:
            push(raw.rstrip())

    while out and not out[-1].strip():
        out.pop()
    return "\n".join(out) + ("\n" if out else ""), []
