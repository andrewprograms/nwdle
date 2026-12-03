//! Export an assembly directory with stable source identifiers and queryable geometry.
mod geometry;
mod hierarchy;
mod reports;
mod saved;
mod scene;
mod surfaces;

use crate::{Document, Result, invalid};
use rusqlite::{Connection, params};
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};
use std::{fs, io, path::Path};

pub(super) type AnyResult<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
fn insert(db: &Connection, sql: &str, values: impl rusqlite::Params) -> AnyResult<()> {
    db.prepare_cached(sql)?.execute(values)?;
    Ok(())
}
fn write_json(path: &Path, value: &impl serde::Serialize) -> AnyResult<()> {
    use io::Write;
    let mut w = io::BufWriter::new(fs::File::create(path)?);
    let json = serde_json::to_string_pretty(value)?;
    for line in json.lines() {
        w.write_all(line.as_bytes())?;
        w.write_all(b"\r\n")?;
    }
    w.flush()?;
    Ok(())
}
fn digest(path: &Path) -> AnyResult<String> {
    let mut h = Sha256::new();
    io::copy(&mut fs::File::open(path)?, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn database(dir: &Path, name: &str, schema: &str) -> AnyResult<Connection> {
    let c = Connection::open(dir.join(name))?;
    c.execute_batch(
        "PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA cache_size=-65536; BEGIN;",
    )?;
    c.execute_batch(schema)?;
    Ok(c)
}
/// Create an assembly for a single geometry store. Native identifiers are local to that store.
pub fn export(input: &Path, destination: &Path) -> Result<()> {
    crate::export::staged(destination, |dir| {
        build(input, dir).map_err(io::Error::other)
    })
}
fn build(input: &Path, dir: &Path) -> AnyResult<()> {
    let doc = Document::open(input)?;
    let names = doc.model_names();
    let [scope] = names.as_slice() else {
        return Err(invalid("assembly requires exactly one geometry store").into());
    };
    let db = database(dir, "metadata.sqlite", include_str!("metadata_tables.sql"))?;
    let geo = database(dir, "geometry.sqlite", include_str!("geometry_tables.sql"))?;
    for c in doc.chunks() {
        let leaf = c.name.rsplit('\\').next().unwrap();
        let bytes = doc.range(c.offset, usize::try_from(c.size)?)?;
        let geometry = leaf == "LcOpNwdGeometry";
        if geometry {
            insert(
                &geo,
                "INSERT INTO original_geometry VALUES(?,?)",
                params![leaf, bytes],
            )?;
        }
        insert(
            &db,
            "INSERT INTO source_section VALUES(?,?,?,?,?,?,?)",
            params![
                c.name,
                c.flags,
                c.offset,
                c.size,
                c.prefix_bytes,
                c.index_bytes,
                (!geometry).then_some(&bytes)
            ],
        )?;
    }
    let source = doc
        .external_references()?
        .map(|x| x.saved_filename)
        .filter(|s| !s.is_empty())
        .and_then(|s| s.rsplit(['\\', '/']).next().map(str::to_owned))
        .unwrap_or_else(|| {
            input
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        });
    let views = saved::write(&doc, &db)?;
    eprintln!("Writing native geometry and vertex channels");
    geometry::write(&doc, scope, &db, &geo)?;
    geo.execute_batch("COMMIT")?;
    eprintln!("Writing native fragment identities and world placements");
    let model = doc.read_model(scope)?;
    scene::write(&db, &model)?;
    drop(model);
    eprintln!("Writing hierarchy and typed attributes");
    let meta = doc.read_metadata(scope)?;
    hierarchy::write(&db, &meta)?;
    let scale = match (meta.meters_per_unit, meta.linear_units) {
        (Some(scale), _) => scale,
        (None, None) => 1.,
        (None, Some(unit)) => {
            return Err(invalid(format!("unrecognized source length unit {unit}")).into());
        }
    };
    let up = meta.up.unwrap_or([0., 0., 1.]);
    drop(meta);

    write_json(&dir.join("views_and_sets.json"), &views)?;
    db.execute_batch(include_str!("metadata_indexes.sql"))?;
    eprintln!("Building drawing GLBs");
    let drawings = surfaces::write(dir, &db, &geo, &source, scale, up)?;
    write_json(&dir.join("drawings.json"), &drawings)?;
    eprintln!("Building assembly reports");
    reports::write(dir, &db, &drawings, &source)?;
    db.execute_batch("COMMIT")?;
    reports::manifest(
        dir,
        &db,
        &geo,
        &drawings,
        &json!({"file":source,"bytes":fs::metadata(input)?.len(),"sha256":digest(input)?,"native_version":doc.version()}),
        scale,
        up,
    )?;
    Ok(())
}
