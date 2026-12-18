"""Build the three pinned Loader bundles and plugin.toml next to the encoded plugin.wasm."""

import argparse
import hashlib
import json
from pathlib import Path
from zipfile import ZipFile, ZipInfo

SOURCE = Path(__file__).parent


def encode(obj):
    return json.dumps(obj, separators=(",", ":"), allow_nan=False).encode()


def bundle(dest, key, definition):
    item = f"industry:{key}"
    model = f"industry:block/{key}"
    carrier = definition["carrier"]
    name = definition["name"]
    block = {"id": item, "model": model, "name": name, "carrier": carrier, "drop_item": item}
    if definition.get("redstone_conductor"):
        block["redstone_conductor"] = True
    assets = {
        f"assets/industry/items/{key}.json": encode({
            "model": {"type": "minecraft:model", "model": model},
        }),
        f"assets/industry/models/block/{key}.json": encode({
            "parent": "minecraft:block/cube_bottom_top",
            "textures": {face: "minecraft:block/" + definition[face]
                         for face in ("side", "top", "bottom")},
        }),
    }
    index = {
        "schema": 2,
        "blocks": [block],
        "items": [{"id": item, "base_item": carrier, "name": name}],
        "assets": [{"id": item + "_" + suffix, "path": path, "size_bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest()}
                   for suffix, (path, data) in zip(("item", "block"), assets.items(), strict=True)],
    }
    path = dest / f"{key}.zip"
    with ZipFile(path, "w") as out:
        for filename, content in [("krasnokamen-client.json", encode(index)), *assets.items()]:
            entry = ZipInfo(filename, (2000, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            out.writestr(entry, content)
    payload = path.read_bytes()
    return f'''
[[client.bundles]]
id = "{key}"
version = "1"
artifact = "{path.name}"
size_bytes = {len(payload)}
sha256 = "{hashlib.sha256(payload).hexdigest()}"
required = false
loaders = ["fabric", "neoforge", "forge"]
content = ["blocks", "items", "assets"]
permissions = ["register_blocks", "register_items", "load_assets"]
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, required=True)
    dest = parser.parse_args().output_dir
    dest.mkdir(parents=True, exist_ok=True)
    manifest = (SOURCE / "plugin.toml.in").read_text(encoding="utf-8")
    for key, definition in json.loads((SOURCE / "blocks.json").read_bytes()).items():
        manifest += bundle(dest, key, definition)
    (dest / "plugin.toml").write_text(manifest, encoding="utf-8")


if __name__ == "__main__":
    main()
