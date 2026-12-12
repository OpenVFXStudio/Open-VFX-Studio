"""A fingerprint of the global Python state agent code can change (Open-VFX-Studio-dev plans/2026-12-11-model-engine-fresh-engine.md,
Decision 1). The engine takes one before each pipeline and compares after it: a pipeline that patched a torch function
or flipped a global torch flag answers `changed: true`, and the core starts a fresh engine once it is idle.

The engine imports the watched modules that are installed before it takes the baseline (`import_watched`, also run by
`warm`), so the baseline always has them and a pipeline's own import of one (diffusers' model classes import
transformers) is nothing new. What it reads, of the modules imported when it is taken (a module imported later is not
compared):
- every public callable attribute of `torch`, `torch.nn.functional`, `diffusers` and `transformers` (their own
  attributes only, so diffusers' and transformers' lazy modules import nothing), and of the class `torch.Tensor` (with
  what it inherits: a method set on Tensor over its base's counts);
- torch's default dtype, `backends.cuda.matmul.allow_tf32`, `backends.cudnn.{allow_tf32, benchmark, deterministic}`
  and `are_deterministic_algorithms_enabled()`.

A name that is new afterwards is fine (a pipeline importing a diffusers class sets it on the lazy module); a name gone
or bound to another object (the module object itself may be replaced; its names are what count), or a flag with
another value, is a change. Taking it costs about a millisecond with torch, diffusers and transformers imported;
`import_watched` costs their import once per engine (seconds; most pipelines pay it anyway through a family).
"""

from __future__ import annotations

import importlib
import importlib.util
import sys
from dataclasses import dataclass, field
from typing import Any

MODULES = ("torch", "torch.nn.functional", "diffusers", "transformers")


@dataclass
class Fingerprint:
    ids: dict = field(default_factory=dict)  # (where, name) → id() of the object, or a flag's value
    modules: tuple = ()  # the modules it read (by name)
    held: list = field(default_factory=list)  # the objects behind `ids`, kept alive so no id is reused meanwhile


def import_watched() -> None:
    """Imports each of MODULES that is installed and not imported yet. One that fails to import is left out (logged)."""
    for name in MODULES:
        if sys.modules.get(name) is not None:
            continue
        try:
            if importlib.util.find_spec(name) is None:
                continue
            importlib.import_module(name)
        except Exception as e:  # noqa: BLE001 - not installed, or broken: not watched then
            try:
                sys.stderr.write(f"could not import {name} before the fingerprint: {e}\n")
            except (OSError, ValueError):
                pass


def fingerprint(modules: tuple | None = None) -> Fingerprint:
    """The fingerprint of the modules in `modules` that are imported now (all of MODULES when None)."""
    names = tuple(m for m in (MODULES if modules is None else modules) if sys.modules.get(m) is not None)
    fp = Fingerprint(modules=names)
    for name in names:
        # Not the module object itself: transformers' lazy module puts a new one of itself in sys.modules when a
        # diffusers model class imports it. What it holds is compared instead.
        _read(fp, name, _own(sys.modules[name]))
    torch = sys.modules.get("torch") if "torch" in names else None
    if torch is not None:
        tensor = getattr(torch, "Tensor", None)
        if isinstance(tensor, type):
            fp.ids[("torch.Tensor", "")] = id(tensor)
            fp.held.append(tensor)
            _read(fp, "torch.Tensor", _class(tensor))
        for flag, value in _flags(torch).items():
            fp.ids[("flag", flag)] = value
    return fp


def changed(before: Fingerprint) -> bool:
    """Whether anything `before` read differs now (names and modules new since are not compared)."""
    after = fingerprint(before.modules)
    return any(_now(after, key) != value for key, value in before.ids.items())


_GONE = object()


def _now(after: Fingerprint, key: tuple) -> Any:
    """What `key` is now. A name not among a module's own attributes is asked for (a lazy module made anew has not
    cached it yet, and gives the same object back); one it cannot give is gone."""
    if key in after.ids:
        return after.ids[key]
    where, name = key
    module = sys.modules.get(where) if where in MODULES else None
    if module is None:
        return _GONE
    try:
        value = getattr(module, name)
    except Exception:  # noqa: BLE001 - gone (or its import fails now): a change
        return _GONE
    after.held.append(value)
    return id(value)


def _own(module: Any) -> dict:
    try:
        return dict(vars(module))
    except TypeError:
        return {}


def _class(cls: type) -> dict:
    """The class's public attributes as stored (walking its MRO): a classmethod is the same object each time."""
    found: dict = {}
    for klass in reversed(cls.__mro__):
        found.update(getattr(klass, "__dict__", {}))
    return found


def _read(fp: Fingerprint, where: str, attrs: dict) -> None:
    for name, value in attrs.items():
        if not isinstance(name, str) or name.startswith("_"):
            continue
        if callable(value) or isinstance(value, (classmethod, staticmethod, property)):
            fp.ids[(where, name)] = id(value)
            fp.held.append(value)


def _flags(torch: Any) -> dict:
    """torch's global flags; one torch does not have (a stand-in, an old build) is left out."""
    reads = {
        "default_dtype": lambda: str(torch.get_default_dtype()),
        "matmul.allow_tf32": lambda: bool(torch.backends.cuda.matmul.allow_tf32),
        "cudnn.allow_tf32": lambda: bool(torch.backends.cudnn.allow_tf32),
        "cudnn.benchmark": lambda: bool(torch.backends.cudnn.benchmark),
        "cudnn.deterministic": lambda: bool(torch.backends.cudnn.deterministic),
        "deterministic_algorithms": lambda: bool(torch.are_deterministic_algorithms_enabled()),
    }
    flags: dict = {}
    for flag, read in reads.items():
        try:
            flags[flag] = read()
        except Exception:  # noqa: BLE001 - not there: not compared
            continue
    return flags
