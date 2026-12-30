"""One-time mesh import. See assets/controller/CREDITS.md for the source.
Requires numpy and embreex, never used by Cargo or the running application.
"""
import hashlib
import json
from pathlib import Path
import struct
import sys
import zlib

import numpy as np
from embreex.mesh_construction import TriangleMesh
from embreex.rtcore_scene import EmbreeScene

OUT = Path(__file__).resolve().parents[1] / "assets" / "controller"
SHA256 = "57bd6b77ac30d5cac74869abb7e7a3f4a19542656fc1312617132c586cc73b11"
JOINTS = ["body", "button-triangle", "button-circle", "button-cross",
          "button-square", "dpad-up", "dpad-right", "dpad-down", "dpad-left",
          "l1", "r1", "l2", "r2", "stick-left", "stick-right", "ps",
          "mute", "create", "options", "touchpad"]
# Matches the normalized and integer vertex attributes in render.rs.
VERTEX = np.dtype([("pos_ao", "<i2", 4), ("normal", "i1", 4),
                   ("tangent", "i1", 4), ("uv", "<u2", 2), ("ids", "u1", 4)])


def ambient(positions, normals, tangents, triangles):
    """Cosine-weighted visibility, attenuated with distance. Ignore glass."""
    scene = EmbreeScene()
    geometry = TriangleMesh(scene, positions, triangles.astype(np.int32))
    bitangents = np.cross(normals, tangents)
    origins = positions + normals * .0012
    visibility = np.zeros(len(positions))
    rays = 192
    for i in range(rays):
        angle = i * 2.39996323
        r = (i + .5) / rays
        v = (tangents*np.cos(angle) + bitangents*np.sin(angle))*np.sqrt(r)
        v += normals * np.sqrt(1 - r)
        distance = scene.run(origins, v.astype('f'), query='DISTANCE')
        visibility += np.minimum(1, distance / .135) ** .65
    return visibility / rays


def fit_sticks(vertices, positions, normals):
    """Keep the sockets stationary and continue each dome under its bezel.

    The source is in the neutral pose. Its domes stop at the edge of the
    visible area and the cylindrical socket walls are part of the sticks.
    Work in the same coordinates as model.vert and the animation pivots.
    """
    joint, material = vertices["ids"][:, :2].T
    for side, stick, trim in [(-1, 13, 5), (1, 14, 6)]:
        p = positions * [430, -430, 430] + [-side * 136.59, -.55, -42]
        r = np.linalg.norm(p[:, :2], axis=1)
        joint[(joint == stick) & (r > 56.1)] = 0
        lip = (material == trim) & (r < 51) & (abs(p[:, 2] - 85) < .1)
        positions[lip, 2] = (62 + 42) / 430
        # Continue the existing spherical profile (91 unit radius) past
        # the aperture even at maximum tilt. No extra triangles or draws.
        for old, new in [(41.3, 46), (48.4, 59), (55.9, 73)]:
            ring = (joint == stick) & (abs(r - old) < .1) & (p[:, 2] < 91)
            assert ring.any()
            delta = p[ring, :2] * [1, -1] / r[ring, None]
            positions[ring, :2] += delta * (new - r[ring, None]) / 430
            height = np.sqrt(91**2 - new**2)
            positions[ring, 2] = (7 + height + 42) / 430
            normals[ring, :2] = delta * (new / 91)
            normals[ring, 2] = height / 91


def pack(source):
    raw = Path(source).read_bytes()
    if hashlib.sha256(raw).hexdigest() != SHA256:
        raise ValueError("Unexpected GLB version or content")
    n = struct.unpack_from("<I", raw, 12)[0]
    doc = json.loads(raw[20:20+n])
    blob = memoryview(raw)[28+n:]

    def buffer(i):
        b = doc["bufferViews"][i]
        start = b.get("byteOffset", 0)
        return blob[start:start+b["byteLength"]]

    def acc(i):
        a = doc["accessors"][i]
        ty = {5123: "<u2", 5125: "<u4", 5126: "<f4"}[a["componentType"]]
        width = {"SCALAR":1, "VEC2":2, "VEC3":3, "VEC4":4}[a["type"]]
        return np.frombuffer(buffer(a["bufferView"]), dtype=ty, count=a["count"] * width,
                             offset=a.get("byteOffset", 0)).reshape(a["count"], -1)

    OUT.mkdir(exist_ok=True, parents=True)
    # Copy original embedded PNG payloads byte for byte.
    for index, name in [(0, "shell"), (1, "shell-mr"), (3, "shell-n"),
                        (4, "controls"), (5, "controls-mr"), (6, "controls-n"),
                        (8, "rear-mr"), (9, "rear-n")]:
        (OUT / (name+".png")).write_bytes(buffer(doc["images"][index]["bufferView"]))

    groups = []
    for layer, mesh in enumerate(doc["meshes"]):
        seen = set()
        for p in mesh["primitives"]:
            name = doc["materials"][p["material"]]["name"]
            joint = JOINTS.index(name) if name in JOINTS else 0
            cap = 1 <= joint <= 8 and name not in seen
            seen.add(name)
            unique, ix = np.unique(acc(p["indices"]).ravel(), return_inverse=True)
            data = [acc(p["attributes"][k])[unique] for k in
                    ["POSITION", "NORMAL", "TANGENT", "TEXCOORD_0"]]
            groups.append((cap, ix.reshape(-1, 3), [joint, p["material"], layer, int(cap)], data))

    # Group caps last so all opaque parts share a draw call.
    groups.sort(key=lambda g: g[0])
    positions, normals, tangents, uv = [np.concatenate(a) for a in zip(*(g[3] for g in groups))]
    vertices = np.zeros(len(positions), dtype=VERTEX)
    offset = opaque = 0
    indices = []
    for cap, triangles, ids, data in groups:
        count = len(data[0])
        vertices["ids"][offset:offset+count] = ids
        indices.append(triangles + offset)
        offset += count
        if not cap:
            opaque += len(triangles)
    indices = np.concatenate(indices)
    assert offset < 65536 and indices.max() < offset
    fit_sticks(vertices, positions, normals)
    joints = vertices["ids"][:, 0][indices]
    assert (joints == joints[:, :1]).all()
    ao = ambient(positions, normals, tangents[:, :3], indices[:opaque])
    vertices["pos_ao"][:, :3] = np.rint(positions * 32767)
    vertices["pos_ao"][:, 3] = np.rint(ao * 32767)
    vertices["normal"][:, :3] = np.rint(normals * 127)
    vertices["tangent"] = np.rint(tangents * 127)
    vertices["uv"] = np.rint(uv * 65535)
    header = struct.pack("<III", len(vertices), 3 * opaque, indices.size)
    payload = header + vertices.tobytes() + indices.astype("<u2").tobytes()
    (OUT / "mesh.z").write_bytes(zlib.compress(payload, 9))
    print(len(vertices), "vertices,", len(indices), "triangles,", opaque, "opaque")


if __name__ == "__main__":
    pack(sys.argv[1])
