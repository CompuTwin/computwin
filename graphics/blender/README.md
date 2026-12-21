# RackTwin equipment assets

This pipeline builds original generic datacenter equipment and NVIDIA reference
rack models for the Godot desktop viewer. Blender is an authoring/build tool; end users only need the exported GLB
files that ship with the application. Geometry is generated locally from source;
no external textures, CAD meshes or fonts are bundled. NVIDIA-specific reference
sources and modeling limits are recorded in [NVIDIA_REFERENCES.md](NVIDIA_REFERENCES.md).

The visual target is manufactured equipment: restrained PBR metals, softened
chassis edges, mounting rails and screws, recessed connectors, caddies, fan
guards, cable channels, and small status lights. The rack front is open so the
viewer can inspect the equipment inside it.

## Generate and verify

Validated with Blender **5.2.2 LTS** and Python 3. These commands run from the
repository root. On other platforms, replace the macOS executable path with
`blender` or that installation's executable path.

```sh
/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/generate_assets.py
python3 graphics/blender/validate_assets.py

/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/generate_assets.py -- --output /tmp/racktwin-blender-repeat
python3 graphics/blender/validate_assets.py --compare /tmp/racktwin-blender-repeat

/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/preview_assets.py -- --output /tmp/racktwin-blender-contact-sheet.png
```

The default output is `apps/desktop/assets/models`. The generator uses a
factory-empty scene for each model and writes a manifest with content hashes.
The same Blender version produces byte-identical files across independently
started processes. Other Blender versions may change exporter serialization;
regenerate and validate as a reviewed asset update when upgrading Blender.

The standalone validator reads the actual GLB buffers, scene transforms,
triangles, materials, metadata, and mesh bounds. It checks finite coordinates,
index ranges, nominal dimensions, bottom-centered origins, embedded geometry,
opaque PBR materials, semantic components, illustrative port metadata, and the
10 MB total collection budget. The preview imports the **exported files**, not
the generator's in-memory objects, before rendering the review image.

## Coordinate and placement contract

| Model | Nominal width × height × depth (m) | Triangles | Draw primitives |
| --- | --- | ---: | ---: |
| `rack_cabinet.glb` | 0.6000 × 2.1000 × 1.1000 | 11,712 | 14 |
| `switch_1u.glb` | 0.4826 × 0.04445 × 0.4600 | 6,888 | 17 |
| `server_2u.glb` | 0.4826 × 0.08890 × 0.6500 | 7,964 | 20 |
| `gpu_server_4u.glb` | 0.4826 × 0.17780 × 0.8000 | 5,516 | 28 |

The four generic GLBs total approximately **1.03 MB**. Nine additional NVIDIA
rack/compute/NVLink assets keep the collection below **5.5 MB**. Populated
reference racks use at most 64 mesh primitives; their live cabinet subsets use
fewer than 24. See the manifest for current hashes and triangle counts.

The rack models include GB200 NVL72, GB300 NVL72 and Vera Rubin NVL72, each with
an independently removable reference population and separate compute and NVLink
tray assets. Run `preview_nvidia_racks.py` to inspect their exported front/rear views.
Use `generate_assets.py -- --blend-output /tmp/racktwin-blends` to save editable
Blender source scenes alongside the production GLB generation.

Decorative lid seams/vent markings
extend 0.04 mm beyond nominal height; the geometric check permits 0.2 mm of
tolerance. Equipment remains in real meters, not arbitrary editor units.

- Blender source coordinates: Z-up, front toward -Y.
- Exported glTF/Godot coordinates: Y-up, front toward +Z.
- Origin: horizontally centered at the bottom of the asset.
- A unit is `0.04445` m high; the 42U rack's first unit starts at Y=`0.155` m.
- To seat a device at one-based unit `u`, use
  `Y = 0.155 + (u - 1) * 0.04445` and `Z = 0.4705 - device_depth / 2` relative
  to the rack. `0.4705` is the front boundary of the grab handles; the mounting
  ear surfaces sit at the front rails.
- Rack mounting-hole columns sit at X=±`0.2326` m. The clear front opening is
  `0.450` m, with rear rails and vertical cable channels visible through the
  open sides.

These hints place the **illustrative** models. They must not replace actual
catalog measurements, graph placement, port identity, or the engine's physical
layout data. Scaling a generic illustration to an actual enclosure does not
make its decorative connectors catalog-accurate.

## Illustrative hardware and semantic nodes

All asset roots and manifest entries declare `illustrative_hardware=true`.
The switch has `modeled_port_count=32`. Its root contains a child named exactly
`illustrative_ports`, which owns all cage, socket, contact, and link-light
geometry. The application can hide that whole child when drawing actual
catalog-defined connectors or when an illustrative face would be misleading.
Do not map a graph's port numbers to these decorative sockets.

The 2U/4U assets similarly have an `illustrative_drives` child; the 4U asset has
an `illustrative_accelerators` child. Other named meshes group chassis, handles,
mounting hardware, fans, rails, power distribution, and cable management.
Geometry is batched by semantic part and material rather than exported as
hundreds of individual small objects.

Opaque metal, polymer, rubber, connector, and emissive materials use standard
glTF metallic/roughness PBR. No renderer-specific shader is required. Emissive
LEDs are restrained accents; scene lighting, anti-aliasing, exposure, shadows,
and optional ambient occlusion belong to the Godot application. Desktop
Forward+ is the primary quality target; web export is a later application
choice and is not validated by this pipeline.

## Provenance and scope

The script, materials, mesh topology, and generated GLBs were created for
RackTwin and are distributed under the repository's
[Apache-2.0 license](../../LICENSE). Blender is used only as a tool; none of its
stock assets are redistributed. NVIDIA product names identify the reference models. Their geometry was authored
from public diagrams with source records; vendor logos and asset libraries are
not included.

These assets are an initial reusable library, not a claim of a complete
hardware catalog or a photorealistic digital twin of a specific product.
They do not include LOD variants, animated service operations, doors, collision
shapes, or thermal/optical material measurements. Runtime mesh instancing,
visibility/LOD policies, accurate catalog geometry, and large-fabric frame-rate
measurements remain application work. The asset byte and primitive budgets are
verified; scene-level performance is not inferred from them.
