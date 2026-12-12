"""model_dir: the local folder of a recipe's repository, also when huggingface_hub (2.x) calls the snapshot incomplete
because files the recipe left out (e.g. .gitattributes) were never downloaded."""

from __future__ import annotations

import json
import os
import sys
import tempfile
import types
import unittest
from pathlib import Path
from unittest import mock

from ovs_engine import util


class IncompleteSnapshotError(Exception):
    pass


def _fake_hub(cache: str, fail: bool) -> types.ModuleType:
    hub = types.ModuleType("huggingface_hub")

    def snapshot_download(repo_id, revision=None, local_files_only=False):
        if fail:
            raise IncompleteSnapshotError("1 file(s) are missing (.gitattributes)")
        return os.path.join(cache, "ok")

    hub.snapshot_download = snapshot_download
    consts = types.ModuleType("huggingface_hub.constants")
    consts.HF_HUB_CACHE = cache
    hub.constants = consts
    return hub


class ModelDirTest(unittest.TestCase):
    def test_an_incomplete_snapshot_of_the_allowed_files_is_still_used(self) -> None:
        with tempfile.TemporaryDirectory() as cache:
            snap = Path(cache) / "models--org--name" / "snapshots" / "abc123"
            snap.mkdir(parents=True)
            (snap / "config.json").write_text("{}")
            hub = _fake_hub(cache, fail=True)
            env = {"OVS_MODEL_FILES": json.dumps({"org/name": "abc123"})}
            with mock.patch.dict(sys.modules, {"huggingface_hub": hub, "huggingface_hub.constants": hub.constants}), \
                    mock.patch.dict(os.environ, env):
                self.assertEqual(util.model_dir("org/name"), snap)

    def test_a_missing_snapshot_still_fails(self) -> None:
        with tempfile.TemporaryDirectory() as cache:
            hub = _fake_hub(cache, fail=True)
            env = {"OVS_MODEL_FILES": json.dumps({"org/name": "abc123"})}
            with mock.patch.dict(sys.modules, {"huggingface_hub": hub, "huggingface_hub.constants": hub.constants}), \
                    mock.patch.dict(os.environ, env):
                with self.assertRaises(IncompleteSnapshotError):
                    util.model_dir("org/name")

    def test_a_complete_snapshot_is_what_huggingface_hub_says(self) -> None:
        with tempfile.TemporaryDirectory() as cache:
            hub = _fake_hub(cache, fail=False)
            env = {"OVS_MODEL_FILES": json.dumps({"org/name": "abc123"})}
            with mock.patch.dict(sys.modules, {"huggingface_hub": hub, "huggingface_hub.constants": hub.constants}), \
                    mock.patch.dict(os.environ, env):
                self.assertEqual(util.model_dir("org/name"), Path(cache) / "ok")


if __name__ == "__main__":
    unittest.main()
