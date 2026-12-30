"""Command dispatch, top-level help, and error handling."""

from pathlib import Path
import sys

from . import core as _core
from . import specs
from .commands import config_cmds
from .commands import install as install_cmds
from .commands import manage
from .commands import query
from .config import ConfigError


def build_help():
    u = specs.USAGE
    return f"""\
pakt — declarative package sets for Arch (pacman stays authoritative)

usage: pakt [--root DIR] <command> [options]

  {u['apply']}
                                      install missing + build missing AUR/local
  {u['upgrade']}
                                      pacman -Syu (pins held) + AUR/local + reconcile
  {u['add']}
                                      add to config and install only named item(s);
                                      a name with no exact match lists repo/AUR hits to pick from
  {u['remove']}
                                      remove from config and uninstall (pacman -Rns)
  (install / uninstall are deprecated aliases of add / remove)
  {u['status']}                              show what apply would do (read-only)
  {u['doctor']}                              validate config and check required tools
  {u['clean']}
                                      remove build dirs, caches, old archives
  {u['why']}                        declaration, install reason, deps
  {u['list']}
                                      declared packages, version, group, source
  {u['use']}                      set the active groups in the 'use' line
  {u['groups']}                              list defined groups (active marked, package counts)
  {u['search']}     search repos and AUR
  {u['pin']}
  {u['unpin']}                      drop version pins (back to latest)
  {u['rollback']}                 undo last apply/install
  {u['export']}           write pakt.conf from current explicit packages
  pakt init                                write a starter pakt.conf
  {u['edit']}                     edit pakt.conf in $EDITOR, validate, offer apply
  {u['completions']}                    print bash completion script
  {u['docs']}                       open the HTML cheatsheet (prints path if headless)
  {u['fmt']}                          canonicalize pakt.conf (stdin or FILE → stdout)
  pakt help <command> | version

Root defaults to ~/.pakt (override with --root or PAKT_ROOT).
Config: <root>/pakt.conf — use {{ ... }}, group NAME {{ ... }}, # comments, no quotes.
User-only extras: services {{ enable unit ... }}, aliases {{ ll=ls -l }}, bashrc {{ ... }}."""


HELP = build_help()
SUBHELP = specs.SUBHELP


def main(argv):
    args = list(argv)
    while args and args[0] == "--root":
        if len(args) < 2:
            _core.die("--root needs a directory")
        _core.ROOT = Path(args[1])
        args = args[2:]
    _core.CONF = _core.ROOT / "pakt.conf"
    _core.STATE = _core.ROOT / "state"
    _core.STATE_PREV = _core.ROOT / "state.prev"
    _core.STORE = _core.ROOT / "store"
    _core.BUILD = _core.ROOT / "build"
    _core.SHELL_SH = _core.ROOT / "pakt.bashrc"

    cmd = args[0] if args else "help"
    rest = args[1:]
    if cmd in SUBHELP and rest and rest[0] in ("-h", "--help"):
        print(SUBHELP[cmd])
        return
    dispatch = {
        "apply": manage.cmd_apply,
        "upgrade": manage.cmd_upgrade,
        "add": install_cmds.cmd_install,
        "remove": install_cmds.cmd_uninstall,
        "install": install_cmds.cmd_install_alias,
        "uninstall": install_cmds.cmd_uninstall_alias,
        "status": manage.cmd_status,
        "doctor": manage.cmd_doctor,
        "clean": manage.cmd_clean,
        "why": query.cmd_why,
        "list": query.cmd_list,
        "use": config_cmds.cmd_use,
        "groups": config_cmds.cmd_groups,
        "fmt": config_cmds.cmd_fmt,
        "docs": config_cmds.cmd_docs,
        "search": query.cmd_search,
        "pin": config_cmds.cmd_pin,
        "unpin": config_cmds.cmd_unpin,
        "rollback": manage.cmd_rollback,
        "export": config_cmds.cmd_export,
        "init": manage.cmd_init,
        "edit": config_cmds.cmd_edit,
        "completions": config_cmds.cmd_completions,
    }
    if cmd in dispatch:
        try:
            dispatch[cmd](rest)
        except (RuntimeError, OSError, ConfigError) as e:
            _core.die(str(e))
        except KeyboardInterrupt:
            sys.exit(130)
        return
    if cmd == "help":
        if rest and rest[0] == "cheatsheet":
            print(SUBHELP["docs"])
        elif rest and rest[0] in SUBHELP:
            print(SUBHELP[rest[0]])
        else:
            print(HELP)
        return
    if cmd in ("version", "--version"):
        print(f"pakt {_core.PAKT_VERSION}")
        return
    if cmd in ("-h", "--help"):
        print(HELP)
        return
    _core.die(f"unknown command '{cmd}' (try 'pakt help')")
