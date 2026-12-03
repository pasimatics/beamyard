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
| `ObjectKind::Group` | `MvrObjectKind::GroupObject` with `children` (child matrix = `parent_world.inverse() * child_world`), or skip and export children flat |
| `Transform` (world, m) | `Affine3A::from_scale_rotation_translation(scale, rotation, translation)` (relative to the MVR parent) |

Fixture model geometry comes from the GDTF itself, so fixtures need no
`Geometry3D`.
