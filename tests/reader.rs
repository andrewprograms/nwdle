use flate2::{Compression as Deflate, write::ZlibEncoder};
use nwdle::{Compression, Document, Geometry, Limits, Result, export};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

#[derive(Default)]
struct Wire(Vec<u8>);
impl Wire {
    fn align(&mut self, n: usize) {
        self.0.resize(self.0.len().next_multiple_of(n), 0)
    }
    fn u32(&mut self, v: u32) {
        self.align(4);
        self.0.extend(v.to_le_bytes())
    }
    fn u64(&mut self, v: u64) {
        self.align(8);
        self.0.extend(v.to_le_bytes())
    }
    fn f32(&mut self, x: f32) {
        self.u32(x.to_bits())
    }
    fn f64(&mut self, x: f64) {
        self.u64(x.to_bits())
    }
    fn string(&mut self, s: &str) {
        self.u32(s.len() as u32 + 1);
        self.0.extend(s.as_bytes());
        self.0.push(0)
    }
}
fn zip(data: &[u8]) -> Vec<u8> {
    let mut z = ZlibEncoder::new(Vec::new(), Deflate::fast());
    z.write_all(data).unwrap();
    z.finish().unwrap()
}
const VERTEX_COLORS: [[u8; 4]; 4] = [
    [0, 1, 127, 255],
    [255, 128, 2, 0],
    [31, 63, 191, 128],
    [254, 192, 64, 17],
];
fn mesh() -> Vec<u8> {
    let mut w = Wire::default();
    for v in [100, 94, 101, 60, 4] {
        w.u32(v)
    }
    for v in [0., 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.] {
        w.f32(v)
    }
    for v in [102, 61, 4] {
        w.u32(v)
    }
    for v in [0., 0., 1., 0., 0., 1., 1., 1.] {
        w.f32(v)
    }
    // Four equal, deliberately non-unit, native short normals.
    for v in [103, 100, 4] {
        w.u32(v)
    }
    for _ in 0..4 {
        for value in [3000i16, 4000, 0] {
            w.0.extend(value.to_le_bytes())
        }
    }
    for v in [104, 58, 0, 4] {
        w.u32(v)
    }
    for rgba in VERTEX_COLORS {
        w.0.extend(rgba);
    }
    w.u32(1);
    w.0.extend(4u16.to_le_bytes());
    w.u32(0);
    w.0
}
#[test]
fn strip_winding_and_truncation() {
    let bytes = mesh();
    let g = Geometry::decode(&bytes, 448, Compression::default(), 100).unwrap();
    assert_eq!(g.triangles(), [0, 1, 2, 2, 1, 3]);
    assert_eq!(g.attributes[0].value(3), Some([1., 1., 0., 0.]));
    for n in 0..bytes.len() {
        assert!(Geometry::decode(&bytes[..n], 448, Compression::default(), 100).is_err())
    }
}
fn partition() -> Vec<u8> {
    let mut w = Wire::default();
    for v in [100, 32, 0] {
        w.u32(v)
    }
    w.string("Root");
    for v in [0, 0, 0, 0, 0, 0] {
        w.u32(v)
    }
    for _ in 0..3 {
        w.f64(0.)
    }
    w.u32(0);
    w.string("");
    for v in [0, 2, 0] {
        w.u32(v)
    }
    for v in [0., 0., 1., 0., 1., 0.] {
        w.f64(v)
    }
    w.u32(0);
    w.string("");
    w.u32(0);
    w.string("");
    for _ in 0..7 {
        w.f64(0.)
    }
    w.u32(0);
    w.0
}
fn tree() -> Vec<u8> {
    let mut w = Wire::default();
    for v in [0, 100, 1, 101, 22] {
        w.u32(v)
    }
    w.string("Panel");
    for v in [0, 0, 0, 0, 1] {
        w.u32(v)
    }
    w.0
}
// Synthetic 1x1 red RGBA PNG.
const PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0,
    0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31, 0,
    5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];
fn fragments_for_geometry(root: u32, geometry: u32) -> Vec<u8> {
    let mut w = Wire::default();
    for v in [2, root, 13] {
        w.u32(v)
    }
    w.f64(0.001);
    for v in [2, 0, 0, 1, 101, 14] {
        w.u32(v)
    }
    for v in [2., 3., 4.] {
        w.f64(v)
    }
    for v in [102, 55, 32, 103, 185] {
        w.u32(v)
    }
    let asset = json!({"version":2,"userassets":["root"],"materials":{"root":{"properties":{"colors":{"generic_diffuse":{"connections":["tex"]}}}},"tex":{"properties":{"uris":{"unifiedbitmap_Bitmap":{"values":["paint"]}}}}}});
    w.string(&asset.to_string());
    w.string("");
    w.u32(1);
    w.string("paint");
    w.u32(1);
    w.string("");
    w.string(".png");
    w.u64(PNG.len() as u64);
    w.0.extend(PNG);
    geometry_ref(&mut w, 104, geometry);
    w.u32(1);
    w.u32(root);
    w.0
}
fn fragments(root: u32) -> Vec<u8> {
    fragments_for_geometry(root, 1)
}
fn geometry_ref(w: &mut Wire, id: u32, geometry: u32) {
    w.u32(id);
    w.u32(93);
    for v in [0., 0., 0., 1., 1., 0.] {
        w.f32(v)
    }
    for _ in 0..3 {
        w.f64(0.)
    }
    w.f32(0.);
    w.u32(17);
    w.u32(geometry);
}
fn container(fragment_data: &[u8], records: usize) -> Vec<u8> {
    let mut header = b"#LcUStream-V1.1 binary lichunk-008".to_vec();
    header.resize(52, b' ');
    let g = mesh();
    let a = zip(&g[..17]);
    let b = zip(&g[17..]);
    let mut index = Wire::default();
    index.u32(records as u32);
    index.u32((2 * records) as u32);
    for _ in 0..records {
        index.u32(a.len() as u32);
        index.u32(b.len() as u32);
    }
    for _ in 0..records {
        index.u32(g.len() as u32);
    }
    let index = zip(&index.0);
    let mut payload = vec![0; 4];
    for _ in 0..records {
        payload.extend_from_slice(&a);
        payload.extend_from_slice(&b);
    }
    payload.extend(&index);
    let mut res = Wire::default();
    res.u64(PNG.len() as u64);
    res.u32(4096);
    res.0.extend(PNG);
    let mut xref = Wire::default();
    xref.string(&json!({"Type":"XRefTable","Version":1,"Table":[{"OriginalPath":"old","RemappedPath":"first"},{"OriginalPath":"old","RemappedPath":"second"}]}).to_string());
    let chunks = [
        ("LcOpNwdGeometry", 1, 4, index.len() as u32, payload),
        ("LcOpNwdFragments", 1, 0, 0, zip(fragment_data)),
        ("LcOpNwdPartition", 1, 0, 0, zip(&partition())),
        ("LcOpNwdLogicalHierarchy", 1, 0, 0, zip(&tree())),
        ("nwd:paint", 1, 0, 0, zip(&res.0)),
        ("LcOpXRefTable", 1, 0, 0, zip(&xref.0)),
    ];
    let mut file = header.clone();
    let mut dir = Wire::default();
    dir.u32(u32::MAX);
    dir.u32(chunks.len() as u32);
    for (name, flags, pre, ix, b) in chunks {
        dir.string(name);
        dir.u32(flags);
        dir.u64(file.len() as u64);
        dir.u64(b.len() as u64);
        dir.u32(pre);
        if pre > 0 {
            dir.u32(ix)
        }
        dir.align(8);
        file.extend(b)
    }
    let off = file.len() as u64;
    file.extend(b"#LcUStream-V1.1 binary double release utf8 navisworks:448 lizlib\n");
    file.extend(zip(&dir.0));
    file.extend([0; 8]);
    file.extend(off.to_le_bytes());
    file.extend(header);
    file
}
struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "reader-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn fragment_definitions_are_limited_by_count_and_references_keep_their_wire_ids() -> Result<()> {
    let scratch = Scratch::new();
    let path = scratch.0.join("ids.nwd");
    let read = |bytes: &[u8]| -> Result<_> {
        fs::write(&path, container(bytes, 1))?;
        Document::with_limits(
            &path,
            Limits {
                objects: 6,
                ..Limits::default()
            },
        )?
        .read_model("")
    };
    let mut w = Wire(fragments(u32::MAX));
    let model = read(&w.0)?;
    let meta = Document::with_limits(
        &path,
        Limits {
            objects: 6,
            ..Limits::default()
        },
    )?
    .read_metadata("")?;
    assert_eq!(meta.path_name(1), Some("Panel"));
    assert_eq!(model.instances.len(), 2);
    assert_eq!(model.instances[1].pose_id, Some(101));
    assert_eq!(
        model.instances[1].geometry_reference,
        model.instances[0].geometry_reference
    );
    for (count, id) in [(3u32, 400), (4, 900)] {
        w.0[..4].copy_from_slice(&count.to_le_bytes());
        w.u32(id);
        w.u32(13);
        w.f64(0.001);
        for v in [2, 0, 0, 1, 1, 101, 1, 102, 1, 104] {
            w.u32(v)
        }
        if count == 3 {
            assert_eq!(read(&w.0)?.instances.len(), 3);
        }
    }
    assert!(
        read(&w.0)
            .unwrap_err()
            .to_string()
            .contains("fragment definition limit 6 reached at object ID 900")
    );
    assert!(
        read(&fragments(101))
            .unwrap_err()
            .to_string()
            .contains("duplicate fragment object ID 101 at byte 40")
    );
    assert!(
        read(&fragments(2))
            .unwrap_err()
            .to_string()
            .contains("reserved fragment object ID 2 at byte 4")
    );
    let mut missing = Wire(fragments(100));
    missing.0.truncate(missing.0.len() - 4);
    missing.u32(800);
    assert!(
        read(&missing.0)
            .unwrap_err()
            .to_string()
            .contains("unresolved fragment back-reference 800")
    );
    Ok(())
}

#[test]
fn paged_store_can_exceed_the_byte_limit_but_each_record_must_fit() -> Result<()> {
    let scratch = Scratch::new();
    let path = scratch.0.join("paged.nwd");
    fs::write(&path, container(&fragments(100), 3))?;
    let open = |decoded_bytes| {
        Document::with_limits(
            &path,
            Limits {
                decoded_bytes,
                ..Limits::default()
            },
        )
    };
    let mut visited = Vec::new();
    open(mesh().len())?.visit_geometry("", |id, g| {
        visited.push((id, g.triangles().len()));
        Ok(())
    })?;
    assert_eq!(visited, [(0, 6), (1, 6), (2, 6)]);
    assert!(
        open(mesh().len() - 1)?
            .read_geometry("", 1)
            .unwrap_err()
            .to_string()
            .contains("geometry record byte limit")
    );
    Ok(())
}

#[test]
fn multipart_export_preserves_shared_mesh_placements_and_materials() -> Result<()> {
    let scratch = Scratch::new();
    let path = scratch.0.join("placements.nwd");
    let count = 100_003u32;
    // Geometry 2 occurs first in the fragment stream. Geometry 1 spans parts.
    let mut w = Wire(fragments_for_geometry(100, 2));
    w.0[..4].copy_from_slice(&count.to_le_bytes());
    w.u32(105);
    w.u32(13);
    w.f64(0.001);
    for v in [2, 0, 0, 1, 1, 101, 1, 102] {
        w.u32(v);
    }
    geometry_ref(&mut w, 106, 1);
    for _ in 3..count {
        w.u32(1);
        w.u32(105);
    }
    fs::write(&path, container(&w.0, 2))?;
    let out = scratch.0.join("out");
    let report = export::extract(&path, &out, &[])?;
    let stats = &report.models[0];
    assert_eq!(stats.unique_triangles, 4);
    assert_eq!(stats.placed_triangles, u64::from(count) * 2);
    let manifest: Value = serde_json::from_slice(&fs::read(out.join("manifest.json"))?)?;
    let parts = manifest["models"][0]["glbs"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    assert!(out.join(parts[0].as_str().unwrap()).is_file());
    let glb = fs::read(out.join(parts[1].as_str().unwrap()))?;
    assert_eq!(
        u32::from_le_bytes(glb[8..12].try_into().unwrap()) as usize,
        glb.len()
    );
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let scene: Value = serde_json::from_slice(&glb[20..20 + len])?;
    assert_eq!(scene["nodes"][1]["name"], "Panel");
    assert_eq!(scene["nodes"][1]["children"], json!([2, 3, 4]));
    assert_eq!(scene["nodes"][2]["extras"]["nwdInstance"], 0);
    assert_eq!(scene["nodes"][4]["extras"]["nwdInstance"], count - 1);
    assert_eq!(scene["nodes"][2]["mesh"], 0);
    assert_eq!(scene["nodes"][4]["mesh"], 1);
    assert_eq!(scene["meshes"][0]["extras"]["nwdGeometry"], 1);
    assert_eq!(scene["meshes"][1]["extras"]["nwdGeometry"], 0);
    let material = scene["meshes"][0]["primitives"][0]["material"]
        .as_u64()
        .unwrap() as usize;
    assert_eq!(
        scene["materials"][material]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
        0
    );
    assert_eq!(scene["nodes"][2]["matrix"][12], 2.0);
    Ok(())
}

#[test]
fn cache_models_export_all_placed_triangles() -> Result<()> {
    // Counts were checked directly against the fixture record index, coordinate
    // palettes and strip corners, independently of the Rust geometry decoder.
    let fixtures = [
        ("bleachers-three-row", 37, 14_208, 6_956),
        ("elevator-cabin", 56, 4_044, 1_348),
        ("escalator", 3_354, 42_084, 14_028),
        ("pallet-racking-bay", 258, 6_256, 3_160),
        ("pergola-3x4m", 23, 2_208, 4_324),
        ("rooftop-hvac-unit", 147, 24_576, 8_192),
        ("shipping-container-20ft", 526, 10_956, 3_652),
        ("spiral-stair", 269, 40_982, 13_754),
    ];
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let scratch = Scratch::new();
    for (name, records, vertices, triangles) in fixtures {
        let input = dir.join(format!("{name}.nwd"));
        let out = scratch.0.join(name);
        let doc = Document::open(&input)?;
        assert_eq!(doc.model_names(), ["cache"], "{name}");
        let model = doc.read_model("cache")?;
        let report = export::extract(&input, &out, &[])
            .unwrap_or_else(|err| panic!("failed to export {name}: {err}"));
        let [stats] = report.models.as_slice() else {
            panic!("expected one model in {name}")
        };
        assert_eq!(
            (stats.geometries, stats.instances, stats.paths),
            (records, records, 0),
            "{name}"
        );
        assert_eq!(
            (stats.vertex_slots, stats.placed_triangles),
            (vertices, triangles),
            "{name}"
        );

        let package = scratch.0.join(format!("{name}-assembly"));
        nwdle::assembly::export(&input, &package)?;
        let inventory: Value = serde_json::from_slice(&fs::read(package.join("manifest.json"))?)?;
        assert_eq!(inventory["placed_triangles"], triangles, "{name}");
        assert_eq!(inventory["tables"]["world_placement"], records, "{name}");
        assert_eq!(inventory["surface_glbs"], 1, "{name}");

        let glb = fs::read(out.join("model-0.glb"))?;
        let json_len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let scene: Value = serde_json::from_slice(&glb[20..20 + json_len])?;
        let nodes = scene["nodes"].as_array().unwrap();
        let children = nodes[0]["children"].as_array().unwrap();
        assert_eq!(children.len(), records, "{name}");
        assert_eq!(nodes.len(), records + 1, "{name}");
        assert_eq!(nodes[0]["extras"]["assumedMetersPerUnit"], 1.0, "{name}");
        assert_eq!(nodes[0]["extras"]["assumedUp"], json!([0, 0, 1]), "{name}");

        let mut glb_corners = 0;
        for (i, fragment) in model.instances.iter().enumerate() {
            let node = &nodes[children[i].as_u64().unwrap() as usize];
            assert_eq!(node["extras"]["nwdInstance"], i, "{name}");
            assert_eq!(node["extras"]["nwdPath"], fragment.path, "{name}");
            let mesh = &scene["meshes"][node["mesh"].as_u64().unwrap() as usize];
            let geom = model.geometry_refs[fragment.geometry_reference].geometry;
            assert_eq!(mesh["extras"]["nwdGeometry"], geom, "{name}");
            let primitive = &mesh["primitives"][0];
            assert_eq!(primitive["mode"], 4, "{name}");
            let indices = primitive["indices"].as_u64().unwrap() as usize;
            glb_corners += scene["accessors"][indices]["count"].as_u64().unwrap();
        }
        assert_eq!(glb_corners, triangles * 3, "{name}");
    }
    Ok(())
}
#[test]
fn full_extract_with_shared_geometry_and_texture() -> Result<()> {
    let scratch = Scratch::new();
    let input = scratch.0.join("synthetic.nwd");
    fs::write(&input, container(&fragments(100), 1))?;
    let d = Document::open(&input)?;
    assert_eq!(d.read_resource(4)?, PNG);
    assert_eq!(d.external_references()?.unwrap().read_path("old"), "second");
    assert_eq!(d.read_geometry("", 0)?.triangles().len(), 6);
    assert!(d.read_geometry("", 1).is_err());
    let m = d.read_model("")?;
    assert_eq!(m.instances.len(), 2);
    assert_eq!(m.world_matrix(&m.instances[0])?[12..15], [2., 3., 4.]);
    let meta = d.read_metadata("")?;
    assert_eq!(meta.path_name(1), Some("Panel"));
    assert_eq!(meta.meters_per_unit, Some(0.001));
    let assembly = scratch.0.join("assembly");
    nwdle::assembly::export(&input, &assembly)?;
    let sql_error = std::io::Error::other;
    let db = rusqlite::Connection::open(assembly.join("metadata.sqlite")).map_err(sql_error)?;
    let links: (i64,i64,i64,i64) = db.query_row(
        "SELECT count(*),count(DISTINCT glb_mesh),min(geometry_id),sum(triangles) FROM surface_info", [],
        |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?))).map_err(sql_error)?;
    assert_eq!(links, (2, 1, 0, 4));
    let geometry_db =
        rusqlite::Connection::open(assembly.join("geometry.sqlite")).map_err(sql_error)?;
    let normal: Vec<u8> = geometry_db
        .query_row(
            "SELECT normal_xyz FROM vertex_data WHERE geometry_id=0",
            [],
            |r| r.get(0),
        )
        .map_err(sql_error)?;
    use std::io::Read;
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(normal.as_slice()).read_to_end(&mut bytes)?;
    let expected = [0.6f32, 0.8, 0.]
        .repeat(4)
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(bytes, expected);
    assert!(nwdle::assembly::export(&input, &assembly).is_err());
    let out = scratch.0.join("out");
    let report = export::extract(&input, &out, &[])?;
    assert_eq!(report.models[0].placed_triangles, 4);
    assert!(export::extract(&input, &out, &[]).is_err());
    let glb = fs::read(out.join("model-0.glb"))?;
    assert_eq!(&glb[..4], b"glTF");
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&glb[20..20 + len])?;
    assert_eq!(doc["nodes"][2]["mesh"], doc["nodes"][3]["mesh"]);
    let primitive = &doc["meshes"][0]["primitives"][0];
    let color_id = primitive["attributes"]["COLOR_0"].as_u64().unwrap() as usize;
    let color = &doc["accessors"][color_id];
    assert_eq!(color["componentType"], 5121);
    assert_eq!(color["normalized"], true);
    assert_eq!(color["type"], "VEC4");
    assert_eq!(color["count"], 4);
    let view = &doc["bufferViews"][color["bufferView"].as_u64().unwrap() as usize];
    assert_eq!(color["byteOffset"], 32); // position, normal, UV precede RGBA
    assert_eq!(view["byteStride"], 36);
    assert_eq!(view["byteLength"], 4 * 36);
    let start = 28 + len + view["byteOffset"].as_u64().unwrap() as usize + 32;
    for (i, rgba) in VERTEX_COLORS.iter().enumerate() {
        let at = start + i * 36;
        assert_eq!(&glb[at..at + 4], rgba);
    }
    let mat = primitive["material"].as_u64().unwrap() as usize;
    assert_eq!(
        doc["materials"][mat]["pbrMetallicRoughness"]["baseColorTexture"]["index"],
        0
    );
    let view = doc["images"][0]["bufferView"].as_u64().unwrap() as usize;
    let img = &doc["bufferViews"][view];
    let at = 28 + len + img["byteOffset"].as_u64().unwrap() as usize;
    assert_eq!(&glb[at..at + PNG.len()], PNG);
    let manifest: Value = serde_json::from_slice(&fs::read(out.join("manifest.json"))?)?;
    assert_eq!(
        fs::read(out.join(manifest["assetFiles"][0]["file"].as_str().unwrap()))?,
        PNG
    );
    Ok(())
}
