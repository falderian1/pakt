"""Small declarative option parser used by command handlers."""

from . import core as _core
from . import specs


def parse_args(command, args):
    """Parse ``args`` according to ``specs.COMMANDS``.

    Returns ``(opts, positionals)`` or ``(None, None)`` after printing help.
    """
    spec = specs.COMMANDS[command]
    opts = {}
    by_name = {}
    for opt in spec.get("options", ()):
        kind = opt["type"]
        if kind == "bool":
            opts[opt["dest"]] = False
        elif kind == "list":
            opts[opt["dest"]] = []
        else:
            opts[opt["dest"]] = opt.get("default")
        for name in opt["names"]:
            by_name[name] = opt

    positionals = []
    i = 0
    while i < len(args):
        arg = args[i]
        if arg in ("-h", "--help"):
            print(specs.SUBHELP.get(command, spec["usage"]))
            return None, None
        opt = by_name.get(arg)
        if opt is None:
            if arg.startswith("-") or not spec.get("positional"):
                _core.die(spec.get("unknown", "unknown option for " + command + ": {a}").format(a=arg))
            positionals.append(arg)
            i += 1
            continue

        kind = opt["type"]
        if kind == "bool":
            opts[opt["dest"]] = True
        elif kind == "set":
            opts[opt["dest"]] = opt["values"][arg]
        else:
            i += 1
            if i >= len(args):
                _core.die(opt.get("missing", opt["names"][-1] + " needs a value"))
            value = args[i]
            if kind == "list":
                opts[opt["dest"]].append(value)
            elif kind == "int":
                try:
                    number = int(value)
                except ValueError:
                    _core.die(opt.get("bad", opt["names"][-1] + " needs a number"))
                if number < opt.get("min", number):
                    _core.die(opt.get("range", opt["names"][-1] + " is out of range"))
                opts[opt["dest"]] = number
            else:
                opts[opt["dest"]] = value
        i += 1
    return opts, positionals
