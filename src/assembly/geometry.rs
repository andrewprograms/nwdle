use super::*;
use crate::{Geometry, binary::Cursor};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;
fn zip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    z.write_all(bytes)?;
    z.finish()
}
fn integers(values: &[u32], omit_sequence: bool) -> Result<Option<Vec<u8>>> {
    if values.is_empty()
        || (omit_sequence && values.iter().enumerate().all(|(i, &v)| i == v as usize))
    {
        return Ok(None);
    }
    zip(&values
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<_>>())
    .map(Some)
}
fn channel(g: &Geometry, kinds: &[u32], width: usize) -> Result<Option<Vec<u8>>> {
    let Some(a) = g.attributes.iter().find(|a| kinds.contains(&a.kind)) else {
        return Ok(None);
    };
    let mut buf = Vec::new();
    for i in 0..g.coordinate_indices.len() {
        let mut v = a
            .value(i)
            .ok_or_else(|| invalid("unresolved vertex channel"))?;
        if matches!(a.kind, 59 | 100) {
            // Packed short normals are normalized in their original integer domain.
            if a.kind == 100 {
                for x in &mut v[..3] {
                    *x = (*x * 32767.).round();
                }
            }
            let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if length > 0. {
                for x in &mut v[..3] {
                    *x /= length;
                }
            }
        }
        for &x in &v[..width] {
            if a.kind == 58 {
                buf.push((x * 255.).round() as u8)
            } else {
                buf.extend(x.to_le_bytes())
            }
        }
    }
    zip(&buf).map(Some)
}
pub(super) fn write(
    doc: &Document,
    scope: &str,
    db: &Connection,
    geo: &Connection,
) -> AnyResult<()> {
    doc.scan_geometry(scope, None, doc.compression(scope)?, |id, g, raw| {
        let save = || -> AnyResult<()> {
            let n = g.triangles().len() / 3;
            insert(
                db,
                "INSERT INTO geometry VALUES(?,?,?,?,?)",
                params![id, g.kind, n, g.text, (g.kind != 94).then_some(raw)],
            )?;
            match g.kind {
                94..=96 => {
                    let positions = g
                        .coordinates
                        .iter()
                        .flatten()
                        .flat_map(|v| v.to_le_bytes())
                        .collect::<Vec<_>>();
                    insert(
                        geo,
                        "INSERT INTO vertex_data VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                        params![
                            id,
                            g.kind,
                            g.coordinate_indices.len(),
                            zip(&positions)?,
                            integers(&g.coordinate_indices, true)?,
                            channel(&g, &[59, 100], 3)?,
                            channel(&g, &[61], 2)?,
                            channel(&g, &[58], 4)?,
                            integers(&g.strip_lengths, false)?,
                            integers(&g.strip_indices, true)?,
                            (g.kind == 96).then_some(g.flags)
                        ],
                    )?;
                }
                103 => {
                    let style = if g.extra.len() >= 4 {
                        Some(Cursor::new(&g.extra).u32()?)
                    } else {
                        None
                    };
                    insert(
                        geo,
                        "INSERT INTO text_data VALUES(?,?,?,?)",
                        params![
                            id,
                            g.text,
                            json!(g.parameters.iter().map(|&x| x as f64).collect::<Vec<_>>())
                                .to_string(),
                            style
                        ],
                    )?;
                }
                _ => insert(
                    geo,
                    "INSERT INTO undecoded VALUES(?,?,?,?)",
                    params![
                        id,
                        g.kind,
                        "native analytic or external primitive",
                        zip(raw)?
                    ],
                )?,
            }
            Ok(())
        };
        save().map_err(io::Error::other)
    })?;
    Ok(())
}
