# Verified add-ons

The LoRAs, ControlNets and IP-Adapters OVS has read and pinned (spec: `Open-VFX-Studio-dev specs/2026-12-09-model-engine-design.md`,
"Add-ons"; plan: `Open-VFX-Studio-dev plans/2026-12-10-model-engine-stage-2c-add-ons.md`, Decision 3). The app ships this
folder and reads the same kind of entries from the signed online list (`<home>/registry/addons`, which wins for an
id); `registry/README.md` says how the list is published.

One entry = `addons/<id>.json`, where `<id>` is the entry's `id` (a bad name or an id that is not the file name leaves
the entry out). It has the fields of an installed record (`<home>/addons/<id>/addon.json`) except `installedAt`:

```json
{
  "id": "hf--nerijs--pixel-art-xl",
  "name": "Pixel Art XL",
  "kind": "lora",
  "base": ["stabilityai/stable-diffusion-xl-base-1.0"],
  "source": "verified",
  "repo": "nerijs/pixel-art-xl",
  "revision": "<full 40-character commit>",
  "page": "https://huggingface.co/nerijs/pixel-art-xl",
  "files": [{ "path": "pixel-art-xl.safetensors", "sha256": "<64 hex>", "bytes": 170543052 }],
  "weight": "pixel-art-xl.safetensors",
  "licence": "creativeml-openrail-m",
  "licenceName": null,
  "adult": false,
  "trigger": ["pixel art"]
}
```

- `kind` is `lora`, `controlnet` or `ipadapter`; `base` lists the repositories of the models it was made for (a family
  takes it when one of its own `addons.base` matches, ignoring case).
- An entry that is not pinned (`revision` a full 40-hex commit, at least one file, every file a 64-hex `sha256`) is
  left out, with a warning in the log.
- `revision` is a full commit and every file has its `sha256`: a download that does not match fails and nothing is kept.
- `weight` (LoRA, IP-Adapter), `encoder` (IP-Adapter image encoder folder), `class` (ControlNet's diffusers class) and
  `modes` (a union ControlNet's control modes, in order) are optional.
- `blocked.json` (not an entry) lists hashes OVS refuses to use: `[{ "sha256": "<64 hex>", "why": "..." }]`. Nothing is
  blocked in what ships; it is published through the signed online list, which carries it in its `blocked` field.
