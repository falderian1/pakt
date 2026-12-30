#!/usr/bin/env python3
"""Tests for pakt (python). Mock pacman/makepkg/systemctl on PATH; no system changes."""

import contextlib
import importlib.machinery
import importlib.util
import io
import os
import shutil
import subprocess
import tempfile
import types
import unittest
import warnings
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent.parent
PAKT = HERE / "pakt"


def load_pakt_module() -> Any:
    """Import the ``pakt`` script as a module for unit-level tests."""
    import sys

    if str(HERE) not in sys.path:
        sys.path.insert(0, str(HERE))
    for name in list(sys.modules):
        if name == "paktlib" or name.startswith("paktlib."):
            del sys.modules[name]
    loader = importlib.machinery.SourceFileLoader("paktmod", str(PAKT))
    spec = importlib.util.spec_from_loader("paktmod", loader)
    if spec is None:
        raise RuntimeError("cannot create import spec for pakt")
    module = importlib.util.module_from_spec(spec)
    sys.modules["paktmod"] = module
    loader.exec_module(module)
    return module

MOCK_PACMAN = r"""#!/usr/bin/env bash
S=$MOCK_STATE
echo "pacman $*" >>"$S/calls"
case $1 in
  -Q) cat "$S/installed" ;;
  -Qqe) cat "$S/explicit" ;;
  -Slq) cat "$S/repos" ;;
  -Qdtq) exit 1 ;;
  -Qu) exit 1 ;;
  -Ss) echo "repo/fake 1.0-1"; echo "    fake package" ;;
  -T)
    shift
    [[ ${1:-} == -- ]] && shift
    for d in "$@"; do
      d=${d%%[<>=]*}
      grep -q "^$d " "$S/installed" || echo "$d"
    done
    ;;
  -Qp)
    file=${!#}
    b=$(basename "$file")
    echo "${b%%-[0-9]*}"
    ;;
  -Qi)
    if [[ -z ${2:-} ]]; then
      while read -r n v; do
        [[ -z $n ]] && continue
        echo "Name            : $n"
        echo "Version         : $v"
        echo "Installed Size  : 1.00 MiB"
        echo "Install Reason  : Explicitly installed"
        echo "Required By     : None"
        echo "Depends On      : None"
        echo
      done < "$S/installed"
    else
      n=${2:-}
      grep "^$n " "$S/installed" >/dev/null || exit 1
      echo "Name            : $n"
      echo "Installed Size  : 1.00 MiB"
      echo "Install Reason  : Explicitly installed"
      echo "Required By     : None"
      echo "Depends On      : None"
    fi
    ;;
  -S)
    for p in "$@"; do
      case $p in -*) continue ;; esac
      if ! grep -q "^$p " "$S/installed"; then
        grep -qxF "$p" "$S/repos" || { echo "error: target not found: $p" >&2; exit 1; }
        echo "$p 1.0-1" >>"$S/installed"
        grep -qxF "$p" "$S/explicit" || echo "$p" >>"$S/explicit"
      fi
    done
    ;;
  -U)
    for f in "$@"; do
      case $f in -*) continue ;; esac
      b=$(basename "$f")
      name=${b%%-[0-9]*}
      ver=$(echo "$b" | sed -E 's/^.*-([0-9][^-]*)-([^-]+)-[^-]+\.pkg\.tar\..*$/\1-\2/')
      grep -v "^$name " "$S/installed" >"$S/i.tmp" 2>/dev/null || true
      echo "$name $ver" >>"$S/i.tmp"; mv "$S/i.tmp" "$S/installed"
      grep -qxF "$name" "$S/explicit" || echo "$name" >>"$S/explicit"
    done
    ;;
  -Rns|-R|-Rdd)
    for p in "$@"; do
      case $p in -*) continue ;; esac
      grep -v "^$p " "$S/installed" >"$S/i.tmp" || true
      mv "$S/i.tmp" "$S/installed"
      grep -vxF "$p" "$S/explicit" >"$S/e.tmp" || true
      mv "$S/e.tmp" "$S/explicit"
    done
    ;;
  -Syu)
    echo ":: upgraded"
    ;;
  -D)
    ;;
esac
"""

MOCK_SYSTEMCTL = r"""#!/usr/bin/env bash
echo "systemctl $*" >>"$MOCK_STATE/calls"
case $3 in
  is-enabled) echo disabled ;;
esac
exit 0
"""

MOCK_MAKEPKG = r"""#!/usr/bin/env bash
echo "makepkg $*" >>"$MOCK_STATE/calls"
name=$(basename "$PWD")
if [[ ${1:-} == "--packagelist" ]]; then
  echo "$PWD/$name-1.0-1-x86_64.pkg.tar.zst"
  exit 0
fi
touch "$name-1.0-1-x86_64.pkg.tar.zst"
echo "makepkg $*"
"""

MOCK_GIT = r"""#!/usr/bin/env bash
# git clone --depth 1 --quiet URL DIR | git -C DIR pull|fetch|reset|rev-parse ...
echo "git $*" >>"$MOCK_STATE/calls"
if [[ ${1:-} == "clone" && $* == *broken* ]]; then
  echo "fatal: repository not found" >&2
  exit 1
fi
if [[ ${1:-} == "-C" ]]; then
  if [[ ${3:-} == "rev-parse" ]]; then echo "deadbeef"; fi
  exit 0
fi
dir="${!#}"
mkdir -p "$dir/.git"
name=$(basename "$dir")
cat >"$dir/.SRCINFO" <<EOF
pkgbase = $name
	pkgver = 1.0
	pkgrel = 1
EOF
cat >"$dir/PKGBUILD" <<EOF
pkgname=$name
pkgver=1.0
pkgrel=1
EOF
"""


class PaktTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.mock = self.tmp / "bin"
        self.mock.mkdir()
        self.state = self.tmp / "sys"
        self.state.mkdir()
        (self.state / "installed").write_text("")
        (self.state / "explicit").write_text("")
        (self.state / "calls").write_text("")
        (self.state / "repos").write_text("base\nlinux\njq\nnano\nhelix\nbtop\n")
        for name, body in (
            ("pacman", MOCK_PACMAN),
            ("systemctl", MOCK_SYSTEMCTL),
            ("makepkg", MOCK_MAKEPKG),
            ("git", MOCK_GIT),
        ):
            p = self.mock / name
            p.write_text(body)
            p.chmod(0o755)
        self.root = self.tmp / "root"
        self.home = self.tmp / "home"
        self.home.mkdir()
        self.env = {
            **os.environ,
            "PATH": f"{self.mock}:{os.environ['PATH']}",
            "MOCK_STATE": str(self.state),
            "HOME": str(self.home),
            "PAKT_SUDO": "env",
            "PAKT_PACMAN_CACHE": str(self.tmp / "pkgcache"),
        }
        (self.tmp / "pkgcache").mkdir()

    def tearDown(self):
        shutil.rmtree(self.tmp, ignore_errors=True)

    def pakt(self, *args, check=True, input=None):
        p = subprocess.run(
            [str(PAKT), "--root", str(self.root), *args],
            env=self.env,
            text=True,
            capture_output=True,
            input=input,
        )
        if check and p.returncode != 0:
            self.fail(f"pakt {' '.join(args)} failed: {p.stderr}\n{p.stdout}")
        return p

    def conf(self):
        return (self.root / "pakt.conf").read_text()

    def calls(self):
        return (self.state / "calls").read_text()

    # --- config / editing -------------------------------------------------

    def test_init_edit_flow(self):
        self.pakt("init")
        self.assertTrue((self.root / "pakt.conf").exists())
        self.pakt("add", "--no-apply", "helix", "btop")
        c = self.conf()
        self.assertIn("  helix\n", c)
        self.assertIn("  btop\n", c)
        self.pakt("add", "--no-apply", "-g", "kde", "dolphin")
        c = self.conf()
        self.assertIn("group kde {", c)
        self.assertIn("dolphin", c)
        self.pakt("use", "base", "kde")
        self.assertIn("use { base kde }", self.conf())
        self.pakt("remove", "--config-only", "btop")
        c = self.conf()
        self.assertNotIn("  btop\n", c)
        self.assertIn("  helix\n", c)
        self.assertNotEqual(
            subprocess.run(
                [str(PAKT), "--root", str(self.root), "remove", "--config-only", "nope"],
                env=self.env,
                capture_output=True,
            ).returncode,
            0,
        )
        self.assertNotEqual(
            subprocess.run([str(PAKT), "--root", str(self.root), "use", "nope"], env=self.env, capture_output=True).returncode,
            0,
        )

    def test_search_falls_back_to_aur(self):
        m = load_pakt_module()
        m.aur_rpc = lambda url: {"results": [{"Name": "floorp-bin", "Version": "12.21.6-1"}]}
        real_run = m.subprocess.run
        m.subprocess.run = lambda cmd, **kw: types.SimpleNamespace(stdout="", returncode=1) if cmd[0] == "pacman" else real_run(cmd, **kw)
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            m.cmd_search(["floorp"])
        out = buf.getvalue()
        assert ":: AUR" in out, out
        assert "aur/floorp-bin 12.21.6-1" in out, out
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            m.cmd_search(["--repo", "floorp"])
        assert "aur/" not in buf.getvalue()

    def test_doctor_reports_all_errors(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base gnmo }\ngroup base {\n  a b;c\n  -bad\n")
        p = self.pakt("doctor", check=False)
        self.assertNotEqual(p.returncode, 0)
        err = p.stderr + p.stdout
        self.assertIn("unknown group 'gnmo'", err)
        self.assertIn("unbalanced", err)
        self.assertIn("invalid package 'b;c'", err)
        self.assertIn("invalid package '-bad'", err)

    def test_extra_blocks_survive_edits(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  a\n}\nservices {\n  enable foo.service\n}\n"
            "aliases {\n  ll=ls -l\n}\nbashrc {\n  export EDITOR=helix\n}\n"
        )
        self.pakt("add", "--no-apply", "-g", "base", "b")
        self.pakt("remove", "--config-only", "a")
        c = self.conf()
        self.assertIn("enable foo.service", c)
        self.assertIn("ll=ls -l", c)
        self.assertIn("export EDITOR=helix", c)
        self.assertIn("  b\n", c)
        self.assertTrue((self.root / "pakt.conf.bak").exists() is False)

    def test_bashrc_functions_with_braces(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  helix\n}\nbashrc {\n"
            "comfy-run() {\n  echo hi\n}\n# }\nbar() {\n  echo \"}\"\n}\n}\n"
        )
        self.pakt("status")
        self.pakt("apply", "-y")
        sh = (self.root / "pakt.bashrc").read_text()
        self.assertIn("comfy-run() {", sh)
        self.assertIn('echo "}"', sh)

    def test_no_bashrc_hint_once_imported(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\nbashrc {\n  EDITOR=ms\n}\n")
        (self.home / ".bashrc").write_text(". ~/.pakt/pakt.bashrc\n")
        p = self.pakt("apply", "-y")
        self.assertNotIn("add this line to ~/.bashrc", p.stdout)

    def test_fmt_reflows_whole_group(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  7zip\n  aaa bbb\n  # section\n"
            "  ccc\n  ddd\n\n  local:~/x\n}\n"
        )
        out = self.pakt("fmt", str(self.root / "pakt.conf")).stdout
        self.assertIn("  7zip aaa bbb\n  # section\n  ccc ddd\n\n  local:~/x\n", out)
        for line in out.splitlines():
            self.assertLessEqual(len(line), 88, line)

    def test_bashrc_renders_export_and_formats_indent(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  helix\n}\nbashrc {\n"
            "        EDITOR=ms\n        VISUAL=ms\n  export PATH=$PATH:/x\n"
            "  f() {\n        echo hi\n  }\n}\n"
        )
        out = self.pakt("fmt", str(self.root / "pakt.conf")).stdout
        self.assertIn("  EDITOR=ms\n  VISUAL=ms\n", out)
        self.assertIn("  f() {\n    echo hi\n  }\n", out)
        p = self.pakt("apply", "-y")
        self.assertIn("add this line to ~/.bashrc:", p.stdout)
        sh = (self.root / "pakt.bashrc").read_text()
        self.assertIn("export EDITOR=ms\n", sh)
        self.assertIn("export VISUAL=ms\n", sh)
        self.assertIn("export PATH=$PATH:/x\n", sh)
        self.assertIn("  f() {\n        echo hi\n  }\n", sh)

    def test_pin_unpin(self):
        self.pakt("init")
        self.pakt("add", "--no-apply", "-g", "base", "jq")
        self.pakt("pin", "jq=1.8.1-2")
        self.assertIn("\n  jq=1.8.1-2\n", self.conf())
        self.pakt("unpin", "jq")
        self.assertNotIn("\n  jq=1.8.1-2\n", self.conf())
        self.assertIn("  jq\n", self.conf())
        # aur: prefix survives
        self.pakt("add", "--no-apply", "-g", "base", "aur:spotify")
        self.pakt("pin", "aur:spotify=1.2.3-1")
        self.assertIn("\n  aur:spotify=1.2.3-1\n", self.conf())
        self.pakt("unpin", "spotify")
        self.assertIn("  aur:spotify\n", self.conf())

    # --- plan / apply / rollback -----------------------------------------

    def test_apply_installs_and_is_idempotent(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix jq\n}\n")
        st = self.pakt("status")
        self.assertIn("install (repo):", st.stdout)
        self.pakt("apply", "-y")
        self.assertIn("pacman -S --needed --noconfirm --", self.calls())
        st = self.pakt("status")
        self.assertIn("up to date", st.stdout)
        self.assertIn("jq", (self.root / "state").read_text())

    def test_services_apply(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  helix\n}\nservices {\n  enable foo.service\n}\n"
        )
        self.pakt("apply", "-y")
        self.assertIn("systemctl --user enable foo.service", self.calls())

    def test_local_package_and_rollback(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n}\n")
        pkg = self.tmp / "mypkg"
        pkg.mkdir()
        (pkg / "PKGBUILD").write_text("pkgname=mypkg\n")
        self.pakt("add", "-y", str(pkg))
        self.assertIn(f"local:{pkg}", self.conf())
        self.assertIn("makepkg -f --noconfirm", self.calls())
        self.assertIn("pacman -U --noconfirm", self.calls())
        self.assertIn("mypkg 1.0", (self.state / "installed").read_text())
        self.pakt("rollback", "-y")
        self.assertIn("pacman -R --noconfirm -- mypkg", self.calls())

    def test_aur_install(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  aur:spotify\n}\n")
        self.pakt("apply", "-y")
        self.assertIn("git clone --depth 1 --quiet https://aur.archlinux.org/spotify.git", self.calls())
        self.assertIn("spotify 1.0", (self.state / "installed").read_text())

    def test_build_ignores_downloaded_source_archives(self):
        # ytm-rs-bin ships a prebuilt upstream package in source=(); it lands in
        # the build dir as *.pkg.tar.zst and must never be installed as ours.
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n}\n")
        pkg = self.tmp / "ytm-rs-bin"
        pkg.mkdir()
        (pkg / "PKGBUILD").write_text("pkgname=ytm-rs-bin\n")
        (pkg / "ytm-rs-0.5.1-1-x86_64.pkg.tar.zst").write_bytes(b"upstream")
        self.pakt("add", "-y", str(pkg))
        installed = (self.state / "installed").read_text()
        self.assertIn("ytm-rs-bin 1.0", installed)
        self.assertNotIn("ytm-rs ", installed)
        store = [p.name for p in (self.root / "store").glob("*.pkg.tar.*")]
        self.assertEqual(store, ["ytm-rs-bin-1.0-1-x86_64.pkg.tar.zst"])

    def test_store_keeps_lookalike_package_names(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n}\n")
        for n in ("ytm-rs-bin", "ytm-rs"):
            d = self.tmp / n
            d.mkdir()
            (d / "PKGBUILD").write_text(f"pkgname={n}\n")
            self.pakt("add", "-y", str(d))
        store = {p.name for p in (self.root / "store").glob("*.pkg.tar.*")}
        self.assertIn("ytm-rs-bin-1.0-1-x86_64.pkg.tar.zst", store)
        self.assertIn("ytm-rs-1.0-1-x86_64.pkg.tar.zst", store)

    def test_dep_base_is_warning_free(self):
        m = load_pakt_module()
        with warnings.catch_warnings():
            warnings.simplefilter("error", DeprecationWarning)
            self.assertEqual(m.dep_base("foo>=1.2"), "foo")
            self.assertEqual(m.dep_base("foo<2"), "foo")
            self.assertEqual(m.dep_base("foo"), "foo")

    # --- view commands ----------------------------------------------------

    def test_list_and_why(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix jq\n}\n")
        (self.state / "installed").write_text("helix 1.0-1\njq 1.8-1\n")
        (self.state / "explicit").write_text("helix\njq\nnano\n")
        out = self.pakt("list").stdout
        self.assertIn("NAME", out)
        self.assertIn("helix", out)
        out = self.pakt("list", "--all", "--filter", "nano").stdout
        self.assertIn("nano", out)
        out = self.pakt("list", "--sort", "help").stdout
        self.assertIn("size", out)
        p = self.pakt("list", "--sort", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("needs a value", p.stderr)
        out = self.pakt("why", "helix").stdout
        self.assertIn("declared in group: base", out)
        self.assertIn("installed: helix 1.0-1", out)

    def test_export_and_search(self):
        (self.state / "installed").write_text("helix 1.0-1\nspotify 1.0-1\n")
        (self.state / "explicit").write_text("helix\nspotify\n")
        out = self.pakt("export", "--stdout").stdout
        self.assertIn("use { base }", out)
        self.assertIn("  helix", out)
        self.assertIn("  aur:spotify", out)
        out = self.pakt("search", "fake", "--repo").stdout
        self.assertIn("repo/fake", out)


    def test_fmt_canonical_and_idempotent(self):
        self.root.mkdir(parents=True, exist_ok=True)
        messy = (
            "# my config\n"
            "use {  base   dev  }\n"
            "group base {\n"
            "   base linux   linux-firmware    linux-headers   nano git tmux htop curl wget\n"
            "  # comment inside\n"
            "  jq=1.8.1-2    aur:spotify\n"
            "}\n"
            "group dev { helix rust }\n"
            "services {\n"
            " enable    pipewire.socket\n"
            "}\n"
            "bashrc {\n"
            "  comfy-run() {\n"
            "      echo  \"hi\"   # keep me\n"
            "\n"
            "  }\n"
            "}\n"
        )
        (self.root / "pakt.conf").write_text(messy)
        out1 = self.pakt("fmt", str(self.root / "pakt.conf")).stdout
        self.assertIn("use { base dev }\n", out1)
        self.assertIn("group dev {\n  helix rust\n}\n", out1)
        self.assertIn("  # comment inside\n", out1)
        self.assertIn("  jq=1.8.1-2 aur:spotify\n", out1)
        self.assertIn("  enable pipewire.socket\n", out1)
        self.assertIn('    echo  "hi"   # keep me\n', out1)
        # long line wrapped at 88 cols
        for line in out1.splitlines():
            self.assertLessEqual(len(line), 88, line)
        # idempotent
        (self.root / "pakt.conf").write_text(out1)
        out2 = self.pakt("fmt", str(self.root / "pakt.conf")).stdout
        self.assertEqual(out1, out2)
        # stdin works
        p = subprocess.run([str(PAKT), "--root", str(self.root), "fmt"], env=self.env, text=True, capture_output=True, input=messy)
        self.assertEqual(p.returncode, 0)
        self.assertEqual(p.stdout, out1)
        # invalid config fails
        p = subprocess.run([str(PAKT), "--root", str(self.root), "fmt"], env=self.env, text=True, capture_output=True, input="use { nope }\n")
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("unknown group 'nope'", p.stderr)

    def test_install_rejects_unknown_package(self):
        self.root.mkdir(parents=True, exist_ok=True)
        conf = "use { base }\ngroup base {\n  helix\n}\n"
        (self.root / "pakt.conf").write_text(conf)
        m = load_pakt_module()
        m.ROOT = self.root
        m.CONF = self.root / "pakt.conf"
        m.installed = dict
        m.repo_names = lambda: {"helix"}
        m.aur_rpc = lambda url: {"results": []}
        m.install_candidates = lambda name: []
        err, buf = io.StringIO(), io.StringIO()
        with (
            contextlib.redirect_stderr(err),
            contextlib.redirect_stdout(buf),
            self.assertRaises(SystemExit) as cm,
        ):
            m.cmd_install(["help"])
        self.assertEqual(cm.exception.code, 1)
        self.assertIn("not found in official repos or AUR: help", err.getvalue())
        self.assertEqual((self.root / "pakt.conf").read_text(), conf)

    def test_install_fuzzy_lists_candidates_and_picks(self):
        m = load_pakt_module()
        cands = [
            {
                "source": "repo",
                "label": "extra/floorp-bin",
                "name": "floorp-bin",
                "ver": "12.1-1",
                "meta": "",
                "desc": "browser",
                "installed": False,
            },
            {
                "source": "aur",
                "label": "aur/floorp",
                "name": "floorp",
                "ver": "12.2-1",
                "meta": "+27 0.43",
                "desc": "",
                "installed": False,
            },
        ]
        self.assertEqual(m.pick_candidate(cands, "2")["name"], "floorp")
        self.assertEqual(m.pick_candidate(cands, "floorp-bin")["name"], "floorp-bin")
        self.assertIsNone(m.pick_candidate(cands, ""))
        self.assertIsNone(m.pick_candidate(cands, "9"))
        # non-interactive (tests run without a tty): list + hint, not a silent fail
        m.install_candidates = lambda name: cands
        buf, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
            chosen = m.choose_install_candidate("floorp")
        self.assertIsNone(chosen)
        out = buf.getvalue()
        self.assertIn("[1] extra/floorp-bin 12.1-1", out)
        self.assertIn("[2] aur/floorp 12.2-1 (+27 0.43)", out)
        self.assertIn("pakt add <name>", err.getvalue())

    def test_install_activates_inactive_group(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { dev }\ngroup dev {\n  jq\n}\ngroup base {\n}\n")
        p = self.pakt("add", "--no-apply", "helix")
        self.assertIn("activated group 'base'", p.stdout)
        c = self.conf()
        self.assertIn("use { dev base }", c)
        self.assertIn("  helix\n", c)

    def test_uninstall_not_installed_only_edits_config(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix ghost\n}\n")
        p = self.pakt("remove", "-y", "ghost")
        self.assertIn("not installed: ghost", p.stdout)
        self.assertIn("nothing to uninstall", p.stdout)
        self.assertNotIn("ghost", self.conf())
        self.assertIn("helix", self.conf())
        self.assertNotIn("pacman -Rns", self.calls())

    def test_install_abort_leaves_config_untouched(self):
        self.root.mkdir(parents=True, exist_ok=True)
        conf = "use { base }\ngroup base {\n  helix\n}\n"
        (self.root / "pakt.conf").write_text(conf)
        p = self.pakt("add", "jq")
        self.assertIn("aborted.", p.stdout)
        self.assertNotIn("added to group", p.stdout)
        self.assertEqual(self.conf(), conf)

    def test_install_does_not_duplicate_across_groups(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base dev }\ngroup base {\n  helix\n}\ngroup dev {\n}\n")
        p = self.pakt("add", "--no-apply", "-g", "dev", "helix")
        self.assertIn("already in group 'base': helix", p.stdout)
        self.assertNotIn("added to group", p.stdout)
        self.assertEqual(self.conf().count("helix"), 1)

    def test_add_from_git_url_and_refresh(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\n")
        url = "https://example.test/remote-pkg.git"
        p = self.pakt("add", "-y", url)
        self.assertIn("remote: cloned remote-pkg", p.stdout)
        c = self.conf()
        # the config keeps the URL; pakt resolves it to <root>/remote/<name> itself
        self.assertIn(url, c)
        self.assertIn(f"git clone --depth 1 --quiet {url}", self.calls())
        self.assertIn("remote-pkg 1.0", (self.state / "installed").read_text())
        # second add refreshes the clone instead of re-cloning
        p = self.pakt("add", "-y", url)
        self.assertIn("remote: updated remote-pkg", p.stdout)
        self.assertIn("already in group 'base'", p.stdout)
        self.assertEqual(self.conf().count(url), 1)
        # apply/upgrade refresh remote clones
        self.pakt("apply", "-y")
        self.assertIn("git -C", self.calls())
        self.assertIn("pull --ff-only", self.calls())
        # remove accepts the URL
        self.pakt("remove", "-y", url)
        self.assertIn("pacman -Rns --noconfirm -- remote-pkg", self.calls())
        self.assertNotIn("remote-pkg", self.conf())

    def test_config_git_url_token_builds_and_installs(self):
        self.root.mkdir(parents=True, exist_ok=True)
        url = "https://example.test/my-pkg.git"
        (self.root / "pakt.conf").write_text(f"use {{ base }}\ngroup base {{\n  {url}\n}}\n")
        # status plans it (and clones it), apply builds and installs it
        st = self.pakt("status")
        self.assertIn("my-pkg", st.stdout)
        self.pakt("apply", "-y")
        calls = self.calls()
        self.assertIn(f"git clone --depth 1 --quiet {url}", calls)
        self.assertIn("makepkg -f --noconfirm", calls)
        self.assertIn("pacman -U --noconfirm", calls)
        self.assertIn("my-pkg 1.0", (self.state / "installed").read_text())
        # a second apply reuses the clone instead of cloning it again
        before = self.calls().count(f"git clone --depth 1 --quiet {url}")
        self.pakt("apply", "-y")
        self.assertEqual(self.calls().count(f"git clone --depth 1 --quiet {url}"), before)
        # fmt keeps the URL token as it is
        self.pakt("fmt")
        self.assertIn(url, self.conf())

    def test_git_url_accepts_only_https_or_ssh(self):
        m = load_pakt_module()
        for ok in (
            "https://example.test/a/b.git",
            "ssh://git@example.test/a/b",
            "git@example.test:a/b.git",
        ):
            self.assertTrue(m.looks_like_git_url(ok), ok)
        for bad in ("http://example.test/a/b.git", "git://example.test/a/b"):
            self.assertFalse(m.looks_like_git_url(bad), bad)
        self.root.mkdir(parents=True, exist_ok=True)
        conf = "use { base }\ngroup base {\n  helix\n}\n"
        (self.root / "pakt.conf").write_text(conf)
        p = self.pakt("add", "http://example.test/x/y.git", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(self.conf(), conf)

    def test_add_resolution_order_and_fallbacks(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\n")
        # 1) --path must be a PKGBUILD dir, even for a bare name
        p = self.pakt("add", "--no-apply", "--path", "no-such-dir", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("no PKGBUILD", p.stderr)
        # 2) path-like arg without PKGBUILD
        p = self.pakt("add", "--no-apply", "./nope", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("no PKGBUILD", p.stderr)
        # 3) failed fresh clone is cleaned up, config untouched
        conf = self.conf()
        p = self.pakt("add", "https://example.test/broken/pkg.git", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(self.conf(), conf)
        self.assertFalse((self.root / "remote" / "pkg").exists())
        # 4) fallback: plain dir with PKGBUILD already in remote/ is used as local
        d = self.root / "remote" / "cached"
        d.mkdir(parents=True)
        (d / "PKGBUILD").write_text("pkgname=cached\npkgver=2.0\npkgrel=1\n")
        p = self.pakt("add", "--no-apply", "https://example.test/x/cached.git")
        self.assertIn("not a git checkout", p.stderr)
        self.assertIn("https://example.test/x/cached.git", self.conf())
        # 5) `local:<dir>` token is accepted directly and validated
        p = self.pakt("add", "--no-apply", "local:" + str(d))
        self.assertIn("already in group", p.stdout)
        p = self.pakt("add", "--no-apply", "local:/nope/nope", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("no PKGBUILD", p.stderr)

    def test_docs_command_and_help_topic(self):
        out = self.pakt("docs", "--path").stdout.strip()
        self.assertTrue(out.endswith("docs/pakt-cheatsheet.html"), out)
        self.assertTrue(Path(out).is_file(), out)
        # headless: prints the path instead of spawning a browser
        self.assertEqual(self.pakt("docs").stdout.strip(), out)
        self.assertIn("pakt docs [--path]", self.pakt("help", "docs").stdout)
        self.assertIn("pakt docs [--path]", self.pakt("help", "cheatsheet").stdout)
        self.assertIn("pakt docs [--path]", self.pakt("docs", "--help").stdout)
        p = self.pakt("docs", "--nope", check=False)
        self.assertNotEqual(p.returncode, 0)

    def test_deprecated_install_uninstall_aliases(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\n")
        p = self.pakt("install", "--no-apply", "jq")
        self.assertIn("deprecated", p.stderr)
        self.assertIn("pakt add", p.stderr)
        self.assertIn("  jq\n", self.conf())
        p = self.pakt("uninstall", "--config-only", "jq")
        self.assertIn("deprecated", p.stderr)
        self.assertIn("pakt remove", p.stderr)
        self.assertNotIn("jq", self.conf())

    def test_groups_lists_defined_and_active(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\ngroup dev {\n  jq\n}\n")
        out = self.pakt("groups").stdout
        self.assertIn("* base (1)", out)
        self.assertIn("dev (1)", out)
        self.assertIn("pakt groups — list defined groups", self.pakt("help", "groups").stdout)

    # --- robustness fixes ------------------------------------------------

    def test_external_env_forces_c_locale(self):
        m = load_pakt_module()
        e = m.c_env()
        self.assertEqual(e["LC_ALL"], "C")
        self.assertEqual(e["LANG"], "C")

    def test_bin_token_downloads_and_installs_prebuilt_package(self):
        import hashlib
        import json
        import threading
        from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

        archive = b"fake pkg archive"
        assets = {}

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                body = assets.get(self.path)
                if body is None:
                    self.send_response(404)
                    self.end_headers()
                    return
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *args):
                pass

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        base = f"http://127.0.0.1:{server.server_port}"

        def publish(ver):
            name = f"bin-demo-{ver}-1-x86_64.pkg.tar.zst"
            assets[f"/{name}"] = archive
            manifest = {
                "pkgname": "bin-demo",
                "pkgver": ver,
                "pkgrel": "1",
                "arch": "x86_64",
                "url": f"{base}/{name}",
                "sha256": hashlib.sha256(archive).hexdigest(),
            }
            assets["/bin-demo.json"] = json.dumps(manifest).encode()

        try:
            publish("1.0")
            self.root.mkdir(parents=True, exist_ok=True)
            (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n}\n")
            tok = f"bin:{base}/bin-demo.json"
            p = self.pakt("add", "-y", tok)
            self.assertIn("install (bin):", p.stdout)
            self.assertIn("bin-demo 1.0", p.stdout)
            self.assertIn(tok, self.conf())
            calls = self.calls()
            self.assertIn("pacman -U --noconfirm", calls)
            self.assertNotIn("makepkg", calls)
            self.assertIn("bin-demo 1.0", (self.state / "installed").read_text())
            p = self.pakt("apply", "-y")
            self.assertIn("up to date", p.stdout)
            self.assertEqual(self.calls().count("pacman -U --noconfirm"), 1)
            publish("1.1")
            p = self.pakt("apply", "-y")
            self.assertIn("refresh   bin-demo 1.1", p.stdout)
            self.assertIn("bin: downloading bin-demo 1.1", p.stdout)
            self.assertIn("bin-demo 1.1", (self.state / "installed").read_text())
            self.pakt("remove", "-y", "bin-demo")
            self.assertNotIn("bin-demo", self.conf())
            self.assertIn("pacman -Rns --noconfirm -- bin-demo", self.calls())
        finally:
            server.shutdown()
            server.server_close()

    def test_local_version_literal_only(self):
        m = load_pakt_module()
        d = self.tmp / "lp"
        d.mkdir()
        (d / "PKGBUILD").write_text("pkgname=lp\npkgver=1.2\npkgrel=3\n")
        self.assertEqual(m.local_version(str(d)), "1.2-3")
        (d / "PKGBUILD").write_text("pkgname=lp\npkgver=$(git describe --long)\n")
        self.assertIsNone(m.local_version(str(d)))
        (d / "PKGBUILD").write_text("pkgname=lp\n")
        self.assertIsNone(m.local_version(str(d)))

    def test_aur_cycle_and_upgrade_plan(self):
        m = load_pakt_module()
        with self.assertRaises(RuntimeError):
            m.install_aur("a", _visiting={"a"})
        cfg, errors, _ = m.parse_config("use { base }\ngroup base {\n  aur:spotify floorp-bin helix\n}\n")
        self.assertEqual(errors, [])
        m.aur_versions = lambda names: {"spotify": "1.2.0-1", "floorp-bin": "2.0-1"}
        ups = m.aur_upgrade_plan(
            cfg,
            {"spotify": "1.1.0-1", "floorp-bin": "10.0-1", "helix": "1-1"},
            {"helix"},
        )
        self.assertEqual(ups, [("spotify", "1.1.0-1", "1.2.0-1")])

    def test_parse_size_and_single_line_group_trailing(self):
        m = load_pakt_module()
        self.assertEqual(m.parse_size("105.91 MiB"), int(105.91 * 1024 * 1024))
        self.assertEqual(m.parse_size("512 B"), 512)
        _, errors, _ = m.parse_config("use { base }\ngroup base { a } b\n")
        self.assertTrue(any("trailing tokens" in msg for _, msg in errors), errors)

    def test_search_aur_failure_is_reported(self):
        m = load_pakt_module()
        m.aur_rpc = lambda url: None
        m.installed = dict
        buf, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(err):
            m.cmd_search(["--aur", "floorp"])
        self.assertIn("AUR search failed", err.getvalue())
        self.assertNotIn("no matches", buf.getvalue())

    def test_pin_rejects_bad_version(self):
        self.root.mkdir(parents=True, exist_ok=True)
        conf = "use { base }\ngroup base {\n  jq\n}\n"
        (self.root / "pakt.conf").write_text(conf)
        p = self.pakt("pin", "jq=1.8 1-2", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(self.conf(), conf)

    def test_fmt_keeps_use_comment_and_alias_hash(self):
        m = load_pakt_module()
        src = (
            "use { base }  # active\n"
            "group base {\n"
            "  helix\n"
            "}\n"
            "aliases {\n"
            "  c=echo '#hi'\n"
            "}\n"
        )
        text, errors = m.format_config(src)
        self.assertEqual(errors, [])
        self.assertIn("# active", text)
        self.assertIn("c=echo '#hi'", text)
        cfg, errors, _ = m.parse_config(text)
        self.assertEqual(errors, [])
        self.assertEqual(dict(cfg.aliases)["c"], "echo '#hi'")

    def test_edit_restores_config_on_invalid_edit(self):
        self.root.mkdir(parents=True, exist_ok=True)
        conf = "use { base }\ngroup base {\n  helix\n}\n"
        (self.root / "pakt.conf").write_text(conf)
        ed = self.tmp / "ed.sh"
        ed.write_text('#!/bin/sh\nprintf "use { nope }\\n" > "$1"\n')
        ed.chmod(0o755)
        env = {**self.env, "EDITOR": str(ed)}
        p = subprocess.run(
            [str(PAKT), "--root", str(self.root), "edit"],
            env=env,
            text=True,
            capture_output=True,
        )
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(self.conf(), conf)
        self.assertFalse((self.root / "pakt.conf.bak").exists())

    def test_uninstall_normalizes_aur_and_pin_specs(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text(
            "use { base }\ngroup base {\n  aur:spotify helix\n}\n"
        )
        (self.state / "installed").write_text("spotify 1.0-1\nhelix 1.0-1\n")
        (self.state / "explicit").write_text("spotify\nhelix\n")
        p = self.pakt("remove", "-y", "aur:spotify")
        self.assertIn("pacman -Rns --noconfirm -- spotify", self.calls())
        self.assertNotIn("spotify", self.conf())
        self.assertIn("helix", self.conf())
        # dry-run + --config-only must not edit config
        p = self.pakt("remove", "-n", "--config-only", "helix")
        self.assertIn("config: remove helix", p.stdout)
        self.assertIn("helix", self.conf())

    def test_list_size_column_and_no_header(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix jq\n}\n")
        (self.state / "installed").write_text("helix 1.0-1\njq 1.8-1\n")
        out = self.pakt("list").stdout
        self.assertIn("SIZE", out)
        self.assertIn("1.0 MiB", out)
        out = self.pakt("list", "--no-header").stdout
        self.assertNotIn("NAME", out)
        self.assertIn("helix", out)
        p = self.pakt("list", "--limit", "0", check=False)
        self.assertNotEqual(p.returncode, 0)

    def test_rollback_drops_state_prev(self):
        self.root.mkdir(parents=True, exist_ok=True)
        (self.root / "pakt.conf").write_text("use { base }\ngroup base {\n  helix\n}\n")
        self.pakt("apply", "-y")
        self.assertTrue((self.root / "state.prev").exists())
        self.pakt("rollback", "-y")
        self.assertFalse((self.root / "state.prev").exists())
        self.assertTrue((self.root / "state").exists())
        self.assertNotIn("helix", (self.root / "state").read_text())

    def test_repo_plan_info_parses_pacman_si(self):
        m = load_pakt_module()
        sample = (
            "Repository      : extra\n"
            "Name            : cmake\n"
            "Version         : 4.5.2-1\n"
            "Download Size   : 15.50 MiB\n"
            "Installed Size  : 105.91 MiB\n"
            "\n"
        )
        m.capture = lambda cmd: types.SimpleNamespace(stdout=sample, returncode=0)
        info = m.repo_plan_info(["cmake"])
        self.assertEqual(info["cmake"]["repo"], "extra")
        self.assertEqual(info["cmake"]["version"], "4.5.2-1")
        self.assertEqual(info["cmake"]["installed"], int(105.91 * 1024 * 1024))
        buf = io.StringIO()
        plan = m.Plan()
        plan.repo = ["cmake"]
        with contextlib.redirect_stdout(buf):
            m.print_plan(plan, info)
        out = buf.getvalue()
        self.assertIn("extra/cmake 4.5.2-1", out)
        self.assertIn("installed 105.9 MiB", out)

    def test_search_output_parsing_and_formatting(self):
        m = load_pakt_module()
        raw = "core/bash 5.2-1 [installed]\n    The GNU Bourne Again shell\n\nextra/foo 1.0-2\n    Foo tool\n    continued\n"
        items = m.parse_repo_search(raw)
        self.assertEqual([i["name"] for i in items], ["bash", "foo"])
        self.assertTrue(items[0]["installed"])
        self.assertEqual(items[1]["desc"], "Foo tool continued")
        self.assertEqual(items[1]["repo"], "extra")

        m.installed = lambda: {"floorp-bin": "12.21.6-1"}
        res = [
            {
                "Name": "floorp-extra",
                "Version": "1-1",
                "NumVotes": 1,
                "Popularity": 0.1,
                "Description": "wide " * 40,
            },
            {
                "Name": "floorp",
                "Version": "12.21.6-1",
                "NumVotes": 27,
                "Popularity": 0.43,
                "Description": "browser",
                "OutOfDate": 1700000000,
            },
            {
                "Name": "floorp-bin",
                "Version": "12.21.6-1",
                "NumVotes": 70,
                "Popularity": 0.5,
                "Description": "browser",
            },
        ]
        old_cols = os.environ.get("COLUMNS")
        os.environ["COLUMNS"] = "60"
        try:
            buf = io.StringIO()
            with contextlib.redirect_stdout(buf):
                m.print_aur(res, ["floorp"])
        finally:
            if old_cols is None:
                os.environ.pop("COLUMNS", None)
            else:
                os.environ["COLUMNS"] = old_cols
        out = buf.getvalue()
        lines = out.splitlines()
        heads = [ln for ln in lines if ln.startswith("aur/")]
        names = [h.split()[0] for h in heads]
        self.assertEqual(names[0], "aur/floorp")
        self.assertIn("aur/floorp-bin", names)
        self.assertIn("[installed]", out)
        self.assertIn("[out-of-date]", out)
        for ln in lines:
            self.assertLessEqual(len(ln), 60, ln)

    def test_completions_help_version(self):
        self.assertIn("complete -F _pakt pakt", self.pakt("completions", "bash").stdout)
        self.assertIn("pakt 0.2.0", self.pakt("version").stdout)
        p = self.pakt("nosuchcommand", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("unknown command", p.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
