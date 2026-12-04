# MVR export (`by-gdtf::mvr_write`, `by-gdtf::glb`)

`MvrWriter` writes an `.mvr` archive (DIN SPEC 15801, version 1.6):
`GeneralSceneDescription.xml` + embedded `.gdtf` files + mesh resources.
It uses the same plain structs the importer produces (`MvrLayer`,
`MvrObject`, `MvrFixture`, `MvrAddress`, `Geometry3D`, `Symdef`) and does not
depend on `by-core`'s scene or `by-library`.

- Matrices: `Affine3A` in meters, written as
  `{ux,uy,uz}{vx,vy,vz}{wx,wy,wz}{ox,oy,oz}` with the offset in mm
  (`format_mvr_matrix`). Child matrices are relative to the parent.
- UUIDs: strings; `format_uuid(u128)` gives the usual
  `XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX` form (`ObjectId.0.as_u128()`).
- Fixtures: `Matrix, Classing, GDTFSpec, GDTFMode, Focus, Position,
  FixtureID, FixtureIDNumeric, UnitNumber (default 0), Addresses (absolute,
  break attribute), Color (CIE x,y,Y), CustomId, ChildList`.
- Truss / SceneObject / Support / VideoScreen / Projector always get a
  `<Geometries>` element (`Geometry3D fileName`, `Symbol`).
- `add_gdtf(name, bytes)` embeds a GDTF and returns the `GDTFSpec` (file
  name with `.gdtf`). `add_glb_mesh(file, &[GlbMesh])` writes a glTF binary
  (positions, optional normals, u32 indices, optional base colour) and
  returns a `Geometry3D`. Input meshes are Z-up (Beamyard core); the glb is
  written Y-up as glTF requires (`(x, y, z) → (x, z, -y)`).
- `MvrScene::to_bytes()` / `to_description_xml()` re-export an imported
  scene (round-trip tested with the reader).

## Mapping a Beamyard scene (for by-app)
Beamyard transforms are world transforms (parents only group), so export
flat or keep groups with relative matrices:

| Beamyard | MVR |
|---|---|
| one export | `MvrWriter::new("Beamyard", version)`, one `MvrLayer` ("Beamyard", fresh or project UUID) |
| `ObjectKind::Fixture { fixture_type, mode, address, fid }` | `MvrObject::fixture(name, format_uuid(id), matrix, spec, mode, MvrFixture { addresses: address.map(\|a\| MvrAddress::from_dmx_address(a, 0)), fixture_id: fid.to_string(), fixture_id_numeric: fid, unit_number: Some(0), .. })`; `spec = writer.add_gdtf("<Manufacturer>@<Name>", gdtf_bytes)` once per fixture type (library `.gdtf` bytes) |
| `ObjectKind::LibraryItem { item }` | `MvrObject::new(Truss` for `truss/*` items, else `SceneObject`, …)` + `writer.add_glb_mesh("<item-id with / → _>.glb", &[GlbMesh { positions, normals, indices, color }])` once per item (from `by_library` `MeshData`), referenced via `with_geometry(file)` / pushing the returned `Geometry3D` |
| `ObjectKind::Mesh { resource }` | `MvrObject::new(SceneObject, …)` + `writer.add_file("<resource file name>", project.resources[resource])` (already a `.glb` in meters), referenced via `with_geometry(file)` |
| `ObjectKind::Group` | `MvrObjectKind::GroupObject` with `children` (child matrix = `parent_world.inverse() * child_world`), or skip and export children flat |
| `Transform` (world, m) | `Affine3A::from_scale_rotation_translation(scale, rotation, translation)` (relative to the MVR parent) |

Fixture model geometry comes from the GDTF itself, so fixtures need no
`Geometry3D`.

## Model meshes (`by-gdtf::model_mesh`)

`ModelMesh` reads the triangle meshes of GDTF models and MVR geometry
files (pure Rust, wasm-compatible):

- **glTF binary** (`.glb`, GDTF 1.2 `models/gltf/`, MVR) via the `gltf`
  crate: default scene, node transforms applied, PBR base colour /
  metallic / roughness / emissive, embedded base-colour textures.
  glTF is Y-up and converted to core Z-up with `(x, y, z) → (x, −z, y)`.
  External `.gltf` buffers are not supported.
- **3DS** (`.3ds`, GDTF 1.0/1.1 `models/3ds/`, MVR): own chunk reader
  (`MAIN3DS → EDIT3DS → EDIT_OBJECT → OBJ_TRIMESH → TRI_VERTEXL /
  TRI_FACEL1`, face material groups, `MAT_ENTRY` diffuse colours).
  Z-up already; flat-shaded. `TRI_LOCAL` is parsed but not applied (3DS
  stores vertices in world space; the frame is only for the keyframer).

Units and placement:

- **GDTF**: `FixtureType::model_file` picks `models/gltf/<File>.glb`, then
  `gltf_low` / `gltf_high`, then `models/3ds/<File>.3ds` (+ `_low` /
  `_high`); SVGs are ignored. `FixtureType::model_mesh` scales the mesh
  about the geometry origin so its bounding box equals the Model's
  Length × Width × Height (X × Y × Z) — this also absorbs millimeter or
  inch files. If the per-axis ratios disagree by more than a factor of 2
  the dimensions are treated as unreliable and the median ratio is used
  uniformly. A glb whose raw axes match the dimensions clearly better than
  the Y-up-converted ones (a Z-up authored file) is kept unrotated.
- **MVR**: glTF in meters, 3DS in millimeters (`ModelMesh::from_mvr_file`);
  `Geometry3D` / `Symbol` matrices are applied when baking.

Import (`by-builder::mvr_import`): objects (scene objects, trusses,
supports, …) with readable `Geometry3D`s — direct or through `Symbol`s,
recursively — become `ObjectKind::Mesh { resource }`; all their files are
baked into one `.glb` (a single `.glb` without offset is kept verbatim) in
`MvrImport::resources` (`mvr/<name>.glb`, identical compositions share one
resource). Objects without readable meshes fall back to catalog matching /
placeholder boxes as before. The app stores the resources in
`Project::resources` (base64 in the `.byard` JSON; absent in older files)
and hands them to the renderer (`by_render::model::MeshResources`).

Rendering (`by-render::model`): converted meshes are cached per (fixture
type, GDTF document, model) and per (resource, generation). Fixture models
are attached to their geometry entity, so axes (pan/tilt) move them; a
model without a file or with an unreadable one falls back to the
procedural box/cylinder (one warning). With real models the lens disc is
drawn additively (only the glow is visible), so the model's own lens shows
while the fixture is dark.
