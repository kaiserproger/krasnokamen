#!/usr/bin/env python3
"""Evaluate a Klienten rig JSON's rest-pose extents with the client's bone convention.

Evidence for MODEL-OPUS-10-HOGLIN / -STRIDER: the numbers the two scene checks assert are the
vanilla 26.3 cube list evaluated here, not a spread measured between two runs.

Convention (src/entities/krasnokamen_models.rs module docs, src/entities/resources.rs::transform):
lengths are pixels, +Y points down, feet at y = 24; a bone pivot is relative to its parent, a cube
origin relative to its owning bone's pivot; bone rotation is applied Z then Y then X about the
pivot. A cube's eight inflated corners define its extent; the client emits six quads per cube
regardless of any `faces` UV override, so a rig's index count is 36 * cubes.

Usage: python3 receipts/RigHoof/vanilla-26.3-rig-extents.py <rig.json> [...]
"""
import json
import math
import sys


def mul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(4)) for j in range(4)] for i in range(4)]


def translation(v):
    return [[1, 0, 0, v[0]], [0, 1, 0, v[1]], [0, 0, 1, v[2]], [0, 0, 0, 1]]


def rotation_z(a):
    c, s = math.cos(a), math.sin(a)
    return [[c, -s, 0, 0], [s, c, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]


def rotation_y(a):
    c, s = math.cos(a), math.sin(a)
    return [[c, 0, s, 0], [0, 1, 0, 0], [-s, 0, c, 0], [0, 0, 0, 1]]


def rotation_x(a):
    c, s = math.cos(a), math.sin(a)
    return [[1, 0, 0, 0], [0, c, -s, 0], [0, s, c, 0], [0, 0, 0, 1]]


def bone_matrix(pivot, rotation, scale):
    r = [math.radians(value) for value in rotation]
    scale_matrix = [[scale[0], 0, 0, 0], [0, scale[1], 0, 0], [0, 0, scale[2], 0], [0, 0, 0, 1]]
    return mul(translation([float(v) for v in pivot]),
               mul(rotation_z(r[2]), mul(rotation_y(r[1]), mul(rotation_x(r[0]), scale_matrix))))


def apply(matrix, point):
    return [sum(matrix[i][k] * point[k] for k in range(3)) + matrix[i][3] for i in range(3)]


IDENTITY = [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]


def extents(model):
    low, high = [1e9] * 3, [-1e9] * 3

    def walk(bone, parent):
        nonlocal low, high
        world = mul(parent, bone_matrix(bone.get("pivot", [0, 0, 0]), bone.get("rotation", [0, 0, 0]),
                                        bone.get("scale", [1, 1, 1])))
        for cube in bone.get("cubes", []):
            ox, oy, oz = cube["origin"]
            w, h, d = cube["size"]
            i = float(cube.get("inflate", 0.0))
            for x in (ox - i, ox + w + i):
                for y in (oy - i, oy + h + i):
                    for z in (oz - i, oz + d + i):
                        point = apply(world, [x, y, z])
                        for axis in range(3):
                            low[axis] = min(low[axis], point[axis])
                            high[axis] = max(high[axis], point[axis])
        for child in bone.get("bones", []):
            walk(child, world)

    for bone in model["bones"]:
        walk(bone, IDENTITY)
    return low, high


def count_cubes(bone):
    return len(bone.get("cubes", [])) + sum(count_cubes(child) for child in bone.get("bones", []))


def main(paths):
    for path in paths:
        model = json.load(open(path))
        low, high = extents(model)
        cubes = sum(count_cubes(bone) for bone in model["bones"])
        span = [high[axis] - low[axis] for axis in range(3)]
        print(f"{path}: cubes={cubes} indices={cubes * 36} quads={cubes * 6}")
        print(f"  px  x={span[0]:.4f} y={span[1]:.4f} z={span[2]:.4f}")
        print(f"  blocks x={span[0] / 16:.4f} y={span[1] / 16:.4f} z={span[2] / 16:.4f}")


if __name__ == "__main__":
    main(sys.argv[1:])
