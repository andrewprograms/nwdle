use crate::{Document, Result, binary::Cursor, invalid};
use serde::Serialize;
use std::collections::{HashMap, hash_map::Entry};

#[derive(Clone, Debug, Serialize)]
pub struct Instance {
    #[serde(skip)]
    pub pose_id: Option<u32>,
    pub precision: f64,
    pub primitive_count: u32,
    pub bits: u32,
    pub flags: u32,
    pub path: u32,
    pub transform: Option<usize>,
    pub appearance: Option<usize>,
    pub auxiliary: Option<Placement>,
    pub geometry_reference: usize,
}
#[derive(Debug, Clone, Serialize)]
pub struct Placement {
    pub kind: u32,
    pub values: Vec<f64>,
    pub orientation: Option<bool>,
}
#[derive(Debug, Serialize)]
pub struct GeometryRef {
    pub geometry: usize,
    pub bounds: [f32; 6],
    pub origin: [f64; 3],
    pub tolerance: f32,
    pub checksum: u32,
}
#[derive(Debug, Serialize)]
pub struct Appearance {
    pub flags: u32,
    pub material: Option<usize>,
    pub asset: Option<usize>,
    pub overrides: [Option<u32>; 4],
}
#[derive(Debug, Serialize)]
pub struct AssetFile {
    pub name: String,
    pub path: Option<String>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
}
#[derive(Debug, Serialize)]
pub struct Asset {
    pub json: Option<String>,
    pub extra: Option<String>,
    pub files: Vec<AssetFile>,
}
impl Asset {
    pub(crate) fn read(r: &mut Cursor, version: u32, limit: usize) -> Result<Self> {
        let json = r.string()?;
        let extra = if version >= 447 { r.string()? } else { None };
        let mut files = Vec::new();
        for _ in 0..r.count(limit)? {
            let name = r.string()?.unwrap_or_default();
            files.push(match r.u32()? {
                0 => AssetFile {
                    name,
                    path: r.string()?,
                    prefix: None,
                    suffix: None,
                    bytes: None,
                },
                1 => {
                    let prefix = r.string()?;
                    let suffix = r.string()?;
                    let n =
                        usize::try_from(r.u64()?).map_err(|_| invalid("asset size overflow"))?;
                    AssetFile {
                        name,
                        path: None,
                        prefix,
                        suffix,
                        bytes: Some(r.take(n)?.to_vec()),
                    }
                }
                _ => return Err(invalid("invalid embedded asset flag")),
            })
        }
        Ok(Self { json, extra, files })
    }
}
#[derive(Debug, Default, Serialize)]
pub struct Model {
    #[serde(skip)]
    pub(crate) wire: WireIds,
    pub name: String,
    pub geometry_count: usize,
    pub instances: Vec<Instance>,
    pub transforms: Vec<Placement>,
    pub geometry_refs: Vec<GeometryRef>,
    pub appearances: Vec<Appearance>,
    pub materials: Vec<[f32; 14]>,
    pub assets: Vec<Asset>,
}
#[derive(Default, Debug)]
pub(crate) struct WireIds {
    pub poses: Vec<(u32, usize)>,
    pub materials: Vec<u32>,
    pub assets: Vec<u32>,
    pub appearances: Vec<u32>,
    pub geometries: Vec<u32>,
}
pub const IDENTITY: [f64; 16] = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
impl Model {
    pub fn world_matrix(&self, x: &Instance) -> Result<[f64; 16]> {
        let mut out = IDENTITY;
        if let Some(t) = x.transform {
            let t = self
                .transforms
                .get(t)
                .ok_or_else(|| invalid("invalid transform reference"))?;
            let v = &t.values;
            if t.kind == 17 {
                check!(v.len() == 16, "invalid matrix");
                out[..12].copy_from_slice(&v[..12]);
                out[12..15].copy_from_slice(&v[13..16]);
                out[15] = v[12]
            } else {
                check!(v.len() >= 3, "invalid translation");
                out[12..15].copy_from_slice(&v[..3]);
                if t.kind >= 15 {
                    check!(v.len() >= 7, "invalid quaternion");
                    let (x, y, z, w) = (v[3], v[4], v[5], v[6]);
                    let s = v.get(7).copied().unwrap_or(1.);
                    let unit = (x * x + y * y + z * z + w * w - 1.).abs() < 1e-5;
                    check!(unit, "non-unit rotation quaternion");
                    out[0] = (1. - 2. * (y * y + z * z)) * s;
                    out[1] = 2. * (x * y + z * w) * s;
                    out[2] = 2. * (x * z - y * w) * s;
                    out[4] = 2. * (x * y - z * w) * s;
                    out[5] = (1. - 2. * (x * x + z * z)) * s;
                    out[6] = 2. * (y * z + x * w) * s;
                    out[8] = 2. * (x * z + y * w) * s;
                    out[9] = 2. * (y * z - x * w) * s;
                    out[10] = (1. - 2. * (x * x + y * y)) * s;
                }
            }
        } else if x.flags & 0x40000000 != 0 {
            out[12..15].copy_from_slice(
                &self
                    .geometry_refs
                    .get(x.geometry_reference)
                    .ok_or_else(|| invalid("invalid geometry reference"))?
                    .origin,
            )
        }
        Ok(out)
    }
}
#[derive(Clone, Copy)]
struct Ref {
    wire: u32,
    kind: u32,
    index: usize,
}
struct Fragments<'a> {
    r: Cursor<'a>,
    version: u32,
    limit: usize,
    refs: HashMap<u32, Option<Ref>>,
    transforms: HashMap<(u32, Vec<u64>), usize>,
    model: Model,
}
impl Fragments<'_> {
    fn child(
        &mut self,
        depth: usize,
        kinds: std::ops::RangeInclusive<u32>,
    ) -> Result<Option<usize>> {
        self.object(depth + 1)?
            .map(|r| {
                check!(kinds.contains(&r.kind), "invalid fragment child type");
                Ok(r.index)
            })
            .transpose()
    }
    fn object(&mut self, depth: usize) -> Result<Option<Ref>> {
        check!(depth < 128, "fragment nesting limit");
        let id = self.r.u32()?;
        if id == 0 {
            return Ok(None);
        }
        if id == 1 {
            let key = self.r.u32()?;
            return self
                .refs
                .get(&key)
                .copied()
                .flatten()
                .map(Some)
                .ok_or_else(|| {
                    invalid(format!(
                        "unresolved fragment back-reference {key} at byte {}",
                        self.r.pos - 8
                    ))
                });
        }
        let offset = self.r.pos - 4;
        check!(
            id >= 100,
            format!("reserved fragment object ID {id} at byte {offset}")
        );
        let definitions = self.refs.len();
        match self.refs.entry(id) {
            Entry::Occupied(_) => {
                return Err(invalid(format!(
                    "duplicate fragment object ID {id} at byte {offset}"
                )));
            }
            Entry::Vacant(slot) => {
                check!(
                    definitions < self.limit,
                    format!(
                        "fragment definition limit {} reached at object ID {id} at byte {offset}",
                        self.limit
                    )
                );
                // Reserve the wire ID before reading children. Back-references
                // can resolve only once the complete definition is available.
                slot.insert(None);
            }
        }
        let kind = self.r.u32()?;
        let index = match kind {
            13 => {
                let precision = self.r.f64()?;
                let primitive_count = self.r.u32()?;
                let bits = self.r.u32()?;
                let flags = self.r.u32()?;
                let path = self.r.u32()?;
                let pose = self.object(depth + 1)?;
                check!(
                    pose.is_none_or(|p| (14..=17).contains(&p.kind)),
                    "invalid fragment pose"
                );
                let transform = pose.map(|p| p.index);
                let appearance = self.child(depth, 55..=55)?;
                let auxiliary = if self.version >= 243 && flags & 0x20000080 == 0x20000080 {
                    let kind = self.r.u32()?;
                    let n = match kind {
                        0 => 12,
                        1 => 3,
                        2 => 7,
                        _ => return Err(invalid("invalid auxiliary transform")),
                    };
                    let values = (0..n).map(|_| self.r.f64()).collect::<Result<_>>()?;
                    let orientation = if kind == 0 {
                        let flag = self.r.u32()?;
                        check!(flag <= 1, "invalid auxiliary orientation");
                        Some(flag != 0)
                    } else {
                        None
                    };
                    Some(Placement {
                        kind,
                        values,
                        orientation,
                    })
                } else {
                    None
                };
                let geometry_reference = self
                    .child(depth, 93..=93)?
                    .ok_or_else(|| invalid("missing geometry reference"))?;
                let i = self.model.instances.len();
                self.model.instances.push(Instance {
                    pose_id: pose.map(|p| p.wire),
                    precision,
                    primitive_count,
                    bits,
                    flags,
                    path,
                    transform,
                    appearance,
                    auxiliary,
                    geometry_reference,
                });
                i
            }
            14..=17 => {
                let n = match kind {
                    14 => 3,
                    15 => 7,
                    16 => 8,
                    _ => 16,
                };
                let mut values = Vec::new();
                for j in 0..n {
                    let v = if kind == 17 && j < 13 && self.version != 0 {
                        self.r.f32()? as f64
                    } else {
                        self.r.f64()?
                    };
                    check!(v.is_finite(), "nonfinite transform");
                    values.push(v)
                }
                if kind == 17 && self.version == 0 {
                    values[12..].rotate_right(1)
                }
                let key = (kind, values.iter().map(|v| v.to_bits()).collect());
                *self.transforms.entry(key).or_insert_with(|| {
                    let i = self.model.transforms.len();
                    self.model.transforms.push(Placement {
                        kind,
                        values,
                        orientation: None,
                    });
                    i
                })
            }
            54 => {
                let mut values = [0.; 14];
                for v in &mut values {
                    *v = self.r.f32()?
                }
                let i = self.model.materials.len();
                self.model.materials.push(values);
                i
            }
            55 => {
                let flags = self.r.u32()?;
                let material = if flags & 1 != 0 {
                    self.child(depth, 54..=54)?
                } else {
                    None
                };
                let asset = if flags & 32 != 0 {
                    let t = if self.version < 443 { 182 } else { 185 };
                    self.child(depth, t..=t)?
                } else {
                    None
                };
                let mut overrides = [None; 4];
                for (i, bit) in [64, 2, 4].into_iter().enumerate() {
                    if flags & bit != 0 {
                        overrides[i] = Some(self.r.u32()?)
                    }
                }
                if (self.version >= 405 && flags & 8 != 0) || (self.version < 405 && flags & 2 != 0)
                {
                    let v = self.r.u32()?;
                    if flags & 8 != 0 {
                        overrides[3] = Some(v)
                    }
                }
                let i = self.model.appearances.len();
                self.model.appearances.push(Appearance {
                    flags,
                    material,
                    asset,
                    overrides,
                });
                i
            }
            93 => {
                let mut g = GeometryRef {
                    geometry: 0,
                    bounds: [0.; 6],
                    origin: [0.; 3],
                    tolerance: 0.,
                    checksum: 0,
                };
                if self.version >= 2 {
                    for v in &mut g.bounds {
                        *v = self.r.f32()?
                    }
                    for v in &mut g.origin {
                        *v = self.r.f64()?
                    }
                    g.tolerance = self.r.f32()?;
                    if self.version >= 5 {
                        g.checksum = self.r.u32()?
                    }
                }
                let gid = self.r.u32()? as usize;
                check!(
                    gid > 0 && gid <= self.model.geometry_count,
                    "geometry reference outside record table"
                );
                g.geometry = gid - 1;
                let i = self.model.geometry_refs.len();
                self.model.geometry_refs.push(g);
                i
            }
            185 => {
                let a = Asset::read(&mut self.r, self.version, self.limit)?;
                let i = self.model.assets.len();
                self.model.assets.push(a);
                i
            }
            _ => {
                return Err(invalid(format!(
                    "unsupported fragment object type {kind} at {}",
                    self.r.pos - 4
                )));
            }
        };
        match kind {
            14..=17 => self.model.wire.poses.push((id, index)),
            54 => self.model.wire.materials.push(id),
            55 => self.model.wire.appearances.push(id),
            93 => self.model.wire.geometries.push(id),
            185 => self.model.wire.assets.push(id),
            _ => (),
        }
        let result = Some(Ref {
            wire: id,
            kind,
            index,
        });
        self.refs.insert(id, result);
        Ok(result)
    }
}
impl Document {
    pub fn read_model(&self, scope: &str) -> Result<Model> {
        check!(
            self.version() >= 28,
            "inline model layout before version 28 is unsupported"
        );
        let geom = self
            .named(scope, "LcOpNwdGeometry")?
            .ok_or_else(|| invalid("missing geometry store"))?;
        let index = self.block_index(self.chunk(geom)?)?;
        let geometry_count = Cursor::new(&index).count(self.limits.objects)?;
        let chunk = self
            .named(scope, "LcOpNwdFragments")?
            .ok_or_else(|| invalid("missing fragments"))?;
        let data = self.read_chunk(chunk)?;
        let mut reader = Fragments {
            r: Cursor::new(&data),
            version: self.version(),
            limit: self.limits.objects,
            refs: HashMap::new(),
            transforms: HashMap::new(),
            model: Model {
                name: scope.into(),
                geometry_count,
                ..Default::default()
            },
        };
        let count = reader.r.count(reader.limit)?;
        check!(count <= reader.r.left() / 8, "truncated fragment list");
        reader
            .model
            .instances
            .try_reserve_exact(count)
            .map_err(|e| invalid(format!("cannot allocate {count} fragment instances: {e}")))?;
        for _ in 0..count {
            let before = reader.model.instances.len();
            let reference = reader
                .object(0)?
                .ok_or_else(|| invalid("missing fragment"))?;
            check!(reference.kind == 13, "expected shape fragment");
            if before == reader.model.instances.len() {
                let copy = reader.model.instances[reference.index].clone();
                reader.model.instances.push(copy)
            }
        }
        reader.r.exact()?;
        check!(
            reader.model.instances.len() == count,
            "fragment count mismatch"
        );
        Ok(reader.model)
    }
}
