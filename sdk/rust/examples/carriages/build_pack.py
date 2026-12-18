#!/usr/bin/env python3
"""Generate the two different carriages ZIPs using only the Python standard library.

    python3 build_pack.py --output-dir /tmp/plugins/carriages \
        --url http://127.0.0.1:8000/carriages.zip

Install plugin.wasm alongside plugin.toml and harness.zip. Publish ONLY carriages.zip
at that URL. Use the printed section in the server configuration, not plugin.toml.
No world datapack: the guest owns both recipes and the corresponding custom items.

For a local geometry check, enable carriages.zip in stock Java 26.3, then in a
flat creative world with commands enabled, stand on a full block and run:
/summon minecraft:item_display ~ ~ ~ {Rotation:[0f,0f],item_display:"fixed",item:{id:"minecraft:paper",count:1,components:{"minecraft:item_model":"carriages:wagon_body"}}}
At zero yaw the shafts point south. Inspect from the side and below the tailgate.
/give @s minecraft:paper[minecraft:item_model="carriages:wagon"]
/give @s minecraft:stick[minecraft:item_model="carriages:harness"]
These are visual samples, not a test of the server's crafting or placement.

Model coordinates, UV conventions and materials:
https://minecraft.fandom.com/wiki/Tutorials/Models#Block_models
https://minecraft.fandom.com/wiki/Resource_pack#Models
https://minecraft.fandom.com/wiki/List_of_block_textures#Wood
Java 26.3 client.jar: version.json, assets/minecraft/{items,atlases/blocks.json},
textures/block/*.png (16x16). The client supplies the sprites. No extracted files
are inputs. 26.3 CuboidRotation accepts angles beyond the old 22.5-degree steps.
"""

import argparse
import hashlib
import io
import json
import math
from pathlib import Path
import tomllib
from zipfile import ZipFile, ZipInfo


# The placement item and collar are the only inventory items. The third model
# is used on an item_display, never registered as a craftable or usable stack.
ITEMS = {
    "harness": ("minecraft:stick", "Carriage harness"),
    "wagon": ("minecraft:paper", "Wooden wagon"),
}


def point(x, y, z):
    # In blocks, origin at the axle-pair ground center. The 26.3 item renderer
    # subtracts (8,8,8) in model units. ItemDisplayRenderer also turns Y by pi.
    # Pre-turn here and use eight units per block so shafts stay within -16..32.
    return [round(8 - 8 * x, 5), round(8 + 8 * y, 5), round(8 - 8 * z, 5)]


def face(material, across, along):
    # Crop narrow parts rather than squeezing a whole plank texture into a spoke.
    # Plank grain runs along U, stripped timber along V.
    turn = ((material.endswith("_planks") and along > across)
            or (material.startswith("stripped_") and across > along))
    if turn:
        across, along = along, across
    w, h = (min(16, max(2, round(16 * length))) for length in (across, along))
    u, v = (16 - w) // 2, (16 - h) // 2
    result = {"texture": "#" + material, "uv": [u, v, u + w, v + h]}
    if turn:
        result["rotation"] = 90
    return result


class Model:
    def __init__(self, particle):
        self.textures = {"particle": "minecraft:block/" + particle}
        self.elements = []

    def box(self, material, center, size, *, axis="x", angle=0, pivot=None, edge=None):
        x, y, z = center
        w, h, d = size
        self.textures[material] = "minecraft:block/" + material
        if edge:
            self.textures[edge] = "minecraft:block/" + edge
        end = face(material, w, h)
        side = face(edge or material, d, h)
        top = face(material, w, d)
        element = {
            "from": point(x + w / 2, y - h / 2, z + d / 2),
            "to": point(x - w / 2, y + h / 2, z - d / 2),
            "faces": {"north": end, "south": end, "west": side, "east": side,
                      "up": top, "down": top},
        }
        if angle:
            # Both local rotation axes (X for wheels/shafts, Z for stanchions)
            # reverse under the same half-turn as the cuboid's center.
            element["rotation"] = {"origin": point(*(pivot or center)), "axis": axis,
                                   "angle": -angle}
        self.elements.append(element)

    def model(self, display):
        return {"textures": self.textures, "elements": self.elements, "display": display}


def wheel(m, hand, z, radius):
    x = hand * .8
    hub = (x, radius, z)
    # Inner oak felloes, graphite running surface and a narrow bright iron lip.
    # At each joint the two outer corners meet exactly. Alternate the cheeks
    # very slightly in depth so adjacent segments never share a visible plane.
    for segment in range(12):
        proud = .006 * (segment % 2)
        for outer, thickness, width, wood, lip in (
            (radius, .035, .137, "anvil", "iron_block"),
            (radius - .035, .064, .112, "spruce_planks", None),
        ):
            chord = 2 * outer * math.tan(math.pi / 12)
            m.box(wood, (x, radius + outer - thickness / 2, z),
                  (width + proud, thickness, chord), angle=30 * segment, pivot=hub, edge=lip)
    for angle in range(0, 180, 45):
        m.box("oak_planks", hub, (.073, .052, 2 * (radius - .08)), angle=angle)
    m.box("dark_oak_planks", hub, (.25, .212, .212))
    m.box("anvil", (hand * .93, radius, z), (.075, .166, .166), angle=45)
    m.box("copper_block", (hand * .978, radius, z), (.044, .092, .092))


def undercarriage(m):
    for z, radius in ((-.52, .445), (.565, .36)):
        m.box("anvil", (0, radius, z), (1.6, .108, .108))
        for hand in (-1, 1):
            m.box("dark_oak_planks", (hand * .47, (radius + .61) / 2, z),
                  (.158, .61 - radius, .202))
            wheel(m, hand, z, radius)
    for hand in (-1, 1):
        m.box("spruce_planks", (hand * .477, .559, 0), (.175, .104, 1.88))
    # Rear-access locker slung below the deck, not a chest in the animal's seat.
    m.box("spruce_planks", (0, .436, -.803), (.82, .338, .332))
    m.box("oak_planks", (0, .449, -.966), (.846, .24, .026))
    for x in (-.315, .315):
        m.box("anvil", (x, .433, -.812), (.055, .355, .346))
    m.box("anvil", (0, .512, -.979), (.138, .153, .024))
    m.box("copper_block", (0, .484, -.991), (.073, .059, .018))


def bed(m):
    # Wheel wells below, flared removable stock rails above. The top of the
    # floor is exactly .7. No rail, post or box passes through the center.
    m.box("oak_planks", (0, .654, 0), (1.375, .092, 1.96))
    for hand in (-1, 1):
        m.box("spruce_planks", (0, .779, hand * .934), (1.32, .158, .09))
        m.box("oak_planks", (hand * .627, .774, 0), (.1, .148, 1.78))
        m.box("oak_planks", (hand * .752, 1.022, 0), (.075, .163, 1.9),
              axis="z", angle=-27 * hand)
        m.box("dark_oak_planks", (hand * .902, 1.267, 0), (.147, .096, 2))
        for z in (-.847, 0, .847):
            m.box("stripped_spruce_log", (hand * .77, .96, z), (.103, .711, .113),
                  axis="z", angle=-27 * hand)
            m.box("anvil", (hand * .901, 1.269, z), (.172, .113, .101))
            m.box("copper_block", (hand * .9875, 1.269, z), (.025, .054, .053), angle=45)
    # Tailgate and a pair of strap hinges. Keep the front low for visibility.
    m.box("spruce_planks", (0, 1.021, -.906), (1.52, .119, .108))
    for x in (-.51, .51):
        m.box("anvil", (x, .861, -.976), (.071, .42, .042))
        m.box("iron_block", (x, .733, -.99), (.123, .047, .02))


def drawbar(m):
    # Central rising tongue, transverse singletree and two leather-bound shafts.
    # At the draft animal's nominal center (+2.35 Z) they run outside its hips.
    m.box("stripped_spruce_log", (0, .628, 1.069), (.156, .133, .65), angle=-24)
    m.box("spruce_planks", (0, .73, 1.29), (1.7, .112, .127))
    m.box("anvil", (0, .734, 1.29), (.192, .158, .18))
    m.box("copper_block", (0, .821, 1.29), (.078, .035, .078))
    for hand in (-1, 1):
        x = .797 * hand
        root = (x, .72, 1.235)
        for offset, length, width, material in (
            (.61, 1.22, .092, "stripped_oak_log"),
            (.064, .097, .14, "anvil"),
            (.941, .305, .117, "brown_terracotta"),
            (.807, .036, .129, "copper_block"),
            (1.071, .036, .129, "copper_block"),
            (1.197, .064, .108, "anvil"),
        ):
            m.box(material, (x, .72, root[2] + offset), (width, width, length),
                  angle=-12, pivot=root)


def wagon_body():
    m = Model("oak_planks")
    undercarriage(m)
    bed(m)
    drawbar(m)
    # Protocol item_display context FIXED (8), billboard FIXED, ordinary yaw,
    # zero pitch and identity entity transformation. The packet needs no scale.
    return m.model({"fixed": {"scale": [2, 2, 2]}})


def pose(rotation, translation, scale):
    return {"rotation": rotation, "translation": translation, "scale": [scale] * 3}


def wagon_item():
    # The same wagon, small enough for a hotbar slot, held hand or item frame.
    return {"parent": "carriages:item/wagon_body", "display": {
        "gui": pose([25, -60, 0], [-1.9, -2.3, 0], .49),
        "fixed": pose([12, -78, 0], [-2, -2.2, 0], .5),
        "ground": pose([0, 0, 0], [0, 1, 0], .32),
        "firstperson_righthand": pose([0, -26, 0], [0, .8, 0], .32),
        "thirdperson_righthand": pose([66, 0, 0], [0, 2.2, 0], .28),
    }}


def harness_item():
    # Open leather collar, twin cheek straps, bright keepers and a square buckle.
    m = Model("brown_terracotta")
    m.box("brown_terracotta", (0, .78, 0), (.55, .208, .19))
    for hand in (-1, 1):
        for x, y, length, angle, depth in ((.36, .61, .516, 38, .18),
                                           (.555, .111, .765, 12, .204),
                                           (.496, -.342, .48, -49, .186),
                                           (.356, -.65, .476, 14, .146)):
            m.box("brown_terracotta", (x * hand, y, 0), (.202, length, depth),
                  axis="z", angle=hand * angle)
        m.box("anvil", (.62 * hand, -.19, 0), (.298, .128, .245), axis="z", angle=hand * 12)
        m.box("copper_block", (.62 * hand, -.19, -.13), (.094, .094, .06), axis="z", angle=45)
        m.box("copper_block", (.497 * hand, .39, 0), (.245, .107, .241), axis="z", angle=hand * 12)
        m.box("iron_block", (hand * .19, -.45, -.132), (.071, .343, .077))
    m.box("black_terracotta", (0, -.45, 0), (.917, .211, .218))
    for y in (-.586, -.314):
        m.box("iron_block", (0, y, -.132), (.309, .071, .077))
    m.box("copper_block", (0, -.429, -.163), (.065, .221, .067))
    return m.model({
        "gui": pose([7, 12, -8], [0, 0, 0], 1),
        "ground": pose([80, 0, 0], [0, 2, 0], .48),
        "firstperson_righthand": pose([0, -33, 13], [1, 1, 0], .65),
        "thirdperson_righthand": pose([0, 84, -20], [0, 2, 0], .55),
    })


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False).encode()


def archive(index_name, index, assets):
    # STORED, fixed Unix metadata and ordered entries: no time or zlib dependency.
    data = io.BytesIO()
    with ZipFile(data, "w") as out:
        for path, payload in [(index_name, encode(index)), *assets.items()]:
            entry = ZipInfo(path, (2000, 1, 1, 0, 0, 0))
            entry.create_system = 3
            entry.external_attr = 0o100644 << 16
            out.writestr(entry, payload)
    return data.getvalue()


def packs():
    models = {"harness": harness_item(), "wagon": wagon_item(), "wagon_body": wagon_body()}
    assets = {}
    for name, geometry in models.items():
        assets[f"assets/carriages/items/{name}.json"] = encode({
            "model": {"type": "minecraft:model", "model": f"carriages:item/{name}"},
        })
        assets[f"assets/carriages/models/item/{name}.json"] = encode(geometry)
    pack = {"pack": {"description": "Carriages | Oak wagon and leather harness",
                     "min_format": [97, 1], "max_format": [97, 1]}}
    loader = {
        "schema": 2,
        "items": [{"id": "carriages:" + key, "base_item": carrier, "name": title}
                  for key, (carrier, title) in ITEMS.items()],
        "assets": [{"id": "carriages:" + path.removeprefix("assets/carriages/").removesuffix(".json").replace("/", "_"),
                    "path": path, "size_bytes": len(data), "sha256": hashlib.sha256(data).hexdigest()}
                   for path, data in assets.items()],
    }
    return (archive("pack.mcmeta", pack, assets), archive("krasnokamen-client.json", loader, assets),
            ["carriages:" + key for key in models])


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--output-dir", required=True, type=Path, help="carriages plugin directory")
    parser.add_argument("--url", default="http://127.0.0.1:8000/carriages.zip", help="client-reachable Java pack URL")
    args = parser.parse_args()
    pack, loader, ids = packs()
    source = Path(__file__).with_name("plugin.toml")
    manifest = source.read_text(encoding="utf-8")
    bundle, = tomllib.loads(manifest)["client"]["bundles"]
    digest = hashlib.sha256(loader).hexdigest()
    if (bundle["size_bytes"], bundle["sha256"]) != (len(loader), digest):
        parser.error(f'update the {bundle["artifact"]} pin in {source}: size_bytes = {len(loader)}, sha256 = "{digest}"')
    dest = args.output_dir
    dest.mkdir(parents=True, exist_ok=True)
    (dest / "carriages.zip").write_bytes(pack)
    (dest / bundle["artifact"]).write_bytes(loader)
    if source.resolve() != (dest / "plugin.toml").resolve():
        (dest / "plugin.toml").write_text(manifest, encoding="utf-8")
    print("[resource_pack]")
    print("url =", json.dumps(args.url))
    print(f'sha1 = "{hashlib.sha1(pack).hexdigest()}"')
    print("required = true")
    print("item_models =", json.dumps(ids))


if __name__ == "__main__":
    main()
