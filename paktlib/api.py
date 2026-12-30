"""Import compatibility facade for tests and the executable shim."""

import types

from . import args
from . import binpkg
from . import cli
from . import config
from . import core
from . import formatting
from . import packages
from . import plan
from . import remotes
from . import shell
from . import specs
from . import state
from . import tokens
from . import ui
from .commands import config_cmds
from .commands import install
from .commands import manage
from .commands import query

_MODULES = (
    core,
    tokens,
    binpkg,
    config,
    formatting,
    shell,
    remotes,
    state,
    plan,
    packages,
    ui,
    args,
    specs,
    cli,
    manage,
    config_cmds,
    install,
    query,
)


class PaktModule(types.ModuleType):
    def __getattr__(self, name):
        for mod in _MODULES:
            if name in vars(mod):
                return vars(mod)[name]
        raise AttributeError(name)

    def __setattr__(self, name, value):
        for mod in _MODULES:
            if name in vars(mod):
                setattr(mod, name, value)
                return
        super().__setattr__(name, value)
