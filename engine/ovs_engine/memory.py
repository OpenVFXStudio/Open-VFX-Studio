"""The engine's memory manager: which loaded parts sit on the GPU, which are parked in RAM, which are dropped.

Each part is known by a key (the engine uses (family id, part, variant)), its size in GB and its place ("gpu" or
"ram"). Before a run the engine says which parts the run needs on the GPU; the manager makes room by parking the least
recently used other parts in RAM, never one the run needs, then drops the least recently used parked parts past the
RAM ceiling. The moves themselves go through a `Mover`:

    to_gpu(obj)   to_ram(obj)   drop(obj)   offload(obj)

An offloaded part (block offloading, for a part too big for the GPU budget) lives in RAM and streams its blocks to the
GPU while it computes: it is accounted as RAM-resident and never moved to the GPU whole.

real torch in the engine (engine.TorchMover), a recorder in tests. Thread-safe: the engine's status and park come from
its reading thread while a run's worker thread calls `need`.
"""

from __future__ import annotations

import threading
from dataclasses import dataclass
from typing import Any, Hashable, Iterable, Protocol

PLACES = ("gpu", "ram")


class Mover(Protocol):
    def to_gpu(self, obj: Any) -> Any: ...
    def to_ram(self, obj: Any) -> Any: ...
    def drop(self, obj: Any) -> None: ...
    def offload(self, obj: Any) -> Any: ...


@dataclass
class _Part:
    obj: Any
    gb: float
    place: str
    used: int  # a tick of the manager's clock: higher = used more recently
    offloaded: bool = False  # block offloading is on: it stays in RAM and streams to the GPU while it computes
    # Its weights were read memory-mapped and parking points them back at the file's pages: parked, it holds no copy
    # in RAM, so it does not count against the RAM ceiling (spec 2026-12-19-model-speed-design.md in ovs-dev).
    file_backed: bool = False
    private_gb: float = 0.0  # what a file-backed part holds besides its file's pages (norms, tables made at load)

    def ram_gb(self) -> float:
        """What it holds in RAM when parked: all of it, but for a file-backed part that is not block-offloaded (block
        offloading copies each block back from the GPU into fresh RAM)."""
        return self.private_gb if self.file_backed and not self.offloaded else self.gb


class MemoryManager:
    def __init__(self, vram_gb: float, ram_gb: float, device: Mover) -> None:
        self.vram_gb = float(vram_gb)  # the GPU budget for parts (the engine refreshes it before each run)
        self.ram_gb = float(ram_gb)  # the ceiling for parked parts
        self.device = device
        self._parts: dict[Hashable, _Part] = {}
        self._clock = 0
        self._lock = threading.RLock()

    def _tick(self) -> int:
        self._clock += 1
        return self._clock

    def add(
        self, key: Hashable, obj: Any, gb: float, place: str, file_backed: bool = False, private_gb: float = 0.0
    ) -> None:
        """Records a loaded part that already sits at `place`; nothing moves. `file_backed`: parked, it holds no copy
        in RAM (its weights point back at the file it was read from, memory-mapped)."""
        if place not in PLACES:
            raise ValueError(f"place must be one of {PLACES}, not {place!r}")
        with self._lock:
            self._parts[key] = _Part(
                obj, float(gb), place, self._tick(), file_backed=file_backed, private_gb=float(private_gb)
            )

    def get(self, key: Hashable) -> Any | None:
        with self._lock:
            p = self._parts.get(key)
            return p.obj if p else None

    def has(self, key: Hashable) -> bool:
        with self._lock:
            return key in self._parts

    def on_gpu(self, key: Hashable) -> bool:
        with self._lock:
            p = self._parts.get(key)
            return p is not None and p.place == "gpu"

    def offloaded(self, key: Hashable) -> bool:
        with self._lock:
            p = self._parts.get(key)
            return bool(p and p.offloaded)

    def gpu_gb(self) -> float:
        """What the parts on the GPU hold."""
        with self._lock:
            return sum(p.gb for p in self._parts.values() if p.place == "gpu")

    def need(self, keys: Iterable[Hashable], keep: Iterable[Hashable] = ()) -> None:
        """Moves `keys` to the GPU, parking the least recently used others to make room (never one of `keys`), then
        drops the least recently used parked parts past the RAM ceiling (never one of `keys` or `keep`). Raises
        RuntimeError, moving nothing, when `keys` together are bigger than the GPU budget."""
        with self._lock:
            keys = list(dict.fromkeys(keys))
            for k in keys:
                if k not in self._parts:
                    raise KeyError(k)
            wanted = set(keys)
            for k in keys:
                if self._parts[k].offloaded:
                    raise RuntimeError(f"{_name(k)} is offloaded: it streams to the GPU while it computes, never whole")
            total = sum(self._parts[k].gb for k in keys)
            if total > self.vram_gb:  # even with every other part parked it does not fit: refuse before moving anything
                names = ", ".join(_name(k) for k in keys)
                raise RuntimeError(
                    f"{names} needs {total:.1f} GB of GPU memory; OVS may use {self.vram_gb:.1f} GB here"
                )
            for k in keys:
                self._parts[k].used = self._tick()
            coming = sum(self._parts[k].gb for k in keys if self._parts[k].place != "gpu")
            free = self.vram_gb - self.gpu_gb()
            park: list[Hashable] = []
            others = sorted(
                (k for k, p in self._parts.items() if p.place == "gpu" and k not in wanted),
                key=lambda k: self._parts[k].used,
            )
            for k in others:
                if coming <= free:
                    break
                park.append(k)
                free += self._parts[k].gb
            self._settle(gpu=keys, park=park, protect=wanted | set(keep))

    def park(self, keys: Iterable[Hashable], keep: Iterable[Hashable] = ()) -> None:
        """Moves `keys` to RAM (those on the GPU); the least recently used others are dropped past the RAM ceiling
        (never one of `keys` or `keep`)."""
        with self._lock:
            keys = list(dict.fromkeys(keys))
            for k in keys:
                if k not in self._parts:
                    raise KeyError(k)
            park = [k for k in keys if self._parts[k].place == "gpu"]
            self._settle(gpu=[], park=park, protect=set(keys) | set(keep))

    def offload(self, key: Hashable, keep: Iterable[Hashable] = ()) -> None:
        """Turns on block offloading for `key`, once: parked to RAM first if it is on the GPU, then handed to the
        mover's `offload`. It stays accounted as RAM-resident."""
        with self._lock:
            if key not in self._parts:
                raise KeyError(key)
            p = self._parts[key]
            p.used = self._tick()
            if p.offloaded:
                return
            if p.place == "gpu":
                self.park([key], keep=keep)
            p.obj = self._moved(self.device.offload(p.obj), p.obj)
            p.offloaded = True

    def drop(self, key: Hashable) -> None:
        """Forgets one part (its memory goes once nothing else holds it)."""
        with self._lock:
            if key in self._parts:
                self._drop(key)

    def park_all(self, protect: Iterable[Hashable] = ()) -> None:
        """Every GPU part (but `protect`) to RAM; the least recently used dropped past the RAM ceiling."""
        with self._lock:
            protected = set(protect)
            park = [k for k, p in self._parts.items() if p.place == "gpu" and k not in protected]
            self._settle(gpu=[], park=park, protect=protected)

    def room(self, ram_gb: float, gpu_gb: float, protect: Iterable[Hashable] = ()) -> None:
        """Room for a run about to load `ram_gb` of parts that will want `gpu_gb` on the GPU: other parts (not in
        `protect`) are dropped, oldest first, while the RAM ceiling would be passed, then while those on the GPU would
        not leave it room. Dropped, never parked: parking a part from the GPU first makes a copy of it in RAM."""
        with self._lock:
            protected = set(protect)

            def oldest(place: str) -> list:
                return sorted(
                    (k for k, p in self._parts.items() if p.place == place and k not in protected),
                    key=lambda k: self._parts[k].used,
                )

            for k in oldest("ram"):
                if sum(p.ram_gb() for p in self._parts.values() if p.place == "ram") + ram_gb <= self.ram_gb:
                    break
                self._drop(k)
            for k in oldest("gpu"):
                if self.gpu_gb() + gpu_gb <= self.vram_gb:
                    break
                self._drop(k)

    def drop_all(self, protect: Iterable[Hashable] = ()) -> None:
        with self._lock:
            protected = set(protect)
            for k in [k for k in self._parts if k not in protected]:
                self._drop(k)

    def status(self) -> list[dict]:
        """[{"key", "place", "gb"}], most recently used first."""
        with self._lock:
            ordered = sorted(self._parts.items(), key=lambda kv: -kv[1].used)
            return [{"key": k, "place": p.place, "gb": p.gb} for k, p in ordered]

    def _settle(self, gpu: list, park: list, protect: set) -> None:
        """Parks `park`, moves `gpu` in, and keeps RAM under the ceiling. Drops first (they free memory on either
        side), then parks, then moves to the GPU."""
        parking, going = set(park), set(gpu)
        in_ram = [k for k, p in self._parts.items() if k not in going and (p.place == "ram" or k in parking)]
        held = sum(self._parts[k].ram_gb() for k in in_ram if k in protect)
        drop: list[Hashable] = []
        # The most recently used first; one that does not fit is dropped, a smaller older one may still fit.
        for k in sorted((k for k in in_ram if k not in protect), key=lambda k: -self._parts[k].used):
            gb = self._parts[k].ram_gb()
            if gb == 0 or held + gb <= self.ram_gb:  # a file-backed part costs nothing to keep
                held += gb
            else:
                drop.append(k)
        for k in drop:
            self._drop(k)
        for k in park:
            if k in self._parts:
                p = self._parts[k]
                p.obj = self._moved(self.device.to_ram(p.obj), p.obj)
                p.place = "ram"
        for k in gpu:
            p = self._parts[k]
            if p.place != "gpu":
                p.obj = self._moved(self.device.to_gpu(p.obj), p.obj)
                p.place = "gpu"

    def _drop(self, key: Hashable) -> None:
        p = self._parts.pop(key)
        obj, p.obj = p.obj, None
        self.device.drop(obj)

    @staticmethod
    def _moved(new: Any, old: Any) -> Any:
        # torch's Module.to returns the module itself; a mover that returns nothing keeps the object it moved.
        return old if new is None else new


def _name(key: Hashable) -> str:
    """A part's name for messages: the part of an engine key (family, part, variant), else the key."""
    return str(key[1] if isinstance(key, tuple) and len(key) > 1 else key)
