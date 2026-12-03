use flate2::{Compression as Deflate, write::ZlibEncoder};
use nwdle::{Compression, Document, Geometry, Result, export};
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
    for v in [0, 1] {
        w.u32(v)
    }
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
fn fragments() -> Vec<u8> {
    let mut w = Wire::default();
    for v in [2, 100, 13] {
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
    w.u32(104);
    w.u32(93);
    for v in [0., 0., 0., 1., 1., 0.] {
        w.f32(v)
    }
    for _ in 0..3 {
        w.f64(0.)
    }
    w.f32(0.);
    w.u32(17);
    w.u32(1);
    w.u32(1);
    w.u32(100);
    w.0
}
fn container() -> Vec<u8> {
    let mut header = b"#LcUStream-V1.1 binary lichunk-008".to_vec();
    header.resize(52, b' ');
    let g = mesh();
    let a = zip(&g[..17]);
    let b = zip(&g[17..]);
    let mut index = Wire::default();
    for v in [1, 2, a.len() as u32, b.len() as u32, g.len() as u32] {
        index.u32(v)
    }
    let index = zip(&index.0);
    let mut payload = vec![0; 4];
    payload.extend(a);
    payload.extend(b);
    payload.extend(&index);
    let mut res = Wire::default();
    res.u64(PNG.len() as u64);
    res.u32(4096);
    res.0.extend(PNG);
    let mut xref = Wire::default();
    xref.string(&json!({"Type":"XRefTable","Version":1,"Table":[{"OriginalPath":"old","RemappedPath":"first"},{"OriginalPath":"old","RemappedPath":"second"}]}).to_string());
    let chunks = [
        ("LcOpNwdGeometry", 1, 4, index.len() as u32, payload),
        ("LcOpNwdFragments", 1, 0, 0, zip(&fragments())),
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
    fs::write(&input, container())?;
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
    let mat = doc["meshes"][0]["primitives"][0]["material"]
        .as_u64()
        .unwrap() as usize;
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
