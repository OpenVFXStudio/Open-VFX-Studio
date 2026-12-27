# The verified model list

What OVS shows as **OVS verified** in its model store, published online so new models appear without an app update
(spec: `Open-VFX-Studio-dev specs/2026-12-07-model-store-design.md`).

- The model collection (`OpenVFXStudio/ovs-model-adapters`, its own repository) is such a list. It is checked, given its pages and
  signed in place by `scripts/collection.mjs`; the rest of this page is how the list itself works. `withdrawn` (`[{id, why}]`) names the entries
  taken back.
- The index is `version` 3. Each entry has a `card` (its recipe without what only an install needs, the size of its package
  lists as `lockBytes`, its `needsOvs`) and its `files` (`path`, `sha256`, and `for`: the builds a file is for, absent when all).
  OVS fetches the index alone, keeps it in memory, and takes an entry's files when it is installed: those for this PC only.
- `builds` are named by what the model runs on, by PyTorch's names: `cuda` (NVIDIA), `rocm` (AMD), `xpu` (Intel), `mps`
  (Mac), `cpu` (no card), or one of these on one system (`linux-rocm`). The narrower one wins.
- A file that one build uses is named after it (`adapter-cuda.py`, `lock-linux-rocm.txt`), one that all of a system use
  after that (`adapter-windows.py`), one that several kinds use has no such ending (`adapter.py`, `lock.txt`).
- Source: the recipe folders in `recipes/` (one per model: `recipe.json` with its `adapter.py`, or with `family.json` and `family.py`), reviewed by the maintainers.
- Publish: `node scripts/registry-sign.mjs recipes <out-dir> --key <private.pem>` writes `index.json` (each file with
  its SHA-256), `index.json.sig` (Ed25519 over the exact index bytes, hex) and the recipe files. Upload `<out-dir>`
  to the address the app reads from (`OVS_REGISTRY_URL`, else `COLLECTION` in `registry.rs`, e.g. a GitHub repository's raw files).
- Trust: the app accepts a list only when the signature matches `REGISTRY_PUBLIC_KEY`
  (`crates/ovs-core/src/models/registry.rs`), and every file it takes only when it matches its hash in that list; otherwise
  the last good list stays and nothing is installed. A list older than the
  last one, or than `REGISTRY_FLOOR`, is refused; one signed by a key this OVS does not know only says that a newer OVS is
  needed.
- The private key never goes in this repository. A new key: `node scripts/registry-sign.mjs --new-key <folder>`, then
  put the printed public key into `REGISTRY_PUBLIC_KEY`.

## Add-ons and blocked files

The same signed index can also list the verified add-ons (`addons/<id>.json`, see `addons/README.md`) and the file
hashes OVS must refuse (`blocked`):

- Publish: `node scripts/registry-sign.mjs recipes <out-dir> --key <private.pem> --addons addons --blocked addons/blocked.json`
  adds `addons` (each file with its SHA-256; the files go to `<out-dir>/addons/`) and `blocked` (`[{sha256, why}]`) to
  the index before signing. `blocked.json` is optional.
- Trust: one wrong hash anywhere (recipes or add-ons) ignores the whole list. The add-ons land in
  `<home>/registry/addons` (`<id>.json`, and `blocked.json`), replacing what was there. `addons` present
  replaces the add-on entries and `blocked` present replaces `blocked.json`, each independently; a field that is absent
  leaves its part as it is (an index made before add-ons changes nothing); empty arrays clear. An add-on entry's one file
  must be `<id>.json`.
