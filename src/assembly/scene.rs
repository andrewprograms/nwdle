use super::*;
use crate::{Asset, Model};
pub(super) fn files(a: &Asset) -> Vec<Json> {
    a.files
        .iter()
        .map(|f| {
            if let Some(bytes) = &f.bytes {
                json!([f.name, 1, f.prefix, f.suffix, bytes])
            } else {
                json!([f.name, 0, f.path])
            }
        })
        .collect()
}
pub(super) fn write(db: &Connection, m: &Model) -> AnyResult<()> {
    let w = &m.wire;
    for (&id, v) in w.materials.iter().zip(&m.materials) {
        insert(
            db,
            "INSERT INTO material VALUES(?,?,?,?,?,?)",
            params![
                id,
                v[0],
                v[1],
                v[2],
                v[13],
                json!(v.map(f64::from)).to_string()
            ],
        )?;
    }
    for (&id, a) in w.assets.iter().zip(&m.assets) {
        insert(
            db,
            "INSERT INTO material_asset VALUES(?,?,?,?)",
            params![id.to_string(), a.json, a.extra, json!(files(a)).to_string()],
        )?
    }
    for (&id, a) in w.appearances.iter().zip(&m.appearances) {
        insert(
            db,
            "INSERT INTO appearance VALUES(?,?,?,?)",
            params![
                id,
                a.flags,
                a.material.map(|i| w.materials[i]),
                a.asset.map(|i| w.assets[i].to_string())
            ],
        )?;
    }
    for &(id, i) in &w.poses {
        let t = &m.transforms[i];
        insert(
            db,
            "INSERT INTO pose VALUES(?,?,?)",
            params![id, t.kind, json!(t.values).to_string()],
        )?
    }
    for (&id, r) in w.geometries.iter().zip(&m.geometry_refs) {
        insert(
            db,
            "INSERT INTO geometry_ref VALUES(?,?,?,?,?,?)",
            params![
                id,
                r.geometry,
                json!(r.bounds.map(f64::from)).to_string(),
                json!(r.origin).to_string(),
                r.tolerance,
                r.checksum
            ],
        )?;
    }
    for (id, f) in m.instances.iter().enumerate() {
        insert(
            db,
            "INSERT INTO fragment VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                id,
                f.path,
                m.geometry_refs[f.geometry_reference].geometry,
                w.geometries[f.geometry_reference],
                f.pose_id,
                f.appearance.map(|i| w.appearances[i]),
                f.primitive_count,
                f.bits,
                f.flags,
                f.precision
            ],
        )?;
        let bytes = m
            .world_matrix(f)?
            .into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<_>>();
        insert(
            db,
            "INSERT INTO world_placement VALUES(?,?)",
            params![id, bytes],
        )?;
    }
    Ok(())
}
