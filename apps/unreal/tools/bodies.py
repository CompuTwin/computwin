"""Prepare the repository's model-space Blender meshes for Unreal Interchange."""

import json
import struct
from pathlib import Path


def hardware_body(source: Path, output: Path) -> None:
    """Batch primitives into one reusable mesh. Never bake sample equipment."""
    data = source.read_bytes()
    magic, version, total, length, kind = struct.unpack_from("<4sIII4s", data)
    if (magic, version, total, kind) != (b"glTF", 2, len(data), b"JSON"):
        raise ValueError(f"Expected a glTF 2 binary asset at {source}")
    document = json.loads(data[20 : 20 + length])
    primitives = []

    def visit(index: int) -> None:
        node = document["nodes"][index]
        name = node.get("name", "")
        if name == "reference_population" or name.startswith("illustrative_ports"):
            return
        # The current generator stores vertices in the body frame. A new asset
        # with relative transforms must be baked before combining its meshes.
        if node.keys() & {"matrix", "translation", "rotation", "scale", "skin"}:
            raise ValueError(f"{source.name} needs transform baking for {name}")
        if "mesh" in node:
            primitives.extend(document["meshes"][node["mesh"]]["primitives"])
        for child in node.get("children", []):
            visit(child)

    for root in document["scenes"][document["scene"]]["nodes"]:
        visit(root)
    if not primitives:
        raise ValueError(f"Empty hardware body in {source}")
    primitives.sort(key=lambda primitive: primitive.get("material", -1))
    document.update(
        nodes=[dict(name=source.stem, mesh=0)],
        meshes=[dict(name=source.stem, primitives=primitives)],
        scenes=[dict(name=source.stem, nodes=[0])],
        scene=0,
    )
    body = json.dumps(document, separators=(",", ":")).encode()
    body += b" " * (-len(body) % 4)
    binary = data[20 + length :]
    header = struct.pack("<4sIII4s", magic, version, 20 + len(body) + len(binary), len(body), kind)
    output.write_bytes(header + body + binary)
