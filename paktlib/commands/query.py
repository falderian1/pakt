"""Read-only query commands: list, why, search."""

from .. import core as _core
from .. import ui
from ..args import parse_args
from ..config import load_config
from ..tokens import local_dir, looks_like_bin, tok_base, token_key


def cmd_list(args):
    opts, _ = parse_args("list", args)
    if opts is None:
        return
    all_ = opts["all"]
    no_header = opts["no_header"]
    sort_by = opts["sort"]
    limit = opts["limit"]
    filt = opts["filter"]
    if sort_by == "help":
        print("sort keys: name, size, installed, group")
        return
    cfg = load_config()
    inst = _core.installed()
    qi = _core.installed_info()
    repos = _core.repo_names()
    rows = []
    seen = set()
    for u, _ in cfg.uses:
        for tok in cfg.groups.get(u, []):
            base = tok_base(tok)
            if base in seen:
                continue
            seen.add(base)
            if local_dir(tok):
                src = "local"
            elif looks_like_bin(tok):
                src = "bin"
            elif tok.startswith("aur:") or base not in repos:
                src = "aur"
            else:
                src = "repo"
            row = {
                "name": base,
                "installed": inst.get(base, "missing"),
                "size": qi.get(base, {}).get("size", 0),
                "group": u,
                "src": src,
            }
            rows.append(row)
    if all_:
        for name in sorted(_core.explicit() - seen):
            rows.append(
                {
                    "name": name,
                    "installed": inst.get(name, "missing"),
                    "size": qi.get(name, {}).get("size", 0),
                    "group": "-",
                    "src": "extra",
                }
            )
    if filt is not None:
        rows = [r for r in rows if any(filt in str(v) for v in r.values())]
    keys = {
        "name": lambda r: r["name"],
        "group": lambda r: (r["group"], r["name"]),
        "installed": lambda r: (r["installed"], r["name"]),
        "size": lambda r: (r["size"], r["name"]),
    }
    if sort_by not in keys:
        _core.die(f"unknown sort key '{sort_by}' (try 'help')")
    rows.sort(key=keys[sort_by], reverse=sort_by == "size")
    if limit:
        rows = rows[:limit]
    if not rows:
        print("no packages")
        return
    w = max([len(r["name"]) for r in rows] + [4])
    if not no_header:
        print(_core.bold(f"{'NAME':<{w}}  {'INSTALLED':<20} {'SIZE':>10}  {'GROUP':<8} SRC"))
    for r in rows:
        name = f"{r['name']:<{w}}"
        inst_txt = f"{r['installed']:<20}"
        if r["installed"] == "missing":
            inst_txt = _core.red(inst_txt)
        size_txt = f"{_core.human_size(r['size']):>10}" if r["installed"] != "missing" else f"{'-':>10}"
        grp = f"{r['group']:<8}"
        print(f"{_core.cyan(name)}  {inst_txt} {size_txt}  {grp} {_core.dim(r['src'])}")

def cmd_why(args):
    if not args:
        _core.die("usage: pakt why <pkg>...")
    cfg = load_config()
    decl = {}
    for u, _ in cfg.uses:
        for tok in cfg.groups.get(u, []):
            decl.setdefault(token_key(tok), []).append(u)
    qi = _core.installed_info()
    for t in args:
        name = token_key(t)
        print(f"{name}:")
        if name in decl:
            print("  declared in group: " + ", ".join(dict.fromkeys(decl[name])))
        else:
            print("  not declared in active groups")
        p = _core.capture(["pacman", "-Q", name])
        if p.returncode == 0:
            print(f"  installed: {p.stdout.strip()}")
            info = qi.get(name, {})
            if "reason" in info:
                print(f"  reason: {info['reason']}")
            if "required_by" in info:
                print(f"  required by: {info['required_by']}")
            if "depends" in info:
                print(f"  depends on: {info['depends']}")
        else:
            print("  not installed")

def cmd_search(args):
    opts, terms = parse_args("search", args)
    if opts is None:
        return
    mode = opts["mode"]
    if not terms:
        _core.die("usage: pakt search [--aur|--repo] <term>...")
    hits = False
    aur_failed = False
    if mode in ("both", "repo"):
        p = _core.capture(["pacman", "-Ss", "--"] + terms)
        items = ui.parse_repo_search(p.stdout)
        if items:
            print(_core.bold(":: repos") + _core.dim(f" ({len(items)})"))
            ui.print_repo(items, terms)
            hits = True
    if mode in ("both", "aur"):
        results = ui.aur_search(terms)
        if results is None:
            _core.warn("AUR search failed (network or RPC error)")
            aur_failed = True
        elif results:
            print(_core.bold(":: AUR") + _core.dim(f" ({len(results)})"))
            ui.print_aur(results, terms)
            hits = True
    if not hits and not aur_failed:
        print("no matches")
