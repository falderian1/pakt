"""Package planning and user-level service reconciliation."""

from . import binpkg
from . import core as _core
from . import remotes
from . import state as _state
from .tokens import local_dir, local_version, looks_like_bin, tok_base, tok_ver


class Plan:
    def __init__(self):
        self.repo = []
        self.aur = []
        self.local = []
        self.bin = []
        self.pinned = []
        self.pinned_nosrc = []
        self.extra = []
        self.declared = set()

    def empty(self):
        return not (self.repo or self.aur or self.local or self.bin or self.pinned or self.pinned_nosrc)

def make_plan(cfg, rebuild_local=False, refresh=False):
    tokens = cfg.active()
    groups = ", ".join(u for u, _ in cfg.uses) or "(none)"
    _core.log(f"active groups: {groups}; {len(tokens)} declared package(s)")
    if refresh:
        remotes.refresh_remote(tokens)
    _core.log("reading installed packages")
    inst = _core.installed()
    repos = None
    p = Plan()
    for tok in tokens:
        if looks_like_bin(tok):
            info = binpkg.load(tok)
            base = info["pkgname"]
            p.declared.add(base)
            if base not in inst or rebuild_local or inst.get(base) != info["version"]:
                p.bin.append((tok, info))
            continue
        remotes.ensure_remote(tok)
        base = tok_base(tok)
        p.declared.add(base)
        if local_dir(tok) is not None:
            lv = local_version(local_dir(tok))
            if base not in inst or rebuild_local or (lv is not None and inst.get(base) != lv):
                p.local.append(tok)
            continue
        ver = tok_ver(tok)
        if ver is not None:
            if inst.get(base) != ver:
                arch = _state.find_archive(base, ver)
                if arch:
                    p.pinned.append((base, ver, arch))
                else:
                    p.pinned_nosrc.append((base, ver))
            continue
        if base in inst:
            continue
        if tok.startswith("aur:"):
            p.aur.append(base)
        else:
            if repos is None:
                repos = _core.repo_names()
            if base in repos:
                p.repo.append(base)
            else:
                p.aur.append(base)
    p.extra = sorted(n for n in _core.explicit() if n not in p.declared)
    changes = (
        len(p.repo) + len(p.aur) + len(p.local) + len(p.bin)
        + len(p.pinned) + len(p.pinned_nosrc)
    )
    _core.log(f"plan: {len(p.declared)} declared, {changes} change(s), {len(p.extra)} extra")
    return p

def repo_plan_info(names):
    """Resolved repo/version/sizes from `pacman -Si` for planned repo packages."""
    info = {}
    if not names:
        return info
    p = _core.capture(["pacman", "-Si", "--"] + list(names))
    cur = None
    for line in p.stdout.splitlines():
        if not line.strip():
            cur = None
            continue
        if ":" not in line:
            continue
        k, v = line.split(":", 1)
        k, v = k.strip(), v.strip()
        if k == "Repository":
            cur = {"repo": v}
        elif k == "Name":
            if cur is None:
                cur = {}
            cur["name"] = v
            info[v] = cur
        elif cur is not None:
            if k == "Version":
                cur["version"] = v
            elif k == "Download Size":
                cur["download"] = _core.parse_size(v)
            elif k == "Installed Size":
                cur["installed"] = _core.parse_size(v)
    return info

def print_plan(p, repo_info=None):
    if p.repo:
        if repo_info is None:
            repo_info = repo_plan_info(p.repo)
        print(_core.bold("install (repo):"))
        for n in p.repo:
            it = repo_info.get(n)
            if it:
                label = f"{it.get('repo', '?')}/{n}"
                line = f"  {_core.cyan(label)} {_core.bold(it.get('version', '?'))}"
                sizes = []
                dl = it.get("download")
                ins = it.get("installed")
                if dl:
                    sizes.append(f"download {_core.human_size(dl)}")
                if ins:
                    sizes.append(f"installed {_core.human_size(ins)}")
                if sizes:
                    line += _core.dim("  (" + ", ".join(sizes) + ")")
                print(line)
            else:
                print(f"  {n}")
    if p.aur:
        print(_core.bold("install (AUR): "), " ".join(p.aur))
    if p.local:
        print(_core.bold("install (local):"))
        for t in p.local:
            print(" ", t)
    if p.bin:
        print(_core.bold("install (bin):"))
        for _t, info in p.bin:
            print(f"  {info['pkgname']} {info['version']}")
    if p.pinned:
        print(_core.bold("install (pinned):"))
        for n, v, _ in p.pinned:
            print(f"  {n}={v}")
    if p.pinned_nosrc:
        print(_core.yellow("pinned, no cached archive (download manually):"), " ".join(f"{n}={v}" for n, v in p.pinned_nosrc))

def pinned_error(p):
    """Return an error message when pinned versions have no local archive."""
    if not p.pinned_nosrc:
        return None
    items = ", ".join(f"{n}={v}" for n, v in p.pinned_nosrc)
    return (
        f"missing archive(s) for pinned package(s): {items}\n"
        f"hint: copy the matching .pkg.tar.* into {_core.STORE} and retry"
    )

def print_extra(p):
    if p.extra:
        print(_core.yellow("extra (explicit, not declared):"), " ".join(p.extra))

def services_pending(cfg):
    pend = []
    for act, unit in cfg.services:
        state = _core.out(["systemctl", "--user", "is-enabled", unit]).strip()
        if act == "enable" and state != "enabled":
            pend.append((act, unit))
        elif act == "disable" and state != "disabled":
            pend.append((act, unit))
        elif act == "mask" and state != "masked":
            pend.append((act, unit))
        elif act == "unmask" and state == "masked":
            pend.append((act, unit))
    return pend

def apply_services(cfg):
    for act, unit in services_pending(cfg):
        _core.log(f"service: {act} {unit}")
        _core.run(["systemctl", "--user", act, unit])

def aur_upgrade_plan(cfg, inst, repos):
    """Installed active AUR packages with a newer version upstream."""
    names = []
    for tok in cfg.active():
        if local_dir(tok) is not None or looks_like_bin(tok) or tok_ver(tok) is not None:
            continue
        name = tok_base(tok)
        if name not in inst:
            continue
        if tok.startswith("aur:") or name not in repos:
            if name not in names:
                names.append(name)
    names.sort()
    if not names:
        return []
    _core.log(f"checking AUR versions for {len(names)} package(s)")
    vers = _core.aur_versions(names)
    if vers is None:
        _core.warn("AUR version lookup failed; skipping AUR upgrades")
        return []
    ups = []
    for n in names:
        latest = vers.get(n)
        old = inst.get(n)
        if latest and old and _core.vercmp(latest, old) > 0:
            ups.append((n, old, latest))
    return ups
