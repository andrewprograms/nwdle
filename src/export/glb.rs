use super::ModelStats;
use crate::{Document, Geometry, Metadata, Model, Primitive, Result, invalid, scene::IDENTITY};
use serde::{Serialize, ser::SerializeSeq};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, BufWriter, Seek, Write},
    path::Path,
};
struct MeshData {
    mode: u32,
    position: u32,
    normal: Option<u32>,
    uv: Option<u32>,
    color: Option<u32>,
    indices: Option<u32>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: u32,
    byte_offset: u32,
    byte_length: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    byte_stride: Option<u32>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: u32,
    byte_offset: u32,
    component_type: u32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    normalized: bool,
    count: u32,
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    min: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max: Option<[f32; 3]>,
}
struct Buffer {
    file: BufWriter<File>,
    length: u64,
    views: Vec<View>,
    accessors: Vec<Accessor>,
}
impl Buffer {
    fn new(path: &Path) -> Result<Self> {
        Ok(Self {
            file: BufWriter::new(File::create(path)?),
            length: 0,
            views: Vec::new(),
            accessors: Vec::new(),
        })
    }
    fn view(&mut self, size: usize, target: u32, stride: Option<u32>) -> Result<u32> {
        let begin = self.length;
        self.length += size as u64;
        check!(
            self.length <= u32::MAX as u64,
            "model exceeds GLB buffer size limit"
        );
        let id = self.views.len() as u32;
        self.views.push(View {
            buffer: 0,
            byte_offset: begin as u32,
            byte_length: size as u32,
            target: (target != 0).then_some(target),
            byte_stride: stride,
        });
        Ok(id)
    }
    fn align(&mut self) -> Result<()> {
        let n = self.length.next_multiple_of(4) - self.length;
        self.file.write_all(&[0; 3][..n as usize])?;
        self.length += n;
        Ok(())
    }
    fn accessor(
        &mut self,
        view: u32,
        offset: u32,
        ctype: u32,
        count: usize,
        kind: &'static str,
    ) -> u32 {
        let i = self.accessors.len() as u32;
        self.accessors.push(Accessor {
            buffer_view: view,
            byte_offset: offset,
            component_type: ctype,
            normalized: false,
            count: count as u32,
            kind,
            min: None,
            max: None,
        });
        i
    }
    fn geometry(&mut self, g: &Geometry, stats: &mut ModelStats) -> Result<Option<MeshData>> {
        let n = g.coordinate_indices.len();
        let (mode, indices) = match g.primitive {
            Primitive::Triangles => {
                let t = g.triangles();
                stats.unique_triangles += t.len() as u64 / 3;
                (4, t)
            }
            Primitive::Lines => {
                let l = g.line_indices();
                stats.unique_line_segments += l.len() as u64 / 2;
                (1, l)
            }
            Primitive::Points => {
                stats.unique_points += n as u64;
                (0, Vec::new())
            }
            _ => {
                stats.non_mesh_records += 1;
                return Ok(None);
            }
        };
        stats.vertex_slots += n as u64;
        if n == 0 || (mode != 0 && indices.is_empty()) {
            stats.empty_primitives += 1;
            return Ok(None);
        }
        let source_normal = g.attributes.iter().find(|a| matches!(a.kind, 59 | 100));
        // glTF requires unit normals. A source zero vector has no direction.
        // Omitting NORMAL lets the consumer compute flat normals for that primitive.
        let normal = source_normal.filter(|a| {
            (0..n).all(|i| {
                a.value(i).is_some_and(|v| {
                    v[..3].iter().all(|x| x.is_finite()) && v[..3].iter().any(|&x| x != 0.)
                })
            })
        });
        if source_normal.is_some() && normal.is_none() {
            stats.omitted_normal_arrays += 1;
        }
        let uv = g.attributes.iter().find(|a| a.kind == 61);
        let color = g.attributes.iter().find(|a| a.kind == 58);
        let color_offset = 12 + 12 * u32::from(normal.is_some()) + 8 * u32::from(uv.is_some());
        let stride = color_offset + 4 * u32::from(color.is_some());
        self.align()?;
        let view = self.view(n * stride as usize, 34962, Some(stride))?;
        let pos = self.accessor(view, 0, 5126, n, "VEC3");
        let normals = normal.map(|_| self.accessor(view, 12, 5126, n, "VEC3"));
        let texcoord =
            uv.map(|_| self.accessor(view, 12 + 12 * u32::from(normal.is_some()), 5126, n, "VEC2"));
        let colors = color.map(|_| {
            let id = self.accessor(view, color_offset, 5121, n, "VEC4");
            self.accessors[id as usize].normalized = true;
            id
        });
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let mut bytes = Vec::with_capacity(n * stride as usize);
        for (i, &p) in g.coordinate_indices.iter().enumerate() {
            let xyz = g.coordinates[p as usize];
            for j in 0..3 {
                check!(xyz[j].is_finite(), "nonfinite GLB position");
                min[j] = min[j].min(xyz[j]);
                max[j] = max[j].max(xyz[j]);
                bytes.extend(xyz[j].to_le_bytes())
            }
            if let Some(norm) = normal {
                let v = norm
                    .value(i)
                    .ok_or_else(|| invalid("invalid normal slot"))?;
                let length = v[..3]
                    .iter()
                    .map(|x| (*x as f64).powi(2))
                    .sum::<f64>()
                    .sqrt();
                check!(length.is_finite() && length > 0., "invalid GLB normal");
                for x in &v[..3] {
                    bytes.extend(((*x as f64 / length) as f32).to_le_bytes())
                }
            }
            if let Some(uv) = uv {
                let v = uv.value(i).ok_or_else(|| invalid("invalid UV slot"))?;
                for x in &v[..2] {
                    check!(x.is_finite(), "nonfinite GLB UV");
                    bytes.extend(x.to_le_bytes())
                }
            }
            if let Some(color) = color {
                let v = color
                    .value(i)
                    .ok_or_else(|| invalid("invalid color slot"))?;
                for x in v {
                    check!(x.is_finite(), "nonfinite GLB color");
                    bytes.push((x.clamp(0., 1.) * 255.).round() as u8)
                }
            }
        }
        self.file.write_all(&bytes)?;
        self.accessors[pos as usize].min = Some(min);
        self.accessors[pos as usize].max = Some(max);
        let indices = if indices.is_empty() {
            None
        } else {
            let narrow = n <= u16::MAX as usize;
            let width = if narrow { 2 } else { 4 };
            let ix = self.view(indices.len() * width, 34963, None)?;
            bytes.clear();
            for &i in &indices {
                if narrow {
                    bytes.extend((i as u16).to_le_bytes())
                } else {
                    bytes.extend(i.to_le_bytes())
                }
            }
            self.file.write_all(&bytes)?;
            Some(self.accessor(
                ix,
                0,
                if narrow { 5123 } else { 5125 },
                indices.len(),
                "SCALAR",
            ))
        };
        Ok(Some(MeshData {
            mode,
            position: pos,
            normal: normals,
            uv: texcoord,
            color: colors,
            indices,
        }))
    }
}
fn array<T: Serialize>(
    out: &mut impl Write,
    items: impl IntoIterator<Item = Result<T>>,
) -> Result<()> {
    let mut ser = serde_json::Serializer::new(out);
    let mut seq = serde::Serializer::serialize_seq(&mut ser, None)?;
    for item in items {
        seq.serialize_element(&item?)?
    }
    seq.end()?;
    Ok(())
}
fn model_matrix(meta: &Metadata) -> Result<[f64; 16]> {
    let s = match meta.linear_units {
        Some(_) => meta
            .meters_per_unit
            .ok_or_else(|| invalid("unrecognized partition units"))?,
        None => 1.0,
    };
    let [mut x, mut y, mut z] = meta.up.unwrap_or([0., 0., 1.]);
    let len = x.hypot(y).hypot(z);
    check!(
        len.is_finite() && len > 0.,
        "invalid partition up direction"
    );
    x /= len;
    y /= len;
    z /= len;
    // Shortest rotation from the saved up direction to glTF +Y, in column-major order.
    let (qx, qy, qz, qw) = if y < -1. + 1e-12 {
        (1., 0., 0., 0.)
    } else {
        let den = (2. * (1. + y)).sqrt();
        (-z / den, 0., x / den, den / 2.)
    };
    Ok([
        (1. - 2. * (qy * qy + qz * qz)) * s,
        2. * (qx * qy + qz * qw) * s,
        2. * (qx * qz - qy * qw) * s,
        0.,
        2. * (qx * qy - qz * qw) * s,
        (1. - 2. * (qx * qx + qz * qz)) * s,
        2. * (qy * qz + qx * qw) * s,
        0.,
        2. * (qx * qz + qy * qw) * s,
        2. * (qy * qz - qx * qw) * s,
        (1. - 2. * (qx * qx + qy * qy)) * s,
        0.,
        0.,
        0.,
        0.,
        1.,
    ])
}
struct Node {
    parent: Option<u32>,
    name: Option<usize>,
}

pub(super) struct Hierarchy {
    paths: Vec<Node>,
    names: Vec<String>,
    matrix: [f64; 16],
    assumed_units: bool,
    assumed_up: bool,
}
impl Hierarchy {
    // The property pages can be larger than the scene itself. Release them
    // before reading fragments, keeping only the names and links used by glTF.
    pub(super) fn from_metadata(meta: Metadata) -> Result<Self> {
        let matrix = model_matrix(&meta)?;
        let mut names = Vec::new();
        let mut path_names = HashMap::new();
        let paths = meta
            .paths
            .iter()
            .map(|p| {
                let graph = &meta.graphs[p.object.graph as usize];
                let name = graph.objects[p.object.object as usize].name.map(|i| {
                    *path_names.entry((p.object.graph, i)).or_insert_with(|| {
                        let ix = names.len();
                        names.push(graph.strings[i as usize].clone());
                        ix
                    })
                });
                Node {
                    parent: p.parent,
                    name,
                }
            })
            .collect();
        Ok(Self {
            paths,
            names,
            matrix,
            assumed_units: meta.linear_units.is_none(),
            assumed_up: meta.up.is_none(),
        })
    }
}

// Counting sort keeps the source occurrences of each geometry contiguous,
// regardless of the order in which the fragment stream references the store.
struct Occurrences {
    offsets: Vec<usize>,
    ids: Vec<u32>,
}
impl Occurrences {
    fn new(m: &Model) -> Self {
        let geometry = |i: usize| m.geometry_refs[m.instances[i].geometry_reference].geometry;
        let mut offsets = vec![0; m.geometry_count + 1];
        for i in 0..m.instances.len() {
            offsets[geometry(i)] += 1;
        }
        let mut total = 0;
        for n in &mut offsets {
            total += *n;
            *n = total;
        }
        let mut ids = vec![0; total];
        for i in (0..total).rev() {
            let end = &mut offsets[geometry(i)];
            *end -= 1;
            ids[*end] = i as u32;
        }
        Self { offsets, ids }
    }
    fn geometry(&self, id: usize) -> &[u32] {
        &self.ids[self.offsets[id]..self.offsets[id + 1]]
    }
}

pub(super) struct Scene<'a> {
    pub dir: &'a Path,
    pub prefix: &'a str,
    pub model: &'a Model,
    pub hierarchy: &'a Hierarchy,
    pub color_maps: &'a [Option<String>],
}

// Leave headroom below GLB's 32-bit length for JSON, indices and images.
const PART_BYTES: u64 = 256 << 20;
const PART_ITEMS: usize = 100_000;

struct Part {
    first: usize,
    buffer: Buffer,
    geometries: Vec<Option<MeshData>>,
    instances: Vec<u32>,
}
impl Part {
    fn new(binpath: &Path, first: usize) -> Result<Self> {
        Ok(Self {
            first,
            buffer: Buffer::new(binpath)?,
            geometries: Vec::new(),
            instances: Vec::new(),
        })
    }
}
impl Scene<'_> {
    pub fn write(&self, d: &Document, stats: &mut ModelStats) -> Result<Vec<String>> {
        let prefix = self.prefix;
        let binpath = self.dir.join(format!("{prefix}.bin.tmp"));
        let mut part = Part::new(&binpath, 0)?;
        let mut files = Vec::new();
        let occurrences = Occurrences::new(self.model);
        let mut specials = BufWriter::new(File::create(
            self.dir.join(format!("{prefix}.special.jsonl")),
        )?);
        d.visit_geometry(&self.model.name, |id, g| {
            let mut ids = occurrences.geometry(id);
            if !part.geometries.is_empty()
                && (part.buffer.length >= PART_BYTES
                    || part.geometries.len() >= PART_ITEMS
                    || part.instances.len().saturating_add(ids.len()) > PART_ITEMS)
            {
                files.push(self.finish_part(&binpath, &mut part, Some(files.len()), stats)?);
                part = Part::new(&binpath, id)?;
            }
            let mesh = part
                .buffer
                .geometry(g, stats)
                .map_err(|e| invalid(format!("GLB geometry {id}: {e}")))?;
            if mesh.as_ref().is_some_and(|m| m.normal.is_none())
                && let Some(a) = g.attributes.iter().find(|a| matches!(a.kind, 59 | 100))
            {
                serde_json::to_writer(&mut specials, &json!({"geometry":id,"sourceNormals":a}))?;
                specials.write_all(b"\n")?;
            }
            if !matches!(
                g.primitive,
                Primitive::Triangles | Primitive::Lines | Primitive::Points
            ) {
                serde_json::to_writer(&mut specials, &json!({"geometry":id,"record":g}))?;
                specials.write_all(b"\n")?
            }
            part.geometries.push(mesh);
            // A single reusable mesh can have more placements than fit in a
            // part. Repeat its mesh data, counting the native geometry once.
            while ids.len() > PART_ITEMS {
                let (group, rest) = ids.split_at(PART_ITEMS);
                part.instances.extend_from_slice(group);
                files.push(self.finish_part(&binpath, &mut part, Some(files.len()), stats)?);
                part = Part::new(&binpath, id)?;
                part.geometries
                    .push(part.buffer.geometry(g, &mut ModelStats::default())?);
                ids = rest;
            }
            part.instances.extend_from_slice(ids);
            Ok(())
        })?;
        specials.flush()?;
        files.push(self.finish_part(
            &binpath,
            &mut part,
            (!files.is_empty()).then_some(files.len()),
            stats,
        )?);
        drop(part);
        fs::remove_file(binpath)?;
        Ok(files)
    }

    fn finish_part(
        &self,
        binpath: &Path,
        part: &mut Part,
        number: Option<usize>,
        stats: &mut ModelStats,
    ) -> Result<String> {
        let Scene {
            dir,
            model: m,
            hierarchy: meta,
            color_maps,
            ..
        } = self;
        let Part {
            first,
            buffer,
            geometries,
            instances,
        } = part;
        instances.sort_unstable();
        let used_materials: Vec<_> = if number.is_none() {
            (0..m.appearances.len()).collect()
        } else {
            let mut ids: Vec<_> = instances
                .iter()
                .filter_map(|&i| m.instances[i as usize].appearance)
                .collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let mut images = Vec::new();
        let mut image_ids = HashMap::new();
        let mut material_variants = HashMap::new();
        let mut materials = Vec::new();
        for &id in &used_materials {
            let a = &m.appearances[id];
            let mut color = [1.; 4];
            if let Some(i) = a.material {
                let v = &m.materials[i];
                color[..3].copy_from_slice(&v[3..6]);
                color[3] = 1. - v[13];
            }
            let mut mat = json!({"pbrMetallicRoughness":{"baseColorFactor":color.map(|v|v.clamp(0.,1.)),"metallicFactor":0.0,"roughnessFactor":1.0},"doubleSided":true,"extras":{"nwdAsset":a.asset,"nwdMaterial":a.material}});
            if color[3] < 1. {
                mat["alphaMode"] = Value::String("BLEND".into());
            }
            materials.push(mat);
        }
        for (local, &id) in used_materials.iter().enumerate() {
            let a = &m.appearances[id];
            let Some(path) = a
                .asset
                .and_then(|i| color_maps.get(i))
                .and_then(Option::as_deref)
            else {
                continue;
            };
            let image = if let Some(&i) = image_ids.get(path) {
                i
            } else {
                let bytes = fs::read(dir.join(path))?;
                buffer.align()?;
                let view = buffer.view(bytes.len(), 0, None)?;
                buffer.file.write_all(&bytes)?;
                let i = images.len();
                images.push(json!({"bufferView":view,"mimeType":if path.ends_with(".png"){"image/png"}else{"image/jpeg"}}));
                image_ids.insert(path, i);
                i
            };
            let mut mat = materials[local].clone();
            mat["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":image});
            material_variants.insert(id, materials.len());
            materials.push(mat);
        }
        buffer.align()?;
        buffer.file.flush()?;
        let mut variants = Vec::new();
        let mut lookup = HashMap::new();
        let mut meshes = Vec::with_capacity(instances.len());
        // Geometry-only caches have fragment path IDs but no logical path table.
        // Reserve a single export root and keep each occurrence's original ID.
        let flat = meta.paths.is_empty();
        let paths: Vec<u32> = if number.is_some() && !flat {
            let mut used = HashSet::from([0]);
            for &i in instances.iter() {
                let mut path = m.instances[i as usize].path;
                while used.insert(path) {
                    let node = meta
                        .paths
                        .get(path as usize)
                        .ok_or_else(|| invalid("fragment path outside hierarchy"))?;
                    let Some(parent) = node.parent else { break };
                    path = parent;
                }
            }
            let mut ids: Vec<_> = used.into_iter().collect();
            ids.sort_unstable();
            ids
        } else {
            (0..meta.paths.len().max(1) as u32).collect()
        };
        let local_path = |id: u32| {
            paths
                .binary_search(&id)
                .map_err(|_| invalid("fragment path outside hierarchy"))
        };
        let parent_count = paths.len();
        let mut children = vec![Vec::new(); parent_count];
        for (local, &id) in paths.iter().enumerate() {
            if let Some(parent) = meta.paths.get(id as usize).and_then(|p| p.parent) {
                children[local_path(parent)?].push(local as u32)
            }
        }
        for (local, &id) in instances.iter().enumerate() {
            let x = &m.instances[id as usize];
            let gid = m.geometry_refs[x.geometry_reference].geometry;
            let mesh = geometries[gid - *first].as_ref().map(|g| {
                if g.mode == 4 {
                    stats.placed_triangles +=
                        buffer.accessors[g.indices.unwrap() as usize].count as u64 / 3
                }
                *lookup.entry((gid, x.appearance)).or_insert_with(|| {
                    let index = variants.len();
                    variants.push((gid, x.appearance));
                    index
                })
            });
            meshes.push(mesh);
            children[if flat { 0 } else { local_path(x.path)? }]
                .push((parent_count + local) as u32);
        }
        let filename = match number {
            Some(n) => format!("{}-part-{n:04}.glb", self.prefix),
            None => format!("{}.glb", self.prefix),
        };
        let mut file = BufWriter::new(File::create(dir.join(&filename))?);
        file.write_all(b"glTF")?;
        file.write_all(&2u32.to_le_bytes())?;
        file.write_all(&[0; 8])?;
        file.write_all(b"JSON")?;
        file.write_all(br#"{"asset":{"version":"2.0","generator":"nwdle"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":"#)?;
        let path_nodes = paths.iter().enumerate().map(|(i, &id)| {
            let mut node = if flat {
                json!({"name":m.name})
            } else {
                json!({"extras":{"nwdPath":id}})
            };
            if let Some(name) = meta.paths.get(id as usize).and_then(|p| p.name) {
                node["name"] = json!(meta.names[name])
            }
            if !children[i].is_empty() {
                node["children"] = json!(children[i])
            }
            if i == 0 {
                node["matrix"] = json!(meta.matrix);
                if meta.assumed_units {
                    node["extras"]["assumedMetersPerUnit"] = json!(1.0);
                }
                if meta.assumed_up {
                    node["extras"]["assumedUp"] = json!([0, 0, 1]);
                }
            }
            Ok(node)
        });
        let instance_nodes = instances.iter().enumerate().map(|(local, &i)| {
            let x = &m.instances[i as usize];
            let gid = m.geometry_refs[x.geometry_reference].geometry;
            let mut node = json!({"extras":{"nwdInstance":i,"nwdGeometry":gid}});
            if flat {
                node["extras"]["nwdPath"] = json!(x.path);
            }
            if let Some(mesh) = meshes[local] {
                node["mesh"] = json!(mesh);
            }
            let matrix = m.world_matrix(x)?;
            if matrix != IDENTITY {
                node["matrix"] = json!(matrix);
            }
            Ok(node)
        });
        array(&mut file, path_nodes.chain(instance_nodes))?;
        if !variants.is_empty() {
            file.write_all(br#","meshes":"#)?;
            array(
            &mut file,
            variants.iter().map(|&(id, appearance)| {
                let g = geometries[id - *first].as_ref().unwrap();
                let mut p = json!({"attributes":{"POSITION":g.position},"mode":g.mode});
                for (key, value) in [
                    ("NORMAL", g.normal),
                    ("TEXCOORD_0", g.uv),
                    ("COLOR_0", g.color),
                ] {
                    if let Some(i) = value {
                        p["attributes"][key] = json!(i)
                    }
                }
                if let Some(i) = g.indices {
                    p["indices"] = json!(i)
                }
                if let Some(i) = appearance {
                    let local = used_materials.binary_search(&i).unwrap();
                    p["material"] = json!(if g.uv.is_some() {
                        material_variants.get(&i).copied().unwrap_or(local)
                    } else {
                        local
                    });
                }
                Ok(json!({"primitives":[p],"extras":{"nwdGeometry":id,"nwdAppearance":appearance}}))
            }),
        )?;
        }
        if !materials.is_empty() {
            file.write_all(br#","materials":"#)?;
            serde_json::to_writer(&mut file, &materials)?;
        }
        if !images.is_empty() {
            file.write_all(br#","images":"#)?;
            serde_json::to_writer(&mut file, &images)?;
            file.write_all(br#","textures":"#)?;
            array(
                &mut file,
                (0..images.len()).map(|i| Ok(json!({"source":i}))),
            )?;
        }
        if !buffer.accessors.is_empty() {
            file.write_all(br#","accessors":"#)?;
            serde_json::to_writer(&mut file, &buffer.accessors)?;
        }
        if buffer.length > 0 {
            file.write_all(br#","bufferViews":"#)?;
            serde_json::to_writer(&mut file, &buffer.views)?;
            write!(file, ",\"buffers\":[{{\"byteLength\":{}}}]", buffer.length)?;
        }
        file.write_all(b"}")?;
        let jsonlen = file.stream_position()? - 20;
        let pad = jsonlen.next_multiple_of(4) - jsonlen;
        file.write_all(&b"   "[..pad as usize])?;
        if buffer.length > 0 {
            file.write_all(&(buffer.length as u32).to_le_bytes())?;
            file.write_all(b"BIN\0")?;
            let copied = io::copy(&mut File::open(binpath)?, &mut file)?;
            check!(copied == buffer.length, "GLB buffer length mismatch")
        }
        let size = file.stream_position()?;
        let len = u32::try_from(size).map_err(|_| invalid("GLB exceeds 4 GiB"))?;
        file.seek(io::SeekFrom::Start(8))?;
        file.write_all(&len.to_le_bytes())?;
        file.write_all(&((jsonlen + pad) as u32).to_le_bytes())?;
        file.flush()?;
        Ok(filename)
    }
}
