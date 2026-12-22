"""Whether a pipeline's code can import what it imports, asked before its job waits in the queue (`imports` command).

{"code", "envs"?: {model name: its own environment's folder}, "ask"?: [module, ...]} →
{"missing": [{"module", "line", "models"?: [names]}], "there": [the modules of `ask` that are here]}, or
{"syntax": {"line", "message"}} when the code is not Python.

Runs in the engine's own Python with the engine's own path, so what is found here is found in the run. Only imports that
certainly fail the run count: at the top of the code and in functions its code names (`pipeline` always), but not under
an `if`, not in a `try` that catches ImportError, and none at all when the code changes where Python looks (sys.path,
importlib). Everything else is left to the run, whose error names the line. Nothing of the code runs and nothing is
imported.
"""

from __future__ import annotations

import ast
import importlib.util
import sys
from pathlib import Path

CATCH = {"ImportError", "ModuleNotFoundError", "Exception", "BaseException"}


def check(job: dict) -> dict:
    source = str(job.get("code") or "")
    try:
        tree = ast.parse(source, "pipeline.py")
        compile(source, "pipeline.py", "exec", dont_inherit=True)  # what parsing alone lets pass (return outside)
    except SyntaxError as e:
        return {"syntax": {"line": e.lineno, "message": e.msg}}
    except ValueError as e:  # a null byte
        return {"syntax": {"line": None, "message": str(e)}}
    missing = []
    if not _moves_the_path(tree):
        for module, line in _imports(tree):
            if _there(module) or any(m["module"] == module for m in missing):
                continue
            one: dict = {"module": module, "line": line}
            models = [name for name, env in (job.get("envs") or {}).items() if _in_env(Path(env), module)]
            if models:
                one["models"] = models
            missing.append(one)
    return {"missing": missing, "there": [m for m in job.get("ask") or [] if _there(m)]}


def _imports(tree: ast.Module) -> list[tuple[str, int]]:
    """The top-level names the code imports for certain, each with its line."""
    named = {n.id for n in ast.walk(tree) if isinstance(n, ast.Name)} | {"pipeline"}
    named |= {n.attr for n in ast.walk(tree) if isinstance(n, ast.Attribute)}
    out: list[tuple[str, int]] = []

    def walk(body: list) -> None:
        for node in body:
            if isinstance(node, ast.Import):
                out.extend((a.name.split(".")[0], node.lineno) for a in node.names)
            elif isinstance(node, ast.ImportFrom):
                if node.module and not node.level:
                    out.append((node.module.split(".")[0], node.lineno))
            elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
                if node.name in named or (node.name.startswith("__") and node.name.endswith("__")):
                    walk(node.body)
            elif isinstance(node, (ast.Try, ast.TryStar)):
                if not any(_catches(h) for h in node.handlers):
                    walk(node.body)
                walk(node.finalbody)
            elif isinstance(node, (ast.With, ast.AsyncWith)):
                walk(node.body)

    walk(tree.body)
    return out


def _catches(handler: ast.ExceptHandler) -> bool:
    if handler.type is None:
        return True
    names = handler.type.elts if isinstance(handler.type, ast.Tuple) else [handler.type]
    return any(isinstance(n, ast.Name) and n.id in CATCH for n in names)


def _moves_the_path(tree: ast.Module) -> bool:
    for n in ast.walk(tree):
        if isinstance(n, ast.Attribute) and n.attr in ("path", "meta_path", "modules", "path_hooks"):
            if isinstance(n.value, ast.Name) and n.value.id == "sys":
                return True
        if isinstance(n, ast.ImportFrom) and n.module == "sys":
            return True
        if isinstance(n, (ast.Import, ast.ImportFrom)):
            names = [getattr(n, "module", None) or "", *(a.name for a in n.names)]
            if any(x.split(".")[0] in ("importlib", "site") for x in names):
                return True
    return False


def _there(module: str) -> bool:
    if module in sys.modules or module in sys.stdlib_module_names:
        return True
    try:
        return importlib.util.find_spec(module) is not None
    except (ImportError, ValueError):
        return False


def _in_env(env: Path, module: str) -> bool:
    return any(
        (site / module).is_dir() or any(site.glob(f"{module}.*"))
        for site in (env / "Lib" / "site-packages", *env.glob("lib/python*/site-packages"))
        if site.is_dir()
    )
