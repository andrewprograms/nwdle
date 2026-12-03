# NWD assembly inputs

This export of `{source_file}` contains {drawing_count} drawing roots and {surface_files} surface GLBs.

Read `drawings.json` for the drawing roots, source paths, surface file names and checksums. Load the GLBs into one scene at identity. Each file retains its root rotation and the original drawing placement. Surface vertices and translations use metres. The manifest records the source scale and up axis.

Join a surface node to `metadata.sqlite.surface_info` using its drawing ID and GLB node index. The view maps that node to its fragment, geometry definition, occurrence, GUID and material. The GLBs use a neutral inspection material. Use the material, appearance and asset tables for source appearance. Use `path_properties` and `path_links` for typed CAD properties and recorded hyperlinks.

`geometry.sqlite.vertex_data` stores local positions and normals as little-endian float32 triples, UVs as float32 pairs, colors as RGBA bytes and indices and strip lengths as little-endian uint32. Each numeric array is independently zlib compressed. Null index arrays indicate sequential indices. Alternate triangle-strip winding and skip triangles with repeated position indices. The geometry table and text data preserve line, point and annotation definitions.

`world_placement` stores one column-major matrix per fragment as sixteen little-endian float64 values in source units. Apply the matrix before mapping to the glTF frame. `views_and_sets.json` lists saved cameras and selection sets. Selection membership and per-path display overrides are in the metadata database. The source section tables retain the original on-disk payloads.

## Query the model

To look up a selected surface, bind its drawing ID and GLB node index in this query.

```sql
SELECT fragment_id, path_id, geometry_id, wire_id, name, class, guid, material_id
FROM surface_info
WHERE drawing_id = :drawing AND glb_node = :node;
```

To inspect an occurrence's properties, bind the returned path ID.

```sql
SELECT category, field, field_key, value_type, value
FROM path_properties
WHERE path_id = :path
ORDER BY slot, field;
```

`property_fields.csv` inventories stored fields. Its row counts refer to deduplicated attributes, which multiple occurrences can share. `source_links.csv` lists hyperlink targets with counts of distinct model paths. `equipment_tag_candidates.csv` reports direct CAD evidence and tagged surfaces. Tag classification uses explicit AutoCAD Tag fields and equipment or instrument identifiers in drawing names and layers. It retains placeholders separately. `tag_context.evidence_path` identifies the closest ancestor that supplied a candidate.

Use `material_asset.files_json` to find recorded or embedded texture references. Use `text_data.style_index` with `text_style.style_index` to recover annotation fonts. The metadata database exposes native display flag bytes through `display_override_bytes`. For saved searches, the assembly table represents a serialized slash root locator with the integer 47. Refer to the original selection section to distinguish that locator from a stored occurrence number.

`manifest.json` records source identity, file hashes, table counts and SQLite integrity results. `geometry.sqlite.original_geometry` retains the geometry payload. `metadata.sqlite.source_section` records every directory entry's offset, storage flags and size and retains the other payloads. These sections also preserve native data beyond the normalized tables, including full saved view state, lights and clash data when present.
