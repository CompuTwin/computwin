# Blender asset acceptance

This change introduces original, reproducible industrial equipment assets for the
native Godot viewer. It does not change the fabric engine or claim viewer feature
parity. Models use meters, centered horizontal origins at their lowest point,
Godot/glTF Y-up, and front faces toward Godot +Z.

Acceptance criteria and exact checks, recorded before implementation:

1. Four production GLB assets exist: an open-front rack, a 1U switch, a 2U
   server, and a 4U GPU server. Their metadata, bounds, mesh integrity, material
   configuration, primitive counts, and total size are verified without Blender:
   `python3 graphics/blender/validate_assets.py`.
2. A deterministic Blender script produces those files and the manifest from a
   factory-empty scene without external models, fonts, images, or network access:
   `/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/generate_assets.py`.
3. Regenerating into a separate directory preserves the GLB byte hashes and
   manifest content:
   `/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/generate_assets.py -- --output /tmp/racktwin-blender-repeat`
   followed by
   `python3 graphics/blender/validate_assets.py --compare /tmp/racktwin-blender-repeat`.
4. Blender can import the exported assets and render a contact sheet showing the
   rack structure and equipment faces:
   `/Applications/Blender.app/Contents/MacOS/Blender --background --factory-startup --python graphics/blender/preview_assets.py -- --output /tmp/racktwin-blender-contact-sheet.png`.
   Inspect that image for open-front visibility, proportion, legible geometry,
   and material response. The preview image is a review artifact, not a required
   checked-in texture.
5. Source files are syntactically valid and patches have no whitespace defects:
   `python3 -m py_compile graphics/blender/*.py` and `git diff --check`.

Baseline: the four production assets and asset manifest do not exist. The first
validation run must fail on missing production assets, not an invalid validator.

Scope limits: these are representative, generic equipment assets, not replicas
of any vendor's products. Dimensions and front-panel port details illustrate
the equipment class; graph data remains authoritative for actual ports,
equipment sizing, and cable endpoint placement. The full diagnostic corpus is
deferred by the user's existing instruction and is unrelated to static asset
generation.

## Recorded results

- Baseline-red: `python3 graphics/blender/validate_assets.py` exited 1 with
  `Missing production assets: rack_cabinet.glb, switch_1u.glb, server_2u.glb,
  gpu_server_4u.glb, manifest.json` before generation.
- Focused-green: generation under Blender 5.2.2 LTS exited 0 and the same
  validator passed all four actual GLBs. Triangle counts were 11,712 / 6,888 /
  7,964 / 5,516; draw primitive counts were 14 / 17 / 20 / 28. The four files
  total 1,028,744 bytes. There are no external geometry or texture resources.
- Composition: a separately started Blender process generated the files into
  `/tmp/racktwin-blender-repeat`; `validate_assets.py --compare` confirmed all
  four GLBs and `manifest.json` were byte-for-byte identical. The same command
  also reran the actual geometry/material/metadata/origin checks.
- Blender imported the final exported GLBs and rendered
  `/tmp/racktwin-blender-contact-sheet.png` at 1600×1120. Visual inspection
  confirmed complete framing, visible rack internals, distinctive equipment
  faces, coherent proportions, and readable material/edge detail. This is a
  Blender studio preview, not a claimed Godot application screenshot.
- `python3 -m py_compile graphics/blender/*.py` and `git diff --check` passed.
  No Rust or diagnostic behavior is modified by these asset files; the full
  public-core gate and diagnostic corpus were not run for this isolated asset
  work. Godot import/application integration is checked by the desktop-app
  workstream separately.


## NVIDIA NVL72 families (2026-09-27)

Acceptance was recorded before implementation in
`/tmp/racktwin-nvidia-racks-20260927/ACCEPTANCE.md`. The public source ledger is
[NVIDIA_REFERENCES.md](NVIDIA_REFERENCES.md).

- Three populated reference assemblies, three compute trays and three NVLink trays export
  with meter-based geometry, source metadata and independent reference populations.
- GB rack review populations use published RU positions; Vera Rubin's approximate
  positions and support equipment counts are labeled in the manifest.
- The durable `test_hardware_profiles.gd` regression checks selection, mixed/unknown
  fallback, exact source-rack metadata, authored position preservation and omitted
  reference equipment/ports. Its baseline failed nine requested-behavior assertions.
- `validate_assets.py` checks geometry, budgets, source metadata, all 37 reference
  slot anchors and the full manifest; `--compare` checks independent regeneration.
- `preview_nvidia_racks.py` imports the exported files for front and rear renders
  and an editable Blender review scene.
- Composition commands: `make test-desktop GODOT=/opt/homebrew/bin/godot` and
  `make test-docs-evidence`. This is an asset/client change with no engine or
  authored topology mutation. Native and command receipts belong in the task handoff.
