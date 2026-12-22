"""The engine's fetch step: the token it is handed goes to Hugging Face explicitly, and a refusal is reported as data."""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import sys
import tempfile
import types
import unittest
from unittest import mock

from ovs_engine import __main__ as engine_main


class _Response:
    def __init__(self, status_code: int) -> None:
        self.status_code = status_code


class HfHubHTTPError(Exception):
    def __init__(self, message: str, status: int | None = None) -> None:
        super().__init__(message)
        self.response = _Response(status) if status is not None else None


class GatedRepoError(HfHubHTTPError):
    pass


def fake_hub(info=None, download=None):
    """A stand-in `huggingface_hub`, recording the tokens it was given."""
    seen: dict[str, list] = {"api": [], "download": [], "kwargs": []}

    class Sibling:
        rfilename = "a.bin"
        size = 10

    class HfApi:
        def __init__(self, token=None, **_kw) -> None:
            seen["api"].append(token)

        def model_info(self, repo, **_kw):
            if info:
                info(repo)
            return types.SimpleNamespace(siblings=[Sibling()])

    def snapshot_download(repo, **kw):
        seen["download"].append(kw.get("token"))
        seen["kwargs"].append(kw)
        if download:
            download(repo)

    mod = types.ModuleType("huggingface_hub")
    mod.HfApi = HfApi
    mod.snapshot_download = snapshot_download
    return mod, seen


def run_fetch(mod, env: dict[str, str], files: list[dict] | None = None) -> tuple[int, list[dict], str]:
    out = io.StringIO()
    err = io.StringIO()
    home = tempfile.mkdtemp(prefix="ovs fetch test ")
    job = json.dumps({"files": files or [{"repo": "org/model"}]})
    saved = os.environ.pop("HF_TOKEN", None) if "HF_TOKEN" not in env else None
    with (
        mock.patch.dict(sys.modules, {"huggingface_hub": mod}),
        mock.patch.dict(os.environ, {"HF_HOME": home, **env}),
        mock.patch.object(sys, "stdin", io.StringIO(job)),
        contextlib.redirect_stdout(out),
        contextlib.redirect_stderr(err),
    ):
        code = engine_main.main(["ovs_engine", "fetch"])
    if saved is not None:
        os.environ["HF_TOKEN"] = saved
    lines = [json.loads(line) for line in out.getvalue().splitlines() if line.startswith("{")]
    return code, lines, out.getvalue() + err.getvalue()


class HashTest(unittest.TestCase):
    def fetch(self, content: bytes, want: str):
        """One file fetched into the cache's shape (a snapshot's name on the bytes beside it)."""
        folder = tempfile.mkdtemp(prefix="ovs hash test ")
        file = os.path.join(folder, "a.bin")
        with open(file, "wb") as f:
            f.write(content)
        mod, _seen = fake_hub()
        mod.snapshot_download = lambda _repo, **_kw: folder
        code, lines, _all = run_fetch(mod, {}, [{"repo": "org/model", "sha256": {"a.bin": want}}])
        return code, lines, os.path.exists(file)

    def test_a_file_with_the_hash_its_entry_names_stays(self) -> None:
        code, _lines, there = self.fetch(b"weights", hashlib.sha256(b"weights").hexdigest().upper())
        self.assertEqual((code, there), (0, True))

    def test_another_file_is_deleted_and_the_install_fails(self) -> None:
        code, lines, there = self.fetch(b"changed", hashlib.sha256(b"weights").hexdigest())
        self.assertEqual((code, there), (1, False))
        self.assertIn("a.bin of org/model is not the file", lines[-1]["error"])


class FetchTest(unittest.TestCase):
    def test_the_token_it_is_handed_is_given_to_hugging_face_explicitly(self) -> None:
        mod, seen = fake_hub()
        code, _lines, _all = run_fetch(mod, {"HF_TOKEN": "hf_secret"})
        self.assertEqual(code, 0)
        # HF_HUB_DISABLE_IMPLICIT_TOKEN makes the library ignore the environment: the token goes as an argument.
        self.assertEqual(seen["api"], ["hf_secret"])
        self.assertEqual(seen["download"], ["hf_secret"])

    def test_without_a_token_none_is_given(self) -> None:
        mod, seen = fake_hub()
        code, _lines, _all = run_fetch(mod, {})
        self.assertEqual(code, 0)
        self.assertEqual(seen["api"], [None])
        self.assertEqual(seen["download"], [None])

    def test_a_gated_repo_refusal_is_reported_as_data(self) -> None:
        def refuse(_repo):
            raise GatedRepoError("403 Client Error for url https://huggingface.co/org/model/resolve/x?token=hf_secret", 403)

        mod, _seen = fake_hub(download=refuse)
        code, lines, text = run_fetch(mod, {"HF_TOKEN": "hf_secret"})
        self.assertEqual(code, 1)
        last = lines[-1]
        self.assertEqual(last["gated"], {"repo": "org/model", "status": 403})
        self.assertNotIn("hf_secret", json.dumps(last))
        self.assertNotIn("?", last["error"])

    def test_a_gated_error_without_a_status_counts_as_terms_not_accepted(self) -> None:
        def refuse(_repo):
            raise GatedRepoError("gated")

        mod, _seen = fake_hub(download=refuse)
        _code, lines, _all = run_fetch(mod, {})
        self.assertEqual(lines[-1]["gated"], {"repo": "org/model", "status": 403})

    def test_a_401_on_the_repository_read_is_reported_as_data(self) -> None:
        def refuse(_repo):
            raise HfHubHTTPError("401 Client Error", 401)

        mod, _seen = fake_hub(info=refuse)
        code, lines, _all = run_fetch(mod, {})
        self.assertEqual(code, 1)
        self.assertEqual(lines[-1]["gated"], {"repo": "org/model", "status": 401})

    def test_the_refusal_is_found_behind_a_wrapping_error(self) -> None:
        def refuse(_repo):
            try:
                raise HfHubHTTPError("403 Client Error", 403)
            except HfHubHTTPError as e:
                raise RuntimeError("download failed") from e

        mod, _seen = fake_hub(download=refuse)
        _code, lines, _all = run_fetch(mod, {})
        self.assertEqual(lines[-1]["gated"], {"repo": "org/model", "status": 403})

    def test_a_target_folder_downloads_there_with_exactly_the_files_asked(self) -> None:
        mod, seen = fake_hub()
        target = tempfile.mkdtemp(prefix="ovs add-on 부분 ")
        files = [{"repo": "org/lora", "revision": "a" * 40, "allow": ["style.safetensors"], "dir": target}]
        code, _lines, _all = run_fetch(mod, {}, files)
        self.assertEqual(code, 0)
        kw = seen["kwargs"][0]
        self.assertEqual(kw["local_dir"], target)
        self.assertEqual(kw["allow_patterns"], ["style.safetensors"])
        self.assertEqual(kw["revision"], "a" * 40)

    def test_without_a_target_folder_the_shared_cache_is_used(self) -> None:
        mod, seen = fake_hub()
        code, _lines, _all = run_fetch(mod, {})
        self.assertEqual(code, 0)
        self.assertNotIn("local_dir", seen["kwargs"][0])

    def test_other_failures_are_not_a_refusal(self) -> None:
        def broken(_repo):
            raise OSError("No space left on device")

        mod, _seen = fake_hub(download=broken)
        code, lines, _all = run_fetch(mod, {})
        self.assertEqual(code, 1)
        self.assertNotIn("gated", lines[-1])
        self.assertIn("No space left", lines[-1]["error"])


if __name__ == "__main__":
    unittest.main()
