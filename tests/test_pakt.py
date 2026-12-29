#!/usr/bin/env python3
"""Tests for pakt (python). Mock pacman/makepkg/systemctl on PATH; no system changes."""

import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
PAKT = HERE / "pakt"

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
    n=${2:-}
    grep "^$n " "$S/installed" >/dev/null || exit 1
    echo "Name            : $n"
    echo "Installed Size  : 1.00 MiB"
    echo "Install Reason  : Explicitly installed"
    echo "Required By     : None"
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
      ver=$(echo "$b" | sed -E 's/^.*-([0-9][^-]*)-[^-]+-[^-]+\.pkg\.tar\..*$/\1/')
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
touch "$name-1.0-1-x86_64.pkg.tar.zst"
echo "makepkg $*"
"""

MOCK_GIT = r"""#!/usr/bin/env bash
# git clone --depth 1 --quiet URL DIR
echo "git $*" >>"$MOCK_STATE/calls"
dir="${!#}"
mkdir -p "$dir"
name=$(basename "$dir")
cat >"$dir/.SRCINFO" <<EOF
pkgbase = $name
	pkgver = 1.0
	pkgrel = 1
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
        self.pakt("install", "--no-apply", "helix", "btop")
        c = self.conf()
        self.assertIn("  helix\n", c)
        self.assertIn("  btop\n", c)
        self.pakt("install", "--no-apply", "-g", "kde", "dolphin")
        c = self.conf()
        self.assertIn("group kde {", c)
        self.assertIn("dolphin", c)
        self.pakt("use", "base", "kde")
        self.assertIn("use { base kde }", self.conf())
        self.pakt("uninstall", "--config-only", "btop")
        c = self.conf()
        self.assertNotIn("  btop\n", c)
        self.assertIn("  helix\n", c)
        self.assertNotEqual(
            subprocess.run(
                [str(PAKT), "--root", str(self.root), "uninstall", "--config-only", "nope"],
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
        import importlib.machinery, importlib.util, io, contextlib, types

        spec = importlib.util.spec_from_loader("paktmod", importlib.machinery.SourceFileLoader("paktmod", str(PAKT)))
        m = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(m)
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
        self.pakt("install", "--no-apply", "-g", "base", "b")
        self.pakt("uninstall", "--config-only", "a")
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
        self.pakt("install", "--no-apply", "-g", "base", "jq")
        self.pakt("pin", "jq=1.8.1-2")
        self.assertIn("\n  jq=1.8.1-2\n", self.conf())
        self.pakt("unpin", "jq")
        self.assertNotIn("\n  jq=1.8.1-2\n", self.conf())
        self.assertIn("  jq\n", self.conf())
        # aur: prefix survives
        self.pakt("install", "--no-apply", "-g", "base", "aur:spotify")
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
        self.pakt("install", "-y", str(pkg))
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

    def test_completions_help_version(self):
        self.assertIn("complete -F _pakt pakt", self.pakt("completions", "bash").stdout)
        self.assertIn("pakt 0.2.0", self.pakt("version").stdout)
        p = self.pakt("nosuchcommand", check=False)
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("unknown command", p.stderr)


if __name__ == "__main__":
    unittest.main(verbosity=2)
