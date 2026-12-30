"""Declarative command/flag metadata shared by parser, help, and completion."""

USAGE = {
    "apply": "pakt apply [-n|--dry-run] [-y|--yes] [--prune] [--rebuild-local]",
    "upgrade": "pakt upgrade [-n|--dry-run] [-y|--yes] [--check]",
    "add": "pakt add [-g GROUP] [-y|--yes] [--no-apply] [--path DIR] [--rebuild-local] <pkg|dir|git-url>...",
    "remove": "pakt remove [-n|--dry-run] [-y|--yes] [--config-only] <pkg|dir>...",
    "status": "pakt status",
    "doctor": "pakt doctor",
    "clean": "pakt clean [-n|--dry-run] [-y|--yes] [--all] [--orphans]",
    "why": "pakt why <pkg>...",
    "list": "pakt list [--all] [--sort KEY] [--limit N] [--filter Q]",
    "use": "pakt use <group>...",
    "groups": "pakt groups",
    "search": "pakt search [--aur|--repo] <term>...",
    "pin": "pakt pin [--apply] [-y|--yes] <pkg>=<pkgver>-<pkgrel>...",
    "unpin": "pakt unpin <pkg>...",
    "rollback": "pakt rollback [-y|--yes]",
    "export": "pakt export [--force|--stdout]",
    "init": "pakt init",
    "edit": "pakt edit [-y|--yes]",
    "completions": "pakt completions bash",
    "docs": "pakt docs [--path]",
    "fmt": "pakt fmt [FILE]",
    "version": "pakt version",
}

COMMANDS = {
    "apply": {
        "usage": USAGE["apply"],
        "positional": False,
        "unknown": "unknown option for apply: {a}",
        "options": [
            {"dest": "dry", "type": "bool", "names": ("-n", "--dry-run")},
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
            {"dest": "prune", "type": "bool", "names": ("--prune",)},
            {"dest": "rebuild_local", "type": "bool", "names": ("--rebuild-local",)},
        ],
    },
    "upgrade": {
        "usage": USAGE["upgrade"],
        "positional": False,
        "unknown": "unknown option for upgrade: {a}",
        "options": [
            {"dest": "dry", "type": "bool", "names": ("-n", "--dry-run")},
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
            {"dest": "check", "type": "bool", "names": ("--check",)},
        ],
    },
    "add": {
        "usage": USAGE["add"],
        "positional": True,
        "unknown": "unknown option for add: {a}",
        "options": [
            {
                "dest": "group",
                "type": "value",
                "names": ("-g", "--group"),
                "default": "base",
                "missing": "--group needs a value",
            },
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
            {"dest": "no_apply", "type": "bool", "names": ("--no-apply",)},
            {"dest": "rebuild_local", "type": "bool", "names": ("--rebuild-local",)},
            {
                "dest": "paths",
                "type": "list",
                "names": ("--path",),
                "missing": "--path needs a value",
            },
        ],
    },
    "remove": {
        "usage": USAGE["remove"],
        "positional": True,
        "unknown": "unknown option for remove: {a}",
        "options": [
            {"dest": "dry", "type": "bool", "names": ("-n", "--dry-run")},
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
            {"dest": "config_only", "type": "bool", "names": ("--config-only",)},
        ],
    },
    "pin": {
        "usage": USAGE["pin"],
        "positional": True,
        "unknown": "unknown option for pin: {a}",
        "options": [
            {"dest": "apply", "type": "bool", "names": ("--apply",)},
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
        ],
    },
    "export": {
        "usage": USAGE["export"],
        "positional": False,
        "unknown": "unknown option for export: {a}",
        "options": [
            {"dest": "force", "type": "bool", "names": ("--force",)},
            {"dest": "stdout", "type": "bool", "names": ("--stdout",)},
        ],
    },
    "edit": {
        "usage": USAGE["edit"],
        "positional": False,
        "unknown": "unknown option for edit: {a}",
        "options": [
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
        ],
    },
    "list": {
        "usage": USAGE["list"],
        "positional": False,
        "unknown": "unknown option for list: {a}",
        "options": [
            {"dest": "all", "type": "bool", "names": ("-a", "--all")},
            {
                "dest": "sort",
                "type": "value",
                "names": ("-s", "--sort"),
                "default": "name",
                "missing": "--sort needs a value",
            },
            {
                "dest": "limit",
                "type": "int",
                "names": ("-n", "--limit"),
                "default": 0,
                "min": 1,
                "missing": "--limit needs a value",
                "bad": "--limit needs a number",
                "range": "--limit must be positive",
            },
            {
                "dest": "filter",
                "type": "value",
                "names": ("-f", "--filter"),
                "default": None,
                "missing": "--filter needs a value",
            },
            {"dest": "no_header", "type": "bool", "names": ("-q", "--no-header")},
        ],
    },
    "search": {
        "usage": USAGE["search"],
        "positional": True,
        "unknown": "unknown option for search: {a}",
        "options": [
            {
                "dest": "mode",
                "type": "set",
                "names": ("--aur", "--repo"),
                "values": {"--aur": "aur", "--repo": "repo"},
                "default": "both",
            },
        ],
    },
    "clean": {
        "usage": USAGE["clean"],
        "positional": False,
        "unknown": "unknown option for clean: {a}",
        "options": [
            {"dest": "dry", "type": "bool", "names": ("-n", "--dry-run")},
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
            {"dest": "all", "type": "bool", "names": ("--all",)},
            {"dest": "orphans", "type": "bool", "names": ("--orphans",)},
        ],
    },
    "rollback": {
        "usage": USAGE["rollback"],
        "positional": False,
        "unknown": "unknown option for rollback: {a}",
        "options": [
            {"dest": "yes", "type": "bool", "names": ("-y", "--yes")},
        ],
    },
    "docs": {
        "usage": USAGE["docs"],
        "positional": False,
        "unknown": "unknown option for docs: {a}",
        "options": [
            {"dest": "path", "type": "bool", "names": ("-p", "--path")},
        ],
    },
}

SUBHELP = {
    "apply": USAGE["apply"],
    "upgrade": USAGE["upgrade"],
    "add": (
        USAGE["add"]
        + "\n  exact name installs directly; otherwise matching repo/AUR packages are listed to pick from"
        + "\n  a git URL (https:// or ssh/git@) is cloned (default branch, depth 1) to"
        + "\n  <root>/remote/<name> and recorded as local:<path>"
    ),
    "remove": USAGE["remove"],
    "install": (
        "pakt install is a deprecated alias of 'pakt add'\n"
        + USAGE["add"]
    ),
    "uninstall": (
        "pakt uninstall is a deprecated alias of 'pakt remove'\n"
        + USAGE["remove"]
    ),
    "status": "pakt status — show what apply would do (read-only)",
    "doctor": "pakt doctor — validate config and check required tools",
    "clean": USAGE["clean"],
    "why": USAGE["why"],
    "list": USAGE["list"],
    "use": "pakt use <group>... — rewrite the 'use { ... }' line",
    "groups": "pakt groups — list defined groups (active marked) with package counts",
    "search": USAGE["search"],
    "pin": USAGE["pin"],
    "unpin": USAGE["unpin"],
    "rollback": USAGE["rollback"],
    "export": USAGE["export"],
    "init": "pakt init — write a starter pakt.conf",
    "edit": USAGE["edit"],
    "completions": USAGE["completions"],
    "docs": (
        "pakt docs [--path] — open the HTML cheatsheet in $BROWSER / xdg-open "
        "(prints the path when headless)"
    ),
    "fmt": "pakt fmt [FILE] — canonicalize pakt.conf (comments and order preserved)",
    "version": USAGE["version"],
}

COMMAND_ORDER = (
    "apply", "upgrade", "add", "remove", "install", "uninstall", "status",
    "doctor", "clean", "why", "list", "use", "groups", "search", "pin", "unpin",
    "rollback", "export", "init", "edit", "completions", "docs", "fmt",
    "help", "version",
)
