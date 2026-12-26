"""Take the part of a maker's Python package that a connection needs and write it as one file.

    python scripts/adapter-bundle.py plan.json out.py

A connection of the collection is one `adapter.py`: people's PCs fetch it from there, signed, and never from the maker's
repository. This reads the maker's package from a folder (it never runs it), starts at the names the connection uses, and
writes only the definitions these reach, as the maker wrote them, grouped by the file they came from.

plan.json:
  root     folder that holds the package (a working copy: what is changed in the maker's code is changed there first)
  start    ["pkg.module:Name", ...] what the connection uses
  own      file with our own code; {code} in it is where the maker's part goes
  swap     {"pkg.module:Name": "source"} write this in place of the maker's definition
  drop     ["pkg.module:Name", "pkg.module:Class.method", ...] leave out
  keep     ["method", ...] methods kept though nothing names them
"""
import ast
import builtins
import json
import re
import sys
from pathlib import Path

# Called by Python, PyTorch or pydantic without their name standing in the code.
CALLED = {"forward", "train", "eval", "extra_repr", "state_dict", "load_state_dict", "to", "dtype", "device"}


def written(source, name, bound):
    """An import as text, one way for what is the same: `from torch import nn` is `import torch.nn as nn`."""
    if source == "torch" and name == "nn":
        source, name = "torch.nn", None
    if name is None:
        return f"import {source}" if bound == source.split(".")[0] and "." not in source else f"import {source} as {bound}"
    return f"from {source} import {name}" + (f" as {bound}" if bound != name else "")


class Module:
    def __init__(self, plan, name):
        self.name = name
        base = Path(plan["root"]) / name.replace(".", "/")
        self.file = base / "__init__.py" if base.is_dir() else base.with_suffix(".py")
        self.package = name if base.is_dir() else name.rpartition(".")[0]
        self.source = self.file.read_text(encoding="utf-8").replace("\r\n", "\n")
        self.tree = ast.parse(self.source)
        self.binds = {}  # name -> ("def", statement) | ("ext", import text) | ("from", module, name) | ("module", module)
        self.effects = []
        for node in self.tree.body:
            if not (isinstance(node, ast.If) and "__main__" in ast.unparse(node.test)):  # what the file does as a program
                self.bind(node)

    def absolute(self, node):
        if not node.level:
            return node.module
        parts = self.package.split(".")
        parts = parts[: len(parts) - node.level + 1]
        return ".".join(parts + ([node.module] if node.module else []))

    def imported(self, node):
        """{bound name: binding} of an import statement."""
        found = {}
        top = self.name.split(".")[0]
        for a in node.names:
            if isinstance(node, ast.Import):
                if a.name.split(".")[0] == top:
                    found[a.asname or a.name] = ("module", a.name)
                else:
                    found[a.asname or a.name.split(".")[0]] = ("ext", written(a.name, None, a.asname) if a.asname else f"import {a.name}")
                continue
            source = self.absolute(node)
            bound = a.asname or a.name
            if source == "__future__":
                continue
            if source.split(".")[0] != top:
                found[bound] = ("ext", written(source, a.name, bound))
            elif is_module(f"{source}.{a.name}"):
                found[bound] = ("module", f"{source}.{a.name}")
            else:
                found[bound] = ("from", source, a.name)
        return found

    def bind(self, node):
        if isinstance(node, (ast.Import, ast.ImportFrom)):
            self.binds.update(self.imported(node))
        elif isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            self.binds[node.name] = ("def", node)
        elif isinstance(node, ast.Expr) and isinstance(node.value, ast.Constant):
            pass
        else:
            names = {n.id for n in ast.walk(node) if isinstance(n, ast.Name) and isinstance(n.ctx, ast.Store)}
            names |= {b for n in ast.walk(node) if isinstance(n, (ast.Import, ast.ImportFrom)) for b in self.imported(n)}
            names |= {n.name for n in ast.walk(node) if isinstance(n, (ast.FunctionDef, ast.ClassDef))}
            for n in names:
                self.binds[n] = ("def", node)
            if not names:
                self.effects.append(node)


def is_module(name):
    base = Path(PLAN["root"]) / name.replace(".", "/")
    return (base / "__init__.py").is_file() or base.with_suffix(".py").is_file()


class Bundle:
    def __init__(self, plan):
        self.plan = plan
        self.modules = {}
        self.taken = {}  # (module, first line of the statement) -> statement
        self.externals = {}  # bound name -> import text
        self.used = set()
        self.order = []  # modules, those others lean on first
        self.owner = {}  # final name -> (module, name)
        self.unnamed = set()

    def module(self, name):
        if name not in self.modules:
            self.modules[name] = Module(self.plan, name)
        return self.modules[name]

    def find(self, module, name):
        """Where a name is really defined."""
        m = self.module(module)
        what = m.binds.get(name)
        if what is None:
            raise SystemExit(f"{module} has no {name}")
        if what[0] == "from":
            return self.find(what[1], what[2])
        return m, name, what

    def dropped(self, module, name):
        return f"{module}:{name}" in self.plan.get("drop", [])

    def need(self, module, name):
        m, name, what = self.find(module, name)
        if self.dropped(m.name, name):
            return
        if what[0] == "ext":
            old = self.externals.setdefault(name, what[1])
            if old != what[1]:
                raise SystemExit(f"two meanings of {name}: {old} / {what[1]} ({m.name})")
            return
        if what[0] == "module":
            raise SystemExit(f"{m.name}: the module {what[1]} is used as a value")
        node = what[1]
        key = (m.name, node.lineno)
        if key in self.taken:
            return
        self.taken[key] = node
        swap = self.plan.get("swap", {}).get(f"{m.name}:{name}")
        self.walk(m, ast.parse(swap) if swap is not None else node)
        self.used.add(m.name)

    def walk(self, m, node):
        """Everything of the maker's (or of a library) that this statement names."""
        skip = set()
        if isinstance(node, ast.ClassDef):
            for f in node.body:
                if isinstance(f, ast.FunctionDef) and self.dropped(m.name, f"{node.name}.{f.name}"):
                    skip |= {id(x) for x in ast.walk(f)}
        inner = {}
        for n in ast.walk(node):
            if isinstance(n, (ast.Import, ast.ImportFrom)) and id(n) not in skip:
                inner.update({k: v for k, v in m.imported(n).items() if v[0] != "ext"})
        for n in ast.walk(node):
            if id(n) in skip:
                continue
            if isinstance(n, ast.Attribute) and isinstance(n.value, ast.Name):
                what = inner.get(n.value.id) or m.binds.get(n.value.id)
                if what and what[0] == "module":
                    self.need(what[1], n.attr)
            elif isinstance(n, ast.Name) and isinstance(n.ctx, ast.Load):
                what = inner.get(n.id)
                if what and what[0] == "from":
                    self.need(what[1], what[2])
                elif n.id in m.binds and m.binds[n.id][0] != "module":
                    self.need(m.name, n.id)
                elif n.id not in m.binds and n.id not in inner and not hasattr(builtins, n.id):
                    self.unnamed.add((m.name, n.id))

    def line_up(self, name, seen):
        """The files in the order Python would run them: what a file imports comes before it."""
        if name in seen:
            return
        seen.add(name)
        for what in self.module(name).binds.values():
            if what[0] in ("from", "module"):
                self.line_up(what[1], seen)
        if name in self.used:
            self.order.append(name)

    def final(self, module, name):
        """The name a definition has in the one file: its own, or with its file's name when two share it."""
        m, name, what = self.find(module, name)
        if what[0] != "def":
            return name
        if self.owner.setdefault(name, (m.name, name)) == (m.name, name) and name not in self.externals:
            return name
        return f"{m.name.rpartition('.')[2]}_{name}"

    def text(self, m, node):
        """The statement as the maker wrote it, its names as they are called here."""
        lines = m.source.split("\n")
        first = min([node.lineno] + [d.lineno for d in getattr(node, "decorator_list", [])])
        cuts = []  # (line, column, end line, end column, new text), lines from 1, columns in bytes
        inner = {}
        for n in ast.walk(node):
            if isinstance(n, (ast.Import, ast.ImportFrom)):
                own = {k: v for k, v in m.imported(n).items() if v[0] != "ext"}
                if own and len(own) != len(n.names):
                    raise SystemExit(f"{m.name}:{n.lineno}: an import of both kinds")
                if own:
                    inner.update(own)
                    cuts.append((n.lineno, n.col_offset, n.end_lineno, n.end_col_offset, "pass"))
        for n in ast.walk(node):
            if isinstance(n, ast.Attribute) and isinstance(n.value, ast.Name):
                what = inner.get(n.value.id) or m.binds.get(n.value.id)
                if what and what[0] == "module" and not self.gone(what[1], n.attr):
                    cuts.append((n.lineno, n.col_offset, n.end_lineno, n.end_col_offset, self.final(what[1], n.attr)))
            elif isinstance(n, ast.Name):
                what = inner.get(n.id)
                if what and what[0] == "from":
                    new = self.final(what[1], what[2]) if not self.gone(what[1], what[2]) else n.id
                elif n.id in m.binds and m.binds[n.id][0] in ("def", "from") and not self.gone(m.name, n.id):
                    new = self.final(m.name, n.id)
                else:
                    continue
                if new != n.id:
                    cuts.append((n.lineno, n.col_offset, n.end_lineno, n.end_col_offset, new))
            elif n is node and isinstance(n, (ast.FunctionDef, ast.ClassDef)):
                new = self.final(m.name, n.name)
                if new != n.name:
                    word = "class " if isinstance(n, ast.ClassDef) else "def "
                    at = n.col_offset + len(word)
                    cuts.append((n.lineno, at, n.lineno, at + len(n.name), new))
        for f in getattr(node, "body", []) if isinstance(node, ast.ClassDef) else []:
            if isinstance(f, ast.FunctionDef) and (f"{m.name}:{node.name}.{f.name}" in self.plan.get("drop", []) or f.name in self.idle):
                start = min([f.lineno] + [d.lineno for d in f.decorator_list])
                cuts = [c for c in cuts if not start <= c[0] <= f.end_lineno]
                cuts.append((start, 0, f.end_lineno, len(lines[f.end_lineno - 1].encode()), None))
        for l1, c1, l2, c2, new in sorted(cuts, reverse=True):
            head, tail = lines[l1 - 1].encode()[:c1].decode(), lines[l2 - 1].encode()[c2:].decode()
            lines[l1 - 1 : l2] = [] if new is None else [head + new + tail]
            node_end = l2 - l1 + (1 if new is None else 0)
            self.shrunk = getattr(self, "shrunk", 0) + node_end
        end = node.end_lineno - getattr(self, "shrunk", 0)
        self.shrunk = 0
        return "\n".join(lines[first - 1 : end])

    def gone(self, module, name):
        m, name, what = self.find(module, name)
        return self.dropped(m.name, name)

    def write(self, own):
        for s in self.plan["start"]:
            self.need(*s.split(":"))
        seen = set()
        for name in sorted(self.used):
            self.line_up(name, seen)
        for name in self.order:  # names first, in the order of the file
            for (mod, _), node in sorted(self.taken.items()):
                if mod == name and isinstance(node, (ast.ClassDef, ast.FunctionDef)):
                    self.final(mod, node.name)
        self.idle = set()
        while True:
            parts = []
            for name in self.order:
                m = self.module(name)
                rows = []
                for (mod, _), node in sorted(self.taken.items()):
                    if mod != name:
                        continue
                    label = getattr(node, "name", None) or next(iter(n.id for n in ast.walk(node) if isinstance(n, ast.Name) and isinstance(n.ctx, ast.Store)), "")
                    swap = self.plan.get("swap", {}).get(f"{name}:{label}")
                    rows.append(swap.strip("\n") if swap is not None else self.text(m, node))
                if rows:
                    parts.append(f"# ---- {name.replace('.', '/')}.py ----\n\n" + "\n\n\n".join(rows))
            code = "\n\n\n".join(parts)
            whole = own.replace("{code}", code)
            idle = self.idle | self.uncalled(whole)
            if idle == self.idle:
                break
            self.idle = idle
        used = {n.id for n in ast.walk(ast.parse(whole)) if isinstance(n, ast.Name)}
        have = {b for n in ast.parse(own.replace("{code}", "")).body if isinstance(n, (ast.Import, ast.ImportFrom)) for b in [a.asname or a.name.split(".")[0] for a in n.names]}
        imports = sorted({t for n, t in self.externals.items() if n in used and n not in have}, key=lambda t: (t.startswith("from"), t))
        return whole.replace("{imports}", "\n".join(imports))

    def uncalled(self, whole):
        """Methods whose name stands nowhere: no call, no text, no word of Python's or PyTorch's own."""
        tree = ast.parse(whole.replace("{imports}", ""))
        said = {n.attr for n in ast.walk(tree) if isinstance(n, ast.Attribute)} | {n.id for n in ast.walk(tree) if isinstance(n, ast.Name)}
        said |= {n.value for n in ast.walk(tree) if isinstance(n, ast.Constant) and isinstance(n.value, str)}
        own = {f.name for c in ast.walk(tree) if isinstance(c, ast.ClassDef) for f in c.body if isinstance(f, ast.FunctionDef)}
        keep = CALLED | set(self.plan.get("keep", []))
        return {n for n in own if n not in said and n not in keep and not re.fullmatch(r"__\w+__", n)}


if __name__ == "__main__":
    PLAN = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    bundle = Bundle(PLAN)
    out = bundle.write(Path(PLAN["own"]).read_text(encoding="utf-8").replace("\r\n", "\n"))
    out = re.sub(r"[ \t]+\n", "\n", out)
    out = re.sub(r"\n{4,}", "\n\n\n", out).strip("\n") + "\n"
    ast.parse(out)
    Path(sys.argv[2]).write_text(out, encoding="utf-8", newline="\n")
    print(f"{sys.argv[2]}: {out.count(chr(10))} lines from {len(bundle.order)} files")
    for m in bundle.order:
        for e in bundle.module(m).effects:
            print(f"  not taken, look: {m}:{e.lineno} {ast.unparse(e)[:100]}")
