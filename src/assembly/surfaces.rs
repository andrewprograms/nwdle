use super::*;
use crate::geometry::{Geometry, Primitive};
use flate2::read::ZlibDecoder;
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
};
type Bounds = [[f64; 3]; 2];
fn empty() -> Bounds {
    [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]]
}
fn extend(b: &mut Bounds, p: [f64; 3]) {
    for (i, x) in p.into_iter().enumerate() {
        b[0][i] = b[0][i].min(x);
        b[1][i] = b[1][i].max(x)
    }
}
fn unzip(v: &[u8]) -> AnyResult<Vec<u8>> {
    let mut b = Vec::new();
    ZlibDecoder::new(v).read_to_end(&mut b)?;
    Ok(b)
}
fn uints(blob: Option<Vec<u8>>, n: usize) -> AnyResult<Vec<u32>> {
    Ok(match blob {
        Some(b) => unzip(&b)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| u32::from_le_bytes(*x))
            .collect(),
        None => (0..u32::try_from(n)?).collect(),
    })
}
struct Glb {
    nodes: Vec<Json>,
    meshes: Vec<Json>,
    views: Vec<Json>,
    accessors: Vec<Json>,
    binary: Vec<u8>,
    paths: HashMap<u32, usize>,
    geometries: HashMap<u32, (usize, Bounds)>,
    bounds: Bounds,
}
impl Glb {
    fn new(name: &str, rot: [f64; 4]) -> Self {
        Self {
            nodes: vec![json!({"name":name,"rotation":rot,"children":[]})],
            meshes: vec![],
            views: vec![],
            accessors: vec![],
            binary: vec![],
            paths: HashMap::new(),
            geometries: HashMap::new(),
            bounds: empty(),
        }
    }
    fn child(&mut self, parent: usize, node: Json) -> usize {
        let i = self.nodes.len();
        self.nodes[parent]["children"]
            .as_array_mut()
            .unwrap()
            .push(json!(i));
        self.nodes.push(node);
        i
    }
    fn path(
        &mut self,
        id: u32,
        paths: &HashMap<u32, (Option<u32>, Option<String>)>,
        source: &str,
    ) -> AnyResult<usize> {
        if let Some(&n) = self.paths.get(&id) {
            return Ok(n);
        }
        let (parent, name) = paths
            .get(&id)
            .ok_or_else(|| invalid("surface outside hierarchy"))?;
        let p = match parent {
            Some(p) => self.path(*p, paths, source)?,
            None => 0,
        };
        let name = name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(if id == 0 { source } else { "Group" });
        let n = self.child(
            p,
            json!({"name":name,"extras":{"nwdPath":id},"children":[]}),
        );
        self.paths.insert(id, n);
        Ok(n)
    }
    fn view(&mut self, buf: &[u8], target: u32) {
        self.binary.resize(self.binary.len().next_multiple_of(4), 0);
        self.views.push(json!({"buffer":0,"byteOffset":self.binary.len(),"byteLength":buf.len(),"target":target}));
        self.binary.extend(buf);
    }
    fn mesh(&mut self, geo: &Connection, id: u32, scale: f64) -> AnyResult<(usize, Bounds)> {
        if let Some(&mesh) = self.geometries.get(&id) {
            return Ok(mesh);
        }
        let mut query=geo.prepare_cached("SELECT render_vertices,position_xyz,position_index,strip_lengths,corner_indices FROM vertex_data WHERE geometry_id=?")?;
        let (n, p, pi, sl, ci) = query.query_row([id], |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?;
        let mut positions = unzip(&p)?;
        let mut bounds = empty();
        for xyz in positions.as_chunks_mut::<12>().0 {
            let mut point = [0.; 3];
            for (axis, v) in xyz.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let x = f32::from_le_bytes(*v) * scale as f32;
                point[axis] = x as f64;
                v.copy_from_slice(&x.to_le_bytes())
            }
            extend(&mut bounds, point)
        }
        let lengths = uints(Some(sl), 0)?;
        let g = Geometry {
            kind: 94,
            primitive: Primitive::Triangles,
            coordinates: vec![],
            coordinate_indices: uints(pi, n)?,
            strip_indices: uints(ci, lengths.iter().map(|&x| x as usize).sum())?,
            strip_lengths: lengths,
            attributes: vec![],
            flags: 0,
            text: None,
            parameters: vec![],
            external: vec![],
            extra: vec![],
        };
        let indices = g
            .triangles()
            .into_iter()
            .map(|s| g.coordinate_indices[s as usize])
            .collect::<Vec<_>>();
        let small = indices.iter().all(|&i| i <= 65535);
        let buf = if small {
            indices
                .iter()
                .flat_map(|&i| (i as u16).to_le_bytes())
                .collect::<Vec<_>>()
        } else {
            indices.iter().flat_map(|i| i.to_le_bytes()).collect()
        };
        let a = self.accessors.len();
        self.view(&positions, 34962);
        self.view(&buf, 34963);
        self.accessors.extend([json!({"bufferView":a,"componentType":5126,"count":positions.len()/12,"type":"VEC3","min":bounds[0],"max":bounds[1]}),json!({"bufferView":a+1,"componentType":if small{5123}else{5125},"count":indices.len(),"type":"SCALAR"})]);
        let i = self.meshes.len();
        self.meshes.push(json!({"name":id.to_string(),"primitives":[{"attributes":{"POSITION":a},"indices":a+1,"material":0}]}));
        self.geometries.insert(id, (i, bounds));
        Ok((i, bounds))
    }
    fn finish(self, path: &Path) -> AnyResult<()> {
        let mut bin = self.binary;
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut header = serde_json::to_vec(
            &json!({"asset":{"version":"2.0","generator":"nwdle"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":self.nodes,"meshes":self.meshes,"accessors":self.accessors,"bufferViews":self.views,"buffers":[{"byteLength":bin.len()}],"materials":[{"name":"Inspection surface","doubleSided":true,"pbrMetallicRoughness":{"metallicFactor":0,"roughnessFactor":1}}]}),
        )?;
        header.resize(header.len().next_multiple_of(4), b' ');
        let mut f = io::BufWriter::new(fs::File::create(path)?);
        f.write_all(b"glTF")?;
        for x in [
            2,
            u32::try_from(28 + bin.len() + header.len())?,
            u32::try_from(header.len())?,
        ] {
            f.write_all(&x.to_le_bytes())?
        }
        f.write_all(b"JSON")?;
        f.write_all(&header)?;
        f.write_all(&u32::try_from(bin.len())?.to_le_bytes())?;
        f.write_all(b"BIN\0")?;
        f.write_all(&bin)?;
        f.flush()?;
        Ok(())
    }
}
fn axes(up: [f64; 3]) -> AnyResult<[f64; 4]> {
    if up == [0., 0., 1.] {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        Ok([-s, 0., 0., s])
    } else if up == [0., 1., 0.] {
        Ok([0., 0., 0., 1.])
    } else {
        Err(invalid("unsupported assembly up axis").into())
    }
}
pub(super) fn write(
    dir: &Path,
    db: &Connection,
    geo: &Connection,
    source: &str,
    scale: f64,
    up: [f64; 3],
) -> AnyResult<Vec<Json>> {
    let rotation = axes(up)?;
    fs::create_dir(dir.join("surfaces"))?;
    let mut drawings = Vec::new();
    let mut used = HashSet::new();
    let area = Regex::new(r"(?:^|[^A-Za-z])([A-Z]{2}-[0-9]{4})(?:[^0-9]|$)")?;
    let mut roots=db.prepare("SELECT o.drawing_id,o.path_id,n.name,p.source_path,g.guid FROM occurrence o LEFT JOIN node n USING(wire_id) LEFT JOIN partition p USING(wire_id) LEFT JOIN guid g USING(guid_index) WHERE o.parent_path=0 UNION ALL SELECT 1,0,NULL,NULL,NULL WHERE NOT EXISTS(SELECT 1 FROM occurrence WHERE parent_path=0) ORDER BY 1")?;
    let mut roots = roots.query([])?;
    while let Some(row) = roots.next()? {
        let drawing: u32 = row.get(0)?;
        let root: u32 = row.get(1)?;
        let name = row
            .get::<_, Option<String>>(2)?
            .unwrap_or_else(|| source.to_owned());
        let src: Option<String> = row.get(3)?;
        let guid: Option<String> = row.get(4)?;
        let area = area.captures(&name).map(|c| c[1].to_owned());
        let upper = name.to_uppercase();
        let discipline = [
            ("ELEC", "Electrical"),
            ("INSTR", "Instrumentation"),
            ("MECH", "Mechanical"),
            ("PIP", "Piping"),
            ("STRUC", "Structural"),
        ]
        .into_iter()
        .find(|(s, _)| {
            upper
                .split(|c: char| !c.is_alphanumeric())
                .any(|v| v.starts_with(s))
        })
        .map(|(_, d)| d);
        let mut paths = HashMap::new();
        paths.insert(0, (None, Some(source.to_owned())));
        let mut query=db.prepare("SELECT path_id,parent_path,name FROM occurrence LEFT JOIN node USING(wire_id) WHERE drawing_id=?")?;
        let mut rows = query.query([drawing])?;
        while let Some(r) = rows.next()? {
            paths.insert(r.get(0)?, (r.get(1)?, r.get(2)?));
        }
        let mut glb = Glb::new(&name, rotation);
        let mut counts = [0usize; 4];
        let mut surfaces = vec![];
        let mut q=db.prepare("SELECT f.id,f.path_id,f.geometry_id,g.type,g.triangle_count,w.matrix_source_mm_f64le FROM occurrence o JOIN fragment f ON f.path_id=o.path_id JOIN geometry g ON g.id=f.geometry_id JOIN world_placement w ON w.fragment_id=f.id WHERE o.drawing_id=?")?;
        let mut rows = q.query([drawing])?;
        while let Some(r) = rows.next()? {
            let kind: u32 = r.get(3)?;
            if let Some(k) = [94, 95, 96, 103].iter().position(|&t| t == kind) {
                counts[k] += 1;
            }
            let triangles: u32 = r.get(4)?;
            if triangles > 0 {
                let path: u32 = r.get(1)?;
                let geom: u32 = r.get(2)?;
                let m: Vec<u8> = r.get(5)?;
                surfaces.push((
                    path.to_le_bytes(),
                    geom.to_le_bytes(),
                    <[u8; 128]>::try_from(m.as_slice())?,
                    r.get::<_, u32>(0)?,
                    triangles,
                ));
            }
        }
        surfaces.sort_unstable();
        let mut triangles = 0u64;
        let nodes = surfaces.len();
        for (p, g, bytes, id, tris) in surfaces {
            let (p, g) = (u32::from_le_bytes(p), u32::from_le_bytes(g));
            let parent = glb.path(p, &paths, source)?;
            let (mesh, b) = glb.mesh(geo, g, scale)?;
            let mut m = [0.; 16];
            for (slot, v) in m.iter_mut().zip(bytes.as_chunks::<8>().0.iter()) {
                *slot = f64::from_le_bytes(*v);
            }
            for v in &mut m[12..15] {
                *v *= scale;
            }
            let center: [f64; 3] = std::array::from_fn(|i| (b[0][i] + b[1][i]) * 0.5);
            let half: [f64; 3] = std::array::from_fn(|i| (b[1][i] - b[0][i]) * 0.5);
            let world_center: [f64; 3] = std::array::from_fn(|i| {
                m[12 + i] + (m[i] * center[0] + m[4 + i] * center[1] + m[8 + i] * center[2])
            });
            let world_half: [f64; 3] = std::array::from_fn(|i| {
                m[i].abs() * half[0] + m[4 + i].abs() * half[1] + m[8 + i].abs() * half[2]
            });
            for sign in [-1., 1.] {
                let p = std::array::from_fn(|i| world_center[i] + sign * world_half[i]);
                extend(
                    &mut glb.bounds,
                    if up[2] == 1. { [p[0], p[2], -p[1]] } else { p },
                );
            }
            let node = glb.child(parent, json!({"name":"Surface","mesh":mesh,"matrix":m}));
            insert(
                db,
                "INSERT INTO surface VALUES(?,?,?,?,?)",
                params![id, drawing, node, mesh, tris],
            )?;
            triangles += u64::from(tris);
        }
        let (mut file, mut sha, mut bounds) = (None, None, Json::Null);
        if nodes > 0 {
            let base = name.rsplit(['\\', '/']).next().unwrap_or("drawing");
            let stem = Path::new(base)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy();
            let stem = stem.replace(['<', '>', ':', '"', '|', '?', '*'], "_");
            let mut path = format!("surfaces/{stem}.glb");
            if !used.insert(path.to_lowercase()) {
                path = format!("surfaces/{stem}-{drawing}.glb");
                if !used.insert(path.to_lowercase()) {
                    return Err(invalid("drawing filename collision").into());
                }
            }
            bounds = json!({"min":glb.bounds[0],"max":glb.bounds[1]});
            glb.finish(&dir.join(&path))?;
            sha = Some(digest(&dir.join(&path))?);
            file = Some(path);
        }
        insert(
            db,
            "INSERT INTO drawing VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                drawing, name, area, discipline, src, root, file, sha, nodes, triangles
            ],
        )?;
        drawings.push(json!({"drawing_id":drawing,"name":name,"area":area,"discipline":discipline,"source_file":src,"root_path":root,"root_guid":guid,"surface_file":file,"sha256":sha,"surface_nodes":nodes,"triangles":triangles,"surface_bounds_m_y_up":bounds,"fragment_counts":{"triangle":counts[0],"line":counts[1],"point":counts[2],"text":counts[3]}}));
    }
    Ok(drawings)
}
