use crate::{
    Document, Result,
    binary::{Cursor, inflate_exact},
    invalid,
};
use serde::Serialize;

#[derive(Default, Debug, Clone, Copy, Serialize)]
pub struct Compression {
    pub flags: u32,
    pub normal_bits: u8,
    pub color_bits: u8,
    pub uv_bits: u8,
    pub coordinate_precision: f32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Primitive {
    Triangles,
    Lines,
    Points,
    Text,
    Circle,
    Cylinder,
    External,
}
#[derive(Debug, Serialize)]
pub struct Attribute {
    pub kind: u32,
    pub flag: u32,
    pub values: Vec<[f32; 4]>,
    pub slots: Vec<i32>,
}
impl Attribute {
    pub fn value(&self, slot: usize) -> Option<[f32; 4]> {
        let &i = self.slots.get(slot)?;
        if i >= 0 {
            return self.values.get(i as usize).copied();
        }
        if !matches!(self.kind, 59 | 100) || i < -6 {
            return None;
        }
        let axis = (-1 - i) as usize;
        let mut v = [0.; 4];
        v[axis / 2] = if axis.is_multiple_of(2) { 1. } else { -1. };
        Some(v)
    }
}
#[derive(Debug, Serialize)]
pub struct Geometry {
    pub kind: u32,
    pub primitive: Primitive,
    pub coordinates: Vec<[f32; 3]>,
    pub coordinate_indices: Vec<u32>,
    pub attributes: Vec<Attribute>,
    pub strip_lengths: Vec<u32>,
    pub strip_indices: Vec<u32>,
    pub flags: u32,
    pub text: Option<String>,
    pub parameters: Vec<f32>,
    pub external: Vec<Option<String>>,
    pub extra: Vec<u8>,
}
impl Geometry {
    pub fn triangles(&self) -> Vec<u32> {
        let mut out = Vec::new();
        if self.primitive != Primitive::Triangles {
            return out;
        }
        let mut start = 0;
        for &n in &self.strip_lengths {
            for (j, w) in self.strip_indices[start..start + n as usize]
                .windows(3)
                .enumerate()
            {
                let (a, b, c) = (w[0], w[1], w[2]);
                let p = &self.coordinate_indices;
                if p[a as usize] != p[b as usize]
                    && p[a as usize] != p[c as usize]
                    && p[b as usize] != p[c as usize]
                {
                    if j % 2 == 0 {
                        out.extend([a, b, c])
                    } else {
                        out.extend([b, a, c])
                    }
                }
            }
            start += n as usize;
        }
        out
    }
    pub fn line_indices(&self) -> Vec<u32> {
        let mut result = Vec::new();
        if self.primitive != Primitive::Lines {
            return result;
        }
        let mut start = 0;
        for &n in &self.strip_lengths {
            for line in self.strip_indices[start..start + n as usize].windows(2) {
                result.extend_from_slice(line)
            }
            start += n as usize
        }
        result
    }
}
fn bit_value(bytes: &[u8], bit: usize, width: u8) -> u32 {
    if width == 0 {
        return 0;
    }
    let offset = bit / 32 * 4;
    let shift = bit % 32;
    let first = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as u64;
    let second = if shift + width as usize > 32 {
        u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as u64
    } else {
        0
    };
    (((first << 32 | second) >> (64 - shift - width as usize)) & ((1u64 << width) - 1)) as u32
}
fn packed_bytes<'a>(r: &mut Cursor<'a>, count: usize, stride: usize) -> Result<&'a [u8]> {
    let bits = count
        .checked_mul(stride)
        .ok_or_else(|| invalid("palette length overflow"))?;
    r.take(bits.div_ceil(32) * 4)
}
fn slots(r: &mut Cursor, n: usize, palette: usize, low: i32) -> Result<Vec<i32>> {
    if palette >= n {
        return Ok((0..n as i32).collect());
    }
    decode_indices(r, n, palette, low)
}
fn decode_indices(r: &mut Cursor, n: usize, limit: usize, low: i32) -> Result<Vec<i32>> {
    let mut out = Vec::new();
    let mut next = 0i32;
    while out.len() < n {
        let op = r.byte()?;
        let (value, repeats) = match op {
            0..=63 => {
                let count = op as usize + 1;
                check!(
                    count <= n - out.len() && next as usize + count <= limit,
                    "index sequence outside palette"
                );
                out.extend(next..next + count as i32);
                next += count as i32;
                continue;
            }
            64..=127 | 224..=239 => {
                let distance = if op < 128 {
                    (op - 64) as usize
                } else {
                    (op as usize - 224) * 256 + r.byte()? as usize
                };
                check!(
                    distance > 0 && distance <= out.len(),
                    "invalid index back-reference"
                );
                (out[out.len() - distance], 1)
            }
            128..=191 => (
                *out.last()
                    .ok_or_else(|| invalid("index repeat before first slot"))?,
                op as usize - 127,
            ),
            208..=223 => (-(op as i32 - 207), 1),
            240 => (u16::from_be_bytes(r.take(2)?.try_into().unwrap()) as i32, 1),
            241 => (
                i32::try_from(u32::from_be_bytes(r.take(4)?.try_into().unwrap()))
                    .map_err(|_| invalid("index overflow"))?,
                1,
            ),
            _ => return Err(invalid(format!("unsupported index opcode {op}"))),
        };
        check!(
            value >= low && (value < 0 || (value as usize) < limit) && repeats <= n - out.len(),
            "index run outside palette"
        );
        out.resize(out.len() + repeats, value);
    }
    r.align(4)?;
    Ok(out)
}
fn widths<const N: usize>(r: &mut Cursor) -> Result<[u8; N]> {
    let w: [u8; N] = r.take(N)?.try_into().unwrap();
    check!(w.iter().all(|&x| x <= 32), "component width exceeds 32");
    Ok(w)
}
fn floats<const N: usize>(r: &mut Cursor) -> Result<[f32; N]> {
    let mut result = [0.; N];
    for x in &mut result {
        *x = r.f32()?
    }
    Ok(result)
}
fn coordinates(r: &mut Cursor, c: Compression, limit: usize) -> Result<(Vec<[f32; 3]>, Vec<u32>)> {
    let saved = r.i32()?;
    let n = saved.unsigned_abs() as usize;
    check!(n <= limit, "vertex count limit");
    let mut values = Vec::new();
    if saved < 0 {
        check!(c.flags & 1 != 0, "packed coordinates in raw stream");
        let precision = r.f32()?;
        let bounds = floats::<6>(r)?;
        let w = widths::<3>(r)?;
        let count = r.count(limit)?;
        let stride = w.iter().map(|&v| v as usize).sum();
        let data = packed_bytes(r, count, stride)?;
        let mut step = [0.; 3];
        for i in 0..3 {
            let extent = bounds[i + 3] - bounds[i];
            let ratio = extent.abs() / precision;
            let intervals =
                if (-9223372036854775808.0..9223372036854775808.0).contains(&(ratio as f64)) {
                    ratio as i64 as u32
                } else {
                    0
                };
            step[i] = match w[i] {
                0 => 0.,
                1 => extent,
                _ => extent / intervals as f32,
            };
        }
        let mut bit = 0;
        for _ in 0..count {
            let mut p = [0.; 3];
            for i in 0..3 {
                p[i] = bounds[i] + bit_value(data, bit, w[i]) as f32 * step[i];
                bit += w[i] as usize
            }
            values.push(p)
        }
    } else {
        let count = if c.flags & 1 == 0 {
            n
        } else {
            let floats = r.u32()? as usize;
            check!(
                floats.is_multiple_of(3),
                "invalid coordinate palette length"
            );
            floats / 3
        };
        check!(
            count <= limit && count <= r.left() / 12,
            "truncated coordinate palette"
        );
        for _ in 0..count {
            let xyz = floats::<3>(r)?;
            check!(
                xyz.iter().all(|x| x.is_finite()),
                "nonfinite raw coordinate"
            );
            values.push(xyz)
        }
    }
    let indices = slots(r, n, values.len(), 0)?
        .into_iter()
        .map(|i| i as u32)
        .collect();
    Ok((values, indices))
}
fn attribute(
    r: &mut Cursor,
    kind: u32,
    n: usize,
    c: Compression,
    limit: usize,
) -> Result<Attribute> {
    let (components, mode) = match kind {
        58 => (4, 4),
        59 | 100 => (3, 2),
        61 => (2, 8),
        _ => return Err(invalid(format!("unsupported attribute type {kind}"))),
    };
    let flag = if kind == 58 { r.u32()? } else { 0 };
    let compressed = c.flags & mode != 0;
    let signed = r.i32()?;
    check!(
        signed.unsigned_abs() as usize == n && (compressed || signed >= 0),
        "attribute count mismatch"
    );
    let axis = if matches!(kind, 59 | 100) { -6 } else { 0 };
    let mut values = Vec::new();
    if signed < 0 && kind == 61 {
        let b = floats::<4>(r)?;
        let w = widths::<2>(r)?;
        let count = r.count(limit)?;
        let stride = w[0] as usize + w[1] as usize;
        let data = packed_bytes(r, count, stride)?;
        let mut bit = 0;
        for _ in 0..count {
            let mut p = [0.; 4];
            for j in 0..2 {
                let scale = if w[j] == 0 {
                    0.
                } else {
                    (b[j + 2] - b[j]) / ((1u64 << w[j]) - 1) as f32
                };
                p[j] = b[j] + bit_value(data, bit, w[j]) as f32 * scale;
                bit += w[j] as usize
            }
            values.push(p)
        }
    } else if signed < 0 {
        let bits = match kind {
            58 => {
                if (1..=7).contains(&c.color_bits) {
                    c.color_bits
                } else {
                    8
                }
            }
            100 => {
                if (1..=15).contains(&c.normal_bits) {
                    c.normal_bits
                } else {
                    16
                }
            }
            _ => c.normal_bits,
        };
        check!(bits <= 32, "unsupported attribute bit width");
        let count = r.count(limit)?;
        let data = packed_bytes(r, count, components * bits as usize)?;
        let mut bit = 0;
        for _ in 0..count {
            let mut p = [0.; 4];
            for x in &mut p[..components] {
                let v = bit_value(data, bit, bits);
                bit += bits as usize;
                let signed = if bits > 0 && v & (1u32 << (bits - 1)) != 0 {
                    v as i64 - (1i64 << bits)
                } else {
                    v as i64
                };
                *x = match kind {
                    58 => (v << (8 - bits)) as f32 / 255.,
                    100 => (signed * (1i64 << (16 - bits))) as f32 / 32767.,
                    _ => signed as f32 / ((1u32 << (bits.wrapping_sub(1) & 31)) - 1) as f32,
                };
            }
            values.push(p)
        }
    } else {
        check!(
            !compressed || !matches!(kind, 100 | 58),
            "compressed integer attribute requires a packed palette"
        );
        let count = if compressed {
            let f = r.u32()? as usize;
            check!(
                f.is_multiple_of(components),
                "invalid float attribute length"
            );
            f / components
        } else {
            n
        };
        let bytes = match kind {
            58 => 1,
            100 => 2,
            _ => 4,
        };
        check!(
            count <= limit && count <= r.left() / (components * bytes),
            "attribute palette truncated"
        );
        let data = r.take(count * components * bytes)?;
        for entry in data.chunks_exact(components * bytes) {
            let mut p = [0.; 4];
            for (i, v) in entry.chunks_exact(bytes).enumerate() {
                p[i] = match kind {
                    58 => v[0] as f32 / 255.,
                    100 => i16::from_le_bytes(v.try_into().unwrap()) as f32 / 32767.,
                    _ => f32::from_le_bytes(v.try_into().unwrap()),
                }
            }
            values.push(p)
        }
    }
    let slots = slots(r, n, values.len(), axis)?;
    Ok(Attribute {
        kind,
        flag,
        values,
        slots,
    })
}
fn strip_array(r: &mut Cursor, n: usize, version: u32) -> Result<Vec<u32>> {
    if version >= 75 {
        Ok(r.take(n * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v) as u32)
            .collect())
    } else {
        r.take(n * 4)?
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| {
                u32::try_from(i32::from_le_bytes(*v)).map_err(|_| invalid("negative strip value"))
            })
            .collect()
    }
}
fn strip_count(r: &mut Cursor, packed: bool, max: usize) -> Result<usize> {
    let v = r.i32()?;
    let n = v.unsigned_abs() as usize;
    check!((v >= 0 || packed) && n <= max, "invalid strip count");
    Ok(n)
}
impl Geometry {
    pub fn decode(data: &[u8], version: u32, c: Compression, limit: usize) -> Result<Self> {
        let mut r = Cursor::new(data);
        check!(r.u32()? == 100, "invalid geometry record root");
        let kind = r.u32()?;
        let primitive = match kind {
            94 => Primitive::Triangles,
            95 => Primitive::Lines,
            96 => Primitive::Points,
            103 => Primitive::Text,
            104 => Primitive::Circle,
            105 => Primitive::Cylinder,
            181 => Primitive::External,
            _ => return Err(invalid(format!("unsupported geometry type {kind}"))),
        };
        let mut g = Self {
            kind,
            primitive,
            coordinates: vec![],
            coordinate_indices: vec![],
            attributes: vec![],
            strip_lengths: vec![],
            strip_indices: vec![],
            flags: 0,
            text: None,
            parameters: vec![],
            external: vec![],
            extra: vec![],
        };
        match kind {
            103..=105 => {
                if kind == 103 {
                    g.text = r.string()?
                } else {
                    g.flags = r.u32()?
                }
                let n = match kind {
                    103 if version < 103 => 8,
                    103 => 12,
                    104 => 10,
                    _ => 13,
                };
                for _ in 0..n {
                    g.parameters.push(r.f32()?)
                }
                if kind == 103 {
                    g.extra = r.take(r.left())?.to_vec()
                }
            }
            181 => {
                for _ in 0..3 {
                    g.external.push(r.string()?)
                }
                g.extra = r.take(r.left())?.to_vec();
            }
            _ => {
                check!(
                    r.u32()? == 101 && r.u32()? == 60,
                    "invalid coordinate object"
                );
                (g.coordinates, g.coordinate_indices) = coordinates(&mut r, c, limit)?;
                let n = g.coordinate_indices.len();
                for _ in 0..3 {
                    let oid = r.u32()?;
                    if oid != 0 {
                        check!(oid >= 102, "invalid attribute object");
                        let t = r.u32()?;
                        g.attributes.push(attribute(&mut r, t, n, c, limit)?);
                    }
                }
                if kind == 96 {
                    if version >= 14 {
                        g.flags = r.u32()?;
                        check!(g.flags <= 1, "invalid point flags")
                    }
                } else {
                    let packed = c.flags & 16 != 0;
                    let groups = strip_count(&mut r, packed, limit)?;
                    g.strip_lengths = if packed {
                        let width = r.byte()?;
                        check!(width <= 32, "invalid strip width");
                        let count = r.count(limit)?;
                        check!(count >= groups, "strip palette too small");
                        let data = packed_bytes(&mut r, count, width as usize)?;
                        (0..groups)
                            .map(|j| bit_value(data, j * width as usize, width))
                            .collect()
                    } else {
                        strip_array(&mut r, groups, version)?
                    };
                    let explicit = if kind == 94 && version >= 20 {
                        strip_count(&mut r, c.flags & 32 != 0, limit)?
                    } else {
                        0
                    };
                    g.strip_indices = if explicit == 0 {
                        (0..n as u32).collect()
                    } else if c.flags & 32 != 0 {
                        decode_indices(&mut r, explicit, n, 0)?
                            .into_iter()
                            .map(|i| i as u32)
                            .collect()
                    } else {
                        strip_array(&mut r, explicit, version)?
                    };
                    check!(
                        g.strip_lengths.iter().map(|&x| x as u64).sum::<u64>()
                            == g.strip_indices.len() as u64
                            && g.strip_indices.iter().all(|&v| (v as usize) < n),
                        "invalid primitive topology"
                    );
                }
            }
        }
        r.exact()?;
        Ok(g)
    }
}
impl Document {
    /// Return the declared settings, or a layout validated against the whole store
    /// when the writer omitted its geometry-compression chunk.
    pub fn compression(&self, scope: &str) -> Result<Compression> {
        let Some(i) = self.named(scope, "LcOpNwdGeometryCompress")? else {
            let packed = Compression {
                flags: 0x3f,
                normal_bits: 8,
                color_bits: 8,
                ..Default::default()
            };
            let candidates = [
                Compression::default(),
                packed,
                Compression {
                    normal_bits: 16,
                    ..packed
                },
            ];
            let mut errors = Vec::new();
            for settings in candidates {
                match self.scan_geometry(scope, None, settings, |_, _, _| Ok(())) {
                    Ok(_) => return Ok(settings),
                    Err(err) if err.kind() == std::io::ErrorKind::InvalidData => {
                        errors.push(err.to_string())
                    }
                    Err(err) => return Err(err),
                }
            }
            return Err(invalid(format!(
                "no consistent geometry encoding for model {scope:?}: {}",
                errors.join(" / ")
            )));
        };
        let mut b = self.read_chunk(i)?;
        if self.chunk(i)?.flags == 3 {
            b = crate::cipher::settings(&b, self.limits.decoded_bytes)?
        }
        let mut r = Cursor::new(&b);
        let mut c = Compression {
            flags: r.u32()?,
            ..Default::default()
        };
        if self.version() >= 26 {
            c.normal_bits = r.byte()?;
            c.color_bits = r.byte()?;
            c.uv_bits = r.byte()?;
            r.byte()?;
            c.coordinate_precision = r.f32()?
        }
        r.exact()?;
        Ok(c)
    }
    /// Visit records in geometry-ID order. Records may straddle zlib blocks.
    pub fn visit_geometry(
        &self,
        scope: &str,
        mut visit: impl FnMut(usize, &Geometry) -> Result<()>,
    ) -> Result<usize> {
        self.scan_geometry(scope, None, self.compression(scope)?, |id, g, _| {
            visit(id, &g)
        })
    }
    /// Read a zero-based geometry record without materializing the other meshes.
    pub fn read_geometry(&self, scope: &str, record: usize) -> Result<Geometry> {
        let mut result = None;
        self.scan_geometry(scope, Some(record), self.compression(scope)?, |_, g, _| {
            result = Some(g);
            Ok(())
        })?;
        result.ok_or_else(|| invalid("geometry ID outside record table"))
    }
    pub(crate) fn scan_geometry(
        &self,
        scope: &str,
        selected: Option<usize>,
        settings: Compression,
        mut visit: impl FnMut(usize, Geometry, &[u8]) -> Result<()>,
    ) -> Result<usize> {
        let id = self
            .named(scope, "LcOpNwdGeometry")?
            .ok_or_else(|| invalid("model has no paged geometry store"))?;
        let c = self.chunk(id)?;
        let index = self.block_index(c)?;
        let mut r = Cursor::new(&index);
        let nr = r.count(self.limits.objects)?;
        check!(
            selected.is_none_or(|i| i < nr),
            "geometry ID outside record table"
        );
        let nb = r.count(self.limits.objects)?;
        check!(nr + nb <= r.left() / 4, "truncated geometry index");
        let blocks = (0..nb).map(|_| r.u32()).collect::<Result<Vec<_>>>()?;
        let records = (0..nr).map(|_| r.u32()).collect::<Result<Vec<_>>>()?;
        r.exact()?;
        check!(
            blocks.iter().map(|&b| u64::from(b)).sum::<u64>()
                == c.size - c.index_bytes as u64 - c.prefix_bytes as u64,
            "invalid geometry index extents"
        );
        // Only one block and a partial record are resident. A paged store can
        // exceed both the per-allocation limit and the 32-bit address space.
        let limit = self.limits.decoded_bytes;
        check!(
            records.iter().all(|&n| n as usize <= limit),
            "geometry record byte limit"
        );
        let mut remaining = records.iter().map(|&n| u64::from(n)).sum::<u64>();
        let mut offset = c.offset + c.prefix_bytes as u64;
        let mut pending = Vec::new();
        let mut id = 0;
        for size in blocks {
            check!(size as usize <= limit, "geometry block byte limit");
            let data = inflate_exact(
                &self.range(offset, size as usize)?,
                remaining.min(limit as u64) as usize,
            )?;
            offset += size as u64;
            remaining -= data.len() as u64;
            let mut bytes = data.as_slice();
            while let Some(&n) = records.get(id) {
                let needed = n as usize - pending.len();
                if bytes.len() < needed {
                    pending.extend_from_slice(bytes);
                    break;
                }
                let (tail, rest) = bytes.split_at(needed);
                let record = if pending.is_empty() {
                    tail
                } else {
                    pending.extend_from_slice(tail);
                    &pending
                };
                if selected.is_none_or(|i| i == id) {
                    let g = Geometry::decode(record, self.version(), settings, self.limits.objects)
                        .map_err(|e| invalid(format!("geometry record {id}: {e}")))?;
                    visit(id, g, record)?;
                    if selected.is_some() {
                        return Ok(nr);
                    }
                }
                pending.clear();
                bytes = rest;
                id += 1;
            }
        }
        check!(
            remaining == 0 && pending.is_empty() && id == nr,
            "incomplete geometry store"
        );
        Ok(nr)
    }
}
