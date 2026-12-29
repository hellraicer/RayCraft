#!/usr/bin/env python3
"""Synthetic example data for read contract v1 as fixed in 20_lesevertrag_v1.md.

Corrected copy of uebergabe/ai_plugin_beispiele (that folder stays unchanged):
no meshSha256/geometryStale, analysis always null, vertexCount may be null,
geometryReduced/originalTriangleCount/unbakedModifiers/resinProfileId per
model, supports, printer.profileId, resin lift values, hostSessionId, only
space "model". A fourth, hidden model tests includeHidden.

Run:  python -I make_read_data.py [target]   (default: this script's folder)
Standard library only. expected_values.json is computed here, independently of
the Rust code, and checked against the hand-computed values of the old set.
"""
import hashlib
import json
import math
import struct
import sys
from pathlib import Path

OUT = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).resolve().parent
MAX_CHUNK = 64 * 1024 * 1024 - 1
SCENE_REVISION = 42

BOX_TRIS = [(0, 2, 1), (0, 3, 2), (4, 5, 6), (4, 6, 7), (0, 1, 5), (0, 5, 4),
            (3, 7, 6), (3, 6, 2), (0, 4, 7), (0, 7, 3), (1, 2, 6), (1, 6, 5)]
TETRA_TRIS = [(0, 2, 1), (0, 1, 3), (0, 3, 2), (1, 2, 3)]


def box(sx, sy, sz):
    return [(0, 0, 0), (sx, 0, 0), (sx, sy, 0), (0, sy, 0),
            (0, 0, sz), (sx, 0, sz), (sx, sy, sz), (0, sy, sz)]


def mat_mul(a, b):
    return [[sum(a[r][k] * b[k][c] for k in range(4)) for c in range(4)] for r in range(4)]


def model_to_world(pos, rot, scale, center):
    cx, sx = math.cos(rot[0]), math.sin(rot[0])
    cy, sy = math.cos(rot[1]), math.sin(rot[1])
    cz, sz = math.cos(rot[2]), math.sin(rot[2])
    rx = [[1, 0, 0, 0], [0, cx, -sx, 0], [0, sx, cx, 0], [0, 0, 0, 1]]
    ry = [[cy, 0, sy, 0], [0, 1, 0, 0], [-sy, 0, cy, 0], [0, 0, 0, 1]]
    rz = [[cz, -sz, 0, 0], [sz, cz, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]
    s = [[scale[0], 0, 0, 0], [0, scale[1], 0, 0], [0, 0, scale[2], 0], [0, 0, 0, 1]]
    t = [[1, 0, 0, pos[0]], [0, 1, 0, pos[1]], [0, 0, 1, pos[2]], [0, 0, 0, 1]]
    tc = [[1, 0, 0, -center[0]], [0, 1, 0, -center[1]], [0, 0, 1, -center[2]], [0, 0, 0, 1]]
    m = mat_mul(t, mat_mul(rz, mat_mul(ry, mat_mul(rx, mat_mul(s, tc)))))
    return [round(m[r][c], 9) + 0.0 for c in range(4) for r in range(4)]


def apply(m, v):
    x, y, z = v
    return (m[0] * x + m[4] * y + m[8] * z + m[12],
            m[1] * x + m[5] * y + m[9] * z + m[13],
            m[2] * x + m[6] * y + m[10] * z + m[14])


def signed_volume(verts, tris):
    total = 0.0
    for a, b, c in tris:
        (ax, ay, az), (bx, by, bz), (cx, cy, cz) = verts[a], verts[b], verts[c]
        total += ax * (by * cz - bz * cy) - ay * (bx * cz - bz * cx) + az * (bx * cy - by * cx)
    return total / 6.0


def topology(tris, vertex_count):
    directed = {}
    undirected = {}
    for t in tris:
        for k in range(3):
            a, b = t[k], t[(k + 1) % 3]
            directed[(a, b)] = directed.get((a, b), 0) + 1
            key = (min(a, b), max(a, b))
            undirected[key] = undirected.get(key, 0) + 1
    boundary = [e for e, n in undirected.items() if n == 1]
    non_manifold = sum(1 for n in undirected.values() if n > 2)
    inconsistent = sum(1 for (a, b), n in directed.items() if n > 1 or
                       (undirected[(min(a, b), max(a, b))] == 2 and (b, a) not in directed))
    # boundary loops: components of the boundary edge graph
    parent = list(range(vertex_count))

    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]
            x = parent[x]
        return x
    for a, b in boundary:
        parent[find(a)] = find(b)
    loops = len({find(a) for e in boundary for a in e})
    parent = list(range(vertex_count))
    for t in tris:
        parent[find(t[0])] = find(t[1])
        parent[find(t[1])] = find(t[2])
    components = len({find(v) for t in tris for v in t})
    return len(boundary), loops, non_manifold, inconsistent, components


def bbox(points):
    return {"min": [round(min(p[i] for p in points), 10) + 0.0 for i in range(3)],
            "max": [round(max(p[i] for p in points), 10) + 0.0 for i in range(3)]}


MODELS = [
    dict(modelId="m-0001-box", name="synthetic_box_20x10x4", file="box_closed", verts=box(20, 10, 4),
         tris=BOX_TRIS, plateId="p-1", positionMm=[10.0, -5.0, 12.0], rotationRad=[math.pi / 2, 0.0, math.pi / 6],
         scale=[1.0, 1.0, 2.0], centerOffsetMm=[10.0, 5.0, 2.0], geometryRevision=3, maxChunkBytes=None,
         visible=True, sceneVertexCount=True, geometryReduced=False, originalTriangleCount=12,
         unbakedModifiers=False, resinProfileId=None),
    dict(modelId="m-0002-openbox", name="synthetic_cube_10_open_top_triangle", file="box_open", verts=box(10, 10, 10),
         tris=[t for t in BOX_TRIS if t != (4, 5, 6)], plateId="p-1", positionMm=[-40.0, 10.0, 5.0],
         rotationRad=[0.0, 0.0, 0.0], scale=[1.0, 1.0, 1.0], centerOffsetMm=[5.0, 5.0, 5.0], geometryRevision=1,
         maxChunkBytes=128, visible=True, sceneVertexCount=True, geometryReduced=False, originalTriangleCount=11,
         unbakedModifiers=True, resinProfileId=None),
    dict(modelId="m-0003-mirrored", name="synthetic_box_6x4x2_mirrored_x", file="box_mirrored", verts=box(6, 4, 2),
         tris=BOX_TRIS, plateId="p-2", positionMm=[180.0, 20.0, 1.0], rotationRad=[0.0, 0.0, math.pi / 2],
         scale=[-1.0, 1.0, 1.0], centerOffsetMm=[3.0, 2.0, 1.0], geometryRevision=7, maxChunkBytes=None,
         visible=True, sceneVertexCount=False, geometryReduced=False, originalTriangleCount=12,
         unbakedModifiers=False, resinProfileId=None),
    dict(modelId="m-0004-hidden", name="synthetic_tetra_6_hidden_reduced", file="tetra_hidden",
         verts=[(0, 0, 0), (6, 0, 0), (0, 6, 0), (0, 0, 6)], tris=TETRA_TRIS, plateId="p-2",
         positionMm=[160.0, -20.0, 1.5], rotationRad=[0.0, 0.0, 0.0], scale=[1.0, 1.0, 1.0],
         centerOffsetMm=[1.5, 1.5, 1.5], geometryRevision=2, maxChunkBytes=None, visible=False,
         sceneVertexCount=True, geometryReduced=True, originalTriangleCount=8, unbakedModifiers=False,
         resinProfileId="synthetic.resin-tough"),
]

# Hand-computed values of the old set (ai_plugin_beispiele/expected_values.json).
HAND = {
    "m-0001-box": {"bboxWorldMm": [[-0.6602540378, -13.4641016151, 7.0], [20.6602540378, 3.4641016151, 17.0]],
                   "signedVolumeWorldMm3": 1600.0},
    "m-0002-openbox": {"bboxWorldMm": [[-45, 5, 0], [-35, 15, 10]], "signedVolumeWorldMm3": 833.3333333333},
    "m-0003-mirrored": {"bboxWorldMm": [[178, 17, 0], [182, 23, 2]], "signedVolumeWorldMm3": 48.0},
}


def write_json(name, obj):
    (OUT / name).write_text(json.dumps(obj, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("*.bin"):
        old.unlink()
    w, d = 7680 * 18 / 1000, 4320 * 18 / 1000
    plates = []
    for k, (pid, dx) in enumerate([("p-1", 0.0), ("p-2", 150.0)]):
        plates.append({"plateId": pid, "index": k, "offsetMm": [dx, 0.0],
                       "boundsMm": {"min": [round(-w / 2 + dx, 6), round(-d / 2, 6)],
                                    "max": [round(w / 2 + dx, 6), round(d / 2, 6)]}})
    plate_by_id = {p["plateId"]: p for p in plates}
    scene_models, expected = [], {}
    for i, m in enumerate(MODELS):
        matrix = model_to_world(m["positionMm"], m["rotationRad"], m["scale"], m["centerOffsetMm"])
        pos = b"".join(struct.pack("<3f", *v) for v in m["verts"])
        idx = b"".join(struct.pack("<3I", *t) for t in m["tris"])
        blob = pos + idx
        limit = min(m["maxChunkBytes"] or MAX_CHUNK, MAX_CHUNK)
        chunks = []
        for k, off in enumerate(range(0, len(blob), limit)):
            part = blob[off:off + limit]
            fname = f"{m['file']}.chunk{k}.bin"
            (OUT / fname).write_bytes(part)
            chunks.append({"chunkIndex": k, "byteOffset": off, "byteLength": len(part),
                           "sha256": hashlib.sha256(part).hexdigest(), "bulkFile": fname})
        mirrored = (m["scale"][0] * m["scale"][1] * m["scale"][2]) < 0
        transform = {"positionMm": m["positionMm"], "rotationRad": [round(v, 12) for v in m["rotationRad"]],
                     "rotationConvention": "extrinsic-xyz", "scale": m["scale"],
                     "centerOffsetMm": m["centerOffsetMm"], "modelToWorld": matrix,
                     "matrixOrder": "column-major", "mirrored": mirrored}
        scene_models.append({
            "modelId": m["modelId"], "name": m["name"], "visible": m["visible"], "plateId": m["plateId"],
            "geometryRevision": m["geometryRevision"],
            "vertexCount": len(m["verts"]) if m["sceneVertexCount"] else None,
            "triangleCount": len(m["tris"]), "geometryReduced": m["geometryReduced"],
            "originalTriangleCount": m["originalTriangleCount"], "unbakedModifiers": m["unbakedModifiers"],
            "resinProfileId": m["resinProfileId"], "transform": transform, "analysis": None})
        req = {"type": "meshRead", "id": 100 + i, "contract": "raycraft.meshRead", "contractVersion": 1,
               "modelId": m["modelId"], "sceneRevision": SCENE_REVISION, "space": "model"}
        if m["maxChunkBytes"]:
            req["maxChunkBytes"] = m["maxChunkBytes"]
        write_json(f"mesh_read_request_{i + 1}.json", req)
        write_json(f"mesh_read_response_{i + 1}.json", {
            "type": "meshReadResult", "id": 100 + i, "contract": "raycraft.meshRead", "contractVersion": 1,
            "modelId": m["modelId"], "sceneRevision": SCENE_REVISION, "geometryRevision": m["geometryRevision"],
            "space": "model", "units": "mm", "byteOrder": "little-endian",
            "vertexCount": len(m["verts"]), "triangleCount": len(m["tris"]),
            "positions": {"dtype": "f32", "components": 3, "byteOffset": 0, "byteLength": len(pos)},
            "indices": {"dtype": "u32", "components": 3, "byteOffset": len(pos), "byteLength": len(idx)},
            "bulkBytes": len(blob), "bulkSha256": hashlib.sha256(blob).hexdigest(),
            "chunkCount": len(chunks), "chunks": chunks})
        # No "transform": RayCraft does not send it (positions are model space;
        # the scene model's transform places them). See read::mesh_read_header.

        world = [apply(matrix, v) for v in m["verts"]]
        world_tris = [(a, c, b) for a, b, c in m["tris"]] if mirrored else m["tris"]
        plate = plate_by_id[m["plateId"]]
        dx, dy = plate["offsetMm"]
        local = [(x - dx, y - dy, z) for x, y, z in world]
        bw = bbox(world)
        inside = (bw["min"][0] >= plate["boundsMm"]["min"][0] - 1e-9 and bw["max"][0] <= plate["boundsMm"]["max"][0] + 1e-9
                  and bw["min"][1] >= plate["boundsMm"]["min"][1] - 1e-9 and bw["max"][1] <= plate["boundsMm"]["max"][1] + 1e-9
                  and bw["min"][2] >= -1e-9 and bw["max"][2] <= 160.0)
        boundary, loops, non_manifold, inconsistent, components = topology(m["tris"], len(m["verts"]))
        entry = {"vertexCount": len(m["verts"]), "triangleCount": len(m["tris"]), "visible": m["visible"],
                 "bboxModelMm": bbox(m["verts"]),
                 "signedVolumeModelMm3": round(signed_volume(m["verts"], m["tris"]), 10),
                 "bboxWorldMm": bw, "bboxPlateLocalMm": bbox(local),
                 "signedVolumeWorldMm3": round(signed_volume(world, world_tris), 10),
                 "boundaryEdges": boundary, "boundaryLoops": loops, "nonManifoldEdges": non_manifold,
                 "inconsistentWindingEdges": inconsistent, "connectedComponents": components,
                 "isWatertight": boundary == 0 and non_manifold == 0, "insidePlate": inside,
                 "chunkCount": len(chunks)}
        if mirrored:
            entry["signedVolumeWorldRawIndicesMm3"] = round(signed_volume(world, m["tris"]), 10)
        expected[m["modelId"]] = entry
        hand = HAND.get(m["modelId"])
        if hand:
            for side, values in zip(("min", "max"), hand["bboxWorldMm"]):
                for a, b in zip(entry["bboxWorldMm"][side], values):
                    assert abs(a - b) < 1e-4, (m["modelId"], side, a, b)
            assert abs(entry["signedVolumeWorldMm3"] - hand["signedVolumeWorldMm3"]) < 1e-4, m["modelId"]

    write_json("scene_read_request.json",
               {"type": "sceneRead", "id": 1, "contract": "raycraft.sceneRead", "contractVersion": 1})
    write_json("scene_read_response.json", {
        "type": "sceneReadResult", "id": 1, "contract": "raycraft.sceneRead", "contractVersion": 1,
        "appVersion": "0.4.0-beta.10", "hostSessionId": "hs-synthetic-0001", "sceneRevision": SCENE_REVISION,
        "units": "mm", "coordinateSystem": "right-handed-z-up", "axes": {"x": "right", "y": "back", "z": "up"},
        "plateOriginMode": "center", "plates": plates,
        "printer": {"presetId": "synthetic.printer-8k", "profileId": "printer-profile-0001",
                    "display": {"resolutionX": 7680, "resolutionY": 4320, "mirrorX": False, "mirrorY": True,
                                "outputFormat": ".goo"},
                    "pixelSizeUm": {"x": 18.0, "y": 18.0},
                    "buildVolumeMm": {"width": 138.24, "depth": 77.76, "height": 160.0}},
        "resin": {"profileId": "synthetic.resin-standard", "name": "Synthetic Standard Grey", "brand": "Synthetic",
                  "resinFamily": "standard", "layerHeightMm": 0.05, "normalExposureSec": 2.2,
                  "bottomExposureSec": 25.0, "bottomLayerCount": 4,
                  "scaleCompensationPct": {"x": 0.0, "y": 0.0, "z": 0.0}, "bottomToleranceMm": 0.0,
                  "liftDistanceMm": 6.0, "liftSpeedMmMin": 60.0, "retractSpeedMmMin": 150.0},
        "supports": {"includedInMesh": False},
        "models": scene_models})
    write_json("mesh_read_request_unsupported.json",
               {"type": "meshRead", "id": 104, "contract": "raycraft.meshRead", "contractVersion": 2,
                "modelId": "m-0001-box", "sceneRevision": SCENE_REVISION, "space": "model"})
    write_json("job_request.json", {"type": "job", "id": 7, "jobId": "job-2026-12-28-0001", "kind": "analyze",
                                    "params": {"scope": {"kind": "all"}, "includeHidden": False}})
    write_json("job_done_example.json", {
        "type": "jobDone", "id": 7, "sceneRevision": 42,
        "summary": {"status": "partial", "code": None, "title": "3 von 3 Modellen geprüft (nur Szene)",
                    "message": "Ohne Netze nur Lage und Transformation geprüft.", "modelsTotal": 3,
                    "modelsProcessed": 3,
                    "warnings": [{"code": "geometry-unavailable", "message": "RayCraft liefert noch keine Netze.",
                                  "modelId": None}],
                    "resultId": "job-2026-12-28-0001"}})
    errors = [
        ("raycraft.meshRead", 100, "unknown-model", "model 'm-9999' is not in the scene", False, {}),
        ("raycraft.meshRead", 101, "stale-revision", "scene changed since revision 42", True,
         {"currentSceneRevision": 43}),
        ("raycraft.meshRead", 102, "mesh-too-large", "mesh has 5000000000 vertices; u32 indices allow at most 4294967295",
         False, {"limitVertices": 4294967295}),
        ("raycraft.meshRead", 103, "not-permitted", "meshRead is not declared or not switched on for this plugin",
         False, {}),
        ("raycraft.meshRead", 104, "unsupported-contract-version",
         "request asked for raycraft.meshRead 2; host serves 1..1", False, {"supportedVersions": [1]}),
        ("raycraft.sceneRead", 1, "no-scene", "no scene is open", True, {}),
        ("raycraft.meshRead", 105, "geometry-pending", "a geometry bake is still running", True, {}),
        ("raycraft.meshRead", 106, "invalid-request", "space 'world' is not served in v1; ask for 'model'", False, {}),
        ("raycraft.sceneRead", 2, "internal", "the user interface did not answer within 15 s", True, {}),
    ]
    write_json("errors.json", [dict({"type": "readError", "id": i, "contract": c, "contractVersion": 1,
                                     "code": code, "message": msg, "retryable": r}, **extra)
                               for c, i, code, msg, r, extra in errors])
    write_json("dfplugin.synthetic.json", {
        "formatVersion": 1, "id": "example.raycraft-read", "name": "SYNTHETIC EXAMPLE - RayCraft read plugin",
        "version": "0.1.0", "vendor": {"name": "Example Vendor", "homepage": "https://example.invalid"},
        "minAppVersion": "0.4.0-beta.10", "capabilities": ["sceneRead"],
        "entry": {"kind": "process", "proto": 3, "transport": "pipe"},
        "publisher": {"key": "<base64 Ed25519 public key, 32 bytes - set by the packer>"},
        "payload": {"sha256": "<hex SHA-256 of payload.zip - set by the packer>", "bytes": 0},
        "hostApi": 1})
    write_json("expected_values.json", {
        "_comment": "Berechnet von make_read_data.py (unabhaengig vom Rust-Code), gegen die Handwerte des alten "
                    "Satzes geprueft. Toleranz 1e-4. Weltvolumen mit korrigiertem Umlaufsinn (mirrored: Index 2/3 "
                    "tauschen). plateLocal = Welt minus offsetMm.",
        "tolerance": 0.0001, "sceneRevision": SCENE_REVISION, "models": expected})
    print(f"geschrieben nach {OUT}")


if __name__ == "__main__":
    main()
