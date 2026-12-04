use crate::{
    Asset, Document, Result,
    binary::{Cursor, inflate_exact},
    invalid,
};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Copy, Clone, Serialize)]
pub struct ObjectRef {
    pub graph: u32,
    pub object: u32,
}
#[derive(Debug, Serialize)]
pub enum Value {
    Empty,
    Number(f64),
    Signed(i64),
    Unsigned(u64),
    String(Option<u32>),
    Reference(Option<u32>),
    Vector(Vec<f64>),
}
#[derive(Debug, Serialize)]
pub struct Property {
    pub name: Option<u32>,
    pub tag: u32,
    pub value: Value,
}
#[derive(Default, Debug, Serialize)]
pub struct Object {
    #[serde(skip)]
    pub wire_id: u32,
    pub kind: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<u32>,
    pub flags: u32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attributes: Vec<Option<ObjectRef>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub strings: Vec<Option<u32>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub numbers: Vec<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub integers: Vec<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<Option<u32>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<Property>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bytes: Vec<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asset: Option<Box<Asset>>,
}
#[derive(Default, Debug, Serialize)]
pub struct Graph {
    pub strings: Vec<String>,
    pub objects: Vec<Object>,
    pub roots: Vec<u32>,
}
#[derive(Debug, Serialize)]
pub struct PathNode {
    pub parent: Option<u32>,
    pub object: ObjectRef,
}
#[derive(Debug, Default, Serialize)]
pub struct Metadata {
    pub graphs: Vec<Graph>,
    pub shared: Graph,
    pub paths: Vec<PathNode>,
    pub linear_units: Option<u32>,
    pub meters_per_unit: Option<f64>,
    pub up: Option<[f64; 3]>,
    pub property_attribute_count: usize,
    pub warnings: Vec<String>,
}
impl Metadata {
    pub fn object(&self, id: ObjectRef) -> Option<&Object> {
        self.graphs
            .get(id.graph as usize)?
            .objects
            .get(id.object as usize)
    }
    pub fn path_name(&self, path: usize) -> Option<&str> {
        let id = self.paths.get(path)?.object;
        let g = self.graphs.get(id.graph as usize)?;
        let o = g.objects.get(id.object as usize)?;
        g.strings.get(o.name? as usize).map(String::as_str)
    }
}
struct Parser<'a> {
    r: Cursor<'a>,
    graph: Graph,
    wire: HashMap<u32, u32>,
    strings: HashMap<String, u32>,
    id: u32,
    version: u32,
    limit: usize,
    partition: bool,
}
impl<'a> Parser<'a> {
    fn new(data: &'a [u8], id: u32, version: u32, limit: usize) -> Self {
        Self {
            r: Cursor::new(data),
            graph: Graph::default(),
            wire: HashMap::new(),
            strings: HashMap::new(),
            id,
            version,
            limit,
            partition: id == 0,
        }
    }
    fn count(&mut self) -> Result<usize> {
        self.r.count(self.limit)
    }
    fn string(&mut self) -> Result<Option<u32>> {
        let Some(s) = self.r.string()? else {
            return Ok(None);
        };
        if let Some(i) = self.strings.get(&s) {
            return Ok(Some(*i));
        }
        let i = self.graph.strings.len() as u32;
        self.graph.strings.push(s.clone());
        self.strings.insert(s, i);
        Ok(Some(i))
    }
    fn common(&mut self, o: &mut Object, d: usize) -> Result<()> {
        o.name = self.string()?;
        o.class = self.object(d + 1)?;
        o.flags = self.r.u32()?;
        Ok(())
    }
    fn numbers(&mut self, o: &mut Object, n: usize) -> Result<()> {
        for _ in 0..n {
            o.numbers.push(self.r.f64()?)
        }
        Ok(())
    }
    fn property(&mut self, d: usize) -> Result<Property> {
        let name = self.object(d + 1)?;
        let tag = self.r.u32()?;
        let value = match tag {
            0 => Value::Empty,
            1 | 6 | 7 | 10 | 11 => Value::Number(self.r.f64()?),
            2 | 3 => Value::Signed(self.r.i32()? as i64),
            4 | 9 => Value::String(self.string()?),
            5 | 15 => Value::Signed(self.r.u64()? as i64),
            16 => Value::Unsigned(self.r.u64()?),
            14 => Value::Unsigned(self.r.u32()? as u64),
            8 => Value::Reference(self.object(d + 1)?),
            12 | 13 => Value::Vector(
                (0..if tag == 12 { 3 } else { 2 })
                    .map(|_| self.r.f64())
                    .collect::<Result<_>>()?,
            ),
            _ => return Err(invalid(format!("unsupported property tag {tag}"))),
        };
        Ok(Property { name, tag, value })
    }
    fn object(&mut self, d: usize) -> Result<Option<u32>> {
        check!(d < 384, "metadata recursion limit");
        let id = self.r.u32()?;
        if id == 0 {
            return Ok(None);
        }
        if id == 1 {
            let wire = self.r.u32()?;
            return self
                .wire
                .get(&wire)
                .copied()
                .map(Some)
                .ok_or_else(|| invalid("missing metadata back-reference"));
        }
        let offset = self.r.pos - 4;
        check!(
            id >= 100,
            format!(
                "reserved metadata object ID {id} in graph {} at byte {offset}",
                self.id
            )
        );
        let ix = self.graph.objects.len();
        check!(
            ix < self.limit,
            format!(
                "metadata object count limit in graph {} at byte {offset}",
                self.id
            )
        );
        let ix = ix as u32;
        check!(
            self.wire.insert(id, ix).is_none(),
            format!(
                "duplicate metadata object ID {id} in graph {} at byte {offset}",
                self.id
            )
        );
        let kind = self.r.u32()?;
        self.graph.objects.push(Object {
            kind,
            ..Default::default()
        });
        let mut o = Object {
            wire_id: id,
            kind,
            ..Default::default()
        };
        let v = self.version;
        match kind {
            22 | 25 | 32 | 53 => {
                if kind == 32 {
                    o.integers
                        .push(if v >= 203 { self.r.u32()? as u64 } else { 0 })
                }
                self.common(&mut o, d)?;
                o.integers
                    .push(if v >= 215 { self.r.u32()? as u64 } else { 0 });
                for _ in 0..self.count()? {
                    o.attributes
                        .push(self.object(d + 1)?.map(|object| ObjectRef {
                            graph: self.id,
                            object,
                        }))
                }
                if kind != 22 && !(self.partition && id == 100 && kind == 32) {
                    for _ in 0..self.count()? {
                        o.children.push(
                            self.object(d + 1)?
                                .ok_or_else(|| invalid("null hierarchy child"))?,
                        )
                    }
                }
                if kind == 32 {
                    o.integers.push(self.r.u32()? as u64);
                    for _ in 0..self.count()? {
                        o.references.push(self.object(d + 1)?)
                    }
                    self.numbers(&mut o, 3)?;
                    o.integers.push(self.r.u32()? as u64);
                    o.strings.push(self.string()?);
                    for _ in 0..3 {
                        o.integers.push(self.r.u32()? as u64)
                    }
                    if v >= 53 {
                        self.numbers(&mut o, 6)?
                    }
                    o.integers
                        .push(if v >= 80 { self.r.u32()? as u64 } else { 0 });
                    o.strings.push(if v >= 80 { self.string()? } else { None });
                    o.integers
                        .push(if v >= 45 { self.r.u32()? as u64 } else { 0 });
                    o.strings.push(if v >= 57 { self.string()? } else { None });
                    if v >= 109 {
                        self.numbers(&mut o, 3)?
                    }
                    if v >= 230 {
                        self.numbers(&mut o, 4)?
                    }
                    if v >= 421 {
                        let has = self.r.u32()?;
                        o.integers.push(has as u64);
                        if has != 0 {
                            let n = self.count()?;
                            o.integers.push(n as u64);
                            for _ in 0..n {
                                o.integers.push(self.r.u32()? as u64)
                            }
                        }
                    }
                }
            }
            52 | 82 => {
                o.strings.push(self.string()?);
                o.strings.push(self.string()?)
            }
            84 | 86 => {
                self.common(&mut o, d)?;
                for _ in 0..self.count()? {
                    o.properties.push(self.property(d)?)
                }
            }
            31 | 39 | 40 | 41 => {
                self.common(&mut o, d)?;
                self.numbers(
                    &mut o,
                    match kind {
                        31 => 14,
                        39 => 12,
                        40 => 3,
                        _ => 7,
                    },
                )?;
                if kind == 39 {
                    o.integers.push(self.r.u32()? as u64)
                }
            }
            38 | 68 | 70 => self.common(&mut o, d)?,
            64 | 66 | 67 => {
                self.common(&mut o, d)?;
                o.integers.push(self.r.u64()?)
            }
            74 | 76 => {
                self.common(&mut o, d)?;
                o.strings.push(self.string()?)
            }
            77 | 79 => {
                self.common(&mut o, d)?;
                let n = self.count()?;
                o.integers.push(n as u64);
                for _ in 0..n {
                    o.strings.push(self.string()?);
                    o.strings.push(self.string()?);
                    o.references.push(self.object(d + 1)?);
                    let points = self.count()?;
                    o.integers.push(points as u64);
                    self.numbers(&mut o, points * 3)?
                }
            }
            180 => {
                self.common(&mut o, d)?;
                self.r.align(4)?;
                o.bytes = self.r.take(16)?.into()
            }
            92 => {
                self.common(&mut o, d)?;
                o.integers.push(self.r.u32()? as u64);
                for _ in 0..4 {
                    o.strings.push(self.string()?)
                }
                for _ in 0..2 {
                    o.integers.push(self.r.u64()?)
                }
                for _ in 0..4 {
                    o.strings.push(self.string()?)
                }
            }
            102 => {
                o.strings.push(self.string()?);
                self.numbers(&mut o, 1)?;
                for _ in 0..4 {
                    o.integers.push(self.r.u32()? as u64)
                }
            }
            200 => {
                self.common(&mut o, d)?;
                o.references.push(self.object(d + 1)?)
            }
            185 => o.asset = Some(Box::new(Asset::read(&mut self.r, v, self.limit)?)),
            44 | 73 => {
                for _ in 0..self.count()? {
                    o.references.push(self.object(d + 1)?)
                }
            }
            54 => {
                for _ in 0..14 {
                    o.numbers.push(self.r.f32()? as f64)
                }
            }
            27..=29 => {
                check!(kind == 27 || v == 103, "unverified light layout");
                o.integers.push(self.r.u32()? as u64);
                if v >= 252 {
                    o.references.push(self.object(d + 1)?)
                }
                o.flags = self.r.u32()?;
                self.numbers(
                    &mut o,
                    match kind {
                        27 => 12,
                        28 => 16,
                        _ => 21,
                    },
                )?;
            }
            125 => {
                o.flags = self.r.u32()?;
                o.bytes = self.r.take(4)?.into();
                o.integers.push(self.r.u32()? as u64);
                self.numbers(&mut o, 6)?;
                let has = self.r.u32()?;
                o.integers.push(has as u64);
                if has != 0 {
                    self.numbers(&mut o, 9)?
                }
            }
            _ => {
                return Err(invalid(format!(
                    "unsupported metadata object {kind} in graph {} at byte {}",
                    self.id,
                    self.r.pos - 4
                )));
            }
        }
        self.graph.objects[ix as usize] = o;
        Ok(Some(ix))
    }
    fn roots(&mut self, n: usize) -> Result<()> {
        for _ in 0..n {
            let id = self
                .object(0)?
                .ok_or_else(|| invalid("missing graph root"))?;
            self.graph.roots.push(id)
        }
        Ok(())
    }
}
impl Document {
    pub fn read_metadata(&self, scope: &str) -> Result<Metadata> {
        let version = self.version();
        check!(version >= 28, "inline partition layout is unsupported");
        let mut out = Metadata::default();
        let Some(part) = self.named(scope, "LcOpNwdPartition")? else {
            out.warnings
                .push("metadata unavailable: missing partition".into());
            return Ok(out);
        };
        let limit = self.limits.objects;
        if let Some(id) = self.named(scope, "LcOpNwdSharedNodes")? {
            let data = self.read_chunk(id)?;
            let mut p = Parser::new(&data, u32::MAX, version, limit);
            let n = p.count()?;
            p.roots(n)?;
            p.r.exact()?;
            out.shared = p.graph
        }
        let bytes = self.read_chunk(part)?;
        let mut p = Parser::new(&bytes, 0, version, limit);
        p.roots(1)?;
        p.r.exact()?;
        let root = p.graph.roots[0];
        let partition = &p.graph.objects[root as usize];
        check!(
            partition.kind == 32 && partition.integers.len() > 5,
            "invalid partition"
        );
        let units = partition.integers[5] as u32;
        out.linear_units = Some(units);
        out.meters_per_unit = [
            1.,
            0.01,
            0.001,
            0.3048,
            0.0254,
            0.9144,
            1000.,
            1609.344,
            0.000001,
            0.0000254,
            0.0000000254,
        ]
        .get(units as usize)
        .copied();
        out.up = partition.numbers.get(3..6).map(|s| s.try_into().unwrap());
        out.graphs.push(p.graph);
        let Some(tree) = self.named(scope, "LcOpNwdLogicalHierarchy")? else {
            out.warnings
                .push("metadata unavailable: missing logical hierarchy".into());
            return Ok(out);
        };
        let data = self.read_chunk(tree)?;
        let mut p = Parser::new(&data, 1, version, limit);
        let n = p.count()?;
        check!(n <= p.r.left() / 4, "truncated property page table");
        let counts = (0..n).map(|_| p.count()).collect::<Result<Vec<_>>>()?;
        let root_wire = p.r.u32()?;
        check!(root_wire >= 100, "invalid hierarchy root");
        p.wire.insert(root_wire, 0);
        p.graph.objects.push(Object {
            kind: 32,
            ..Default::default()
        });
        let n = p.count()?;
        p.roots(n)?;
        check!(p.r.u32()? == 1, "unsupported run path layout");
        p.r.exact()?;
        out.graphs.push(p.graph);
        if !counts.is_empty() || self.named(scope, "LcOaPartitionProps")?.is_some() {
            let c = self.chunk(
                self.named(scope, "LcOaPartitionProps")?
                    .ok_or_else(|| invalid("missing property pages"))?,
            )?;
            let index = self.block_index(c)?;
            let mut r = Cursor::new(&index);
            check!(
                r.count(limit)? == counts.len(),
                "property page count mismatch"
            );
            let end = c.offset + c.size - c.index_bytes as u64;
            let mut off = c.offset + c.prefix_bytes as u64;
            for (i, count) in counts.into_iter().enumerate() {
                let size = r.u32()? as usize;
                check!(size as u64 <= end - off, "invalid property page extent");
                let page = inflate_exact(&self.range(off, size)?, self.limits.decoded_bytes)?;
                off += size as u64;
                let mut p = Parser::new(&page, (i + 2) as u32, version, limit);
                p.roots(count)?;
                p.r.exact()?;
                out.graphs.push(p.graph)
            }
            r.exact()?;
            check!(off == end, "invalid property index coverage")
        }
        let (base, pages) = out.graphs.split_at_mut(2);
        let mut attributes = pages.iter().enumerate().flat_map(|(i, g)| {
            g.roots.iter().map(move |&object| ObjectRef {
                graph: (i + 2) as u32,
                object,
            })
        });
        for o in &mut base[1].objects {
            for a in &mut o.attributes {
                if a.is_none() {
                    *a = Some(
                        attributes
                            .next()
                            .ok_or_else(|| invalid("missing property page record"))?,
                    );
                    out.property_attribute_count += 1
                }
            }
        }
        check!(attributes.next().is_none(), "unbound property records");
        out.paths.push(PathNode {
            parent: None,
            object: ObjectRef {
                graph: 0,
                object: root,
            },
        });
        let graph = &base[1];
        let mut stack = Vec::new();
        let push = |stack: &mut Vec<_>, ids: &[u32], parent: u32, depth: usize| {
            if version < 37 {
                stack.extend(ids.iter().map(|&i| (i, parent, depth)))
            } else {
                stack.extend(ids.iter().rev().map(|&i| (i, parent, depth)))
            }
        };
        push(&mut stack, &graph.roots, 0, 1);
        while let Some((id, parent, d)) = stack.pop() {
            check!(
                d < 512 && out.paths.len() < limit,
                "cyclic or excessive hierarchy"
            );
            let index = out.paths.len() as u32;
            out.paths.push(PathNode {
                parent: Some(parent),
                object: ObjectRef {
                    graph: 1,
                    object: id,
                },
            });
            push(
                &mut stack,
                &graph.objects[id as usize].children,
                index,
                d + 1,
            );
        }
        Ok(out)
    }
}
