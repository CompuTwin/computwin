# NVIDIA NVL72 reference models

These original Blender meshes reproduce the visible rack organization in public
NVIDIA diagrams. They are visualization assets with simplified mechanical detail.
The repository ships GLBs; the generator can also save editable `.blend` scenes.

## Source record (reviewed 2026-09-27)

| Family / feature | Primary reference | What the model takes from it |
| --- | --- | --- |
| GB200 and GB300 NVL72 | [DGX rack hardware guide](https://docs.nvidia.com/dgx/dgxgb200-user-guide/hardware.html) | Front and rear assemblies; compute tray faces; NVLink cartridges, manifolds, busbars; distinct GB200 grille and GB300 switch faces. |
| GB200 / GB300 elevation | [Mission Control rack position table](https://docs.nvidia.com/mission-control/docs/rack-bring-up-install/2.0.0/config-for-provisioning/manual-addition-gb200-rack-entries.html) | Compute at U11–18 and U28–37; NVLink at U19–27; power at U6–9 and U39–42; management at U44–45. |
| MGX enclosure envelope | [OCP / Cheval MGX rack](https://www.opencompute.org/products/525/cheval-group-open-rack-v3-nvidia-mgx-rack-for-gb200-nvl72) | 600 mm wide, 2236 mm high, 1068 mm base depth plus 132 mm rear extension. |
| Vera Rubin NVL72 | [NVIDIA Vera Rubin POD, figures 2, 6 and 7](https://developer.nvidia.com/blog/?p=113993) | 18 compute trays, 9 NVLink trays, four rear cartridge columns, fanless modular compute front, cooling manifolds and liquid-cooled busbars. |
| Shared MGX footprint | [NVIDIA MGX / OCP update](https://blogs.nvidia.com/blog/gigawatt-ai-factories-ocp-vera-rubin/) | GB200, GB300 and Vera Rubin use the MGX rack family. |

Diagrams inspected:

- [GB200 front](https://docs.nvidia.com/dgx/dgxgb200-user-guide/_images/hardware-rack-configuration.png)
- [GB300 front](https://docs.nvidia.com/dgx/dgxgb200-user-guide/_images/hardware-rack-configuration-gb300.png)
- [GB300 rear](https://docs.nvidia.com/dgx/dgxgb200-user-guide/_images/hardware-rack-rear-gb300.png)
- [GB300 compute face](https://docs.nvidia.com/dgx/dgxgb200-user-guide/_images/hardware-compute-tray-front-gb300.png)
- [Vera Rubin front](https://developer-blogs.nvidia.com/wp-content/uploads/2026/03/nvidia-vera-rubin-nvl72-rack-1.webp)

## What remains approximate

The Cheval measurement describes one MGX enclosure. The GB300 and Vera Rubin
assets use that shared review envelope; an installed OEM enclosure may differ.
Tray depths, rail offsets, bezels, surface finishes, connector recesses and cooling
fittings are simplified visual proportions. Decorative sockets have no graph IDs.
The compute tray envelope is 19-inch × 1RU × 0.83 m; only the first two dimensions
are established form-factor dimensions here.

For Vera Rubin, public sources establish the 18/9 compute/switch population and
MGX features. Exact RU locations and support equipment population were not
verified. Its review assembly uses the GB rack's 48U spacing, eight power shelves
and two management trays as explicit visual assumptions. The manifest and GLB
extras record `elevation_basis=diagram_proportions_not_verified_ru_positions`
and `support_population_verified=false`. This model covers Vera Rubin NVL72;
a standalone Vera CPU rack has a different population and stays generic.

## Runtime contract

Each populated rack has a `reference_population` node containing its compute,
NVLink, power, management and blanking meshes. Named empty nodes retain each
reference slot's position. The native viewer omits this node and renders the
actual engine devices using separate family-specific compute tray meshes.
Positioned physical NVSwitch trays also use separate family-specific NVLink
meshes. The default cable view continues to omit the dense internal NVLink wiring.
Decorative `illustrative_ports` are also omitted. Cabinet bounds and every live
device position, height, ID, cable endpoint and inventory count stay unchanged.

Family selection uses explicit rack `rack_type` / `template` aliases, or a full
population of 18 recognized 1U compute components in one rack. It never uses the
design filename or a rack's opaque ID. Mixed-family and unidentified enclosures
retain the generic cabinet. A recognized compute tray can still receive its
family mesh inside a generic cabinet.

Explicit rack aliases include `gb200_nvl72`, `gb300_nvl72` / `gb300_nvl72_su`,
and `vera_rubin_nvl72` / `vr200_nvl72`. Existing generated component names such as
`gb200_tray_s0_0`, `gb300_nvl_compute_tray_s0_0`, and
`vera_rubin_compute_tray_0` are recognized. The compact Inspector's More properties
section names the selected visual family.

The standard GB200/GB300 reference intents now author bottom-up RU positions:
eight compute trays at U11–18, nine NVLink trays at U19–27, and ten compute trays
at U28–37. Their engine layout and cable endpoints use those same positions.
Custom designs keep their authored elevations. In particular, the single-hall
LC breakout study adds an 18U panel inside the compute rack and is not a standard
NVL72 physical assembly; it cannot fit this elevation without redesigning its
panel placement. Customer evaluation layouts also remain unchanged.

NVIDIA updated the original Vera Rubin NVL144 branding to Vera Rubin NVL72
([naming update](https://blogs.nvidia.com/blog/gigawatt-ai-factories-ocp-vera-rubin/)).
Kyber NVL144 and NVL144 CPX are different designs; this asset profile does not
claim to implement them. Vera Rubin's exact RU assumptions remain listed above.

## Generate and inspect

```sh
/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup \
  --python graphics/blender/generate_assets.py -- \
  --blend-output /tmp/racktwin-nvidia-racks/blends
python3 graphics/blender/validate_assets.py
/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup \
  --python graphics/blender/preview_nvidia_racks.py -- \
  --output /tmp/racktwin-nvidia-racks
```

The review imports the exported GLBs, renders front/rear contact sheets and saves
`nvidia-reference-racks.blend`. There are no redistributed vendor photos, CAD
files, textures, fonts or logos in these assets. Source code, mesh topology and
materials were authored for RackTwin under its Apache-2.0 license.
