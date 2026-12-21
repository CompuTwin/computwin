# Asset origin

These thirteen GLB models contain original procedural geometry and materials from
[`graphics/blender/generate_assets.py`](../../../../graphics/blender/generate_assets.py).
They are distributed under the repository's
[Apache-2.0 license](../../../../LICENSE). No external models, image textures,
fonts, vendor logos, or third-party asset packs are embedded.

`manifest.json` records dimensions, coordinate convention, content hashes,
primitive-derived triangle counts, and placement hints. All models explicitly
declare **illustrative hardware**. Their decorative front panels are not an
authoritative source of port count, port identity, equipment measurements, or
catalog data. The device assets' `illustrative_ports` subtrees can be hidden or replaced
by a runtime layout based on the engine's actual data.

See the [pipeline instructions](../../../../graphics/blender/README.md) for
generation, independent GLB validation, byte-reproducibility checks, and a
Blender import/render inspection.

The NVIDIA rack models have independently removable `reference_population`
subtrees. [Source diagrams and approximation records](../../../../graphics/blender/NVIDIA_REFERENCES.md)
distinguish published features from review assumptions. These meshes were authored
locally; vendor photos and CAD assets are not redistributed.
