use super::*;
use regex::Regex;
use rusqlite::types::ValueRef;
use std::collections::{BTreeSet, HashMap};
fn csv(dir: &Path, db: &Connection, file: &str, header: &[&str], query: &str) -> AnyResult<()> {
    use std::io::Write;
    let mut file = fs::File::create(dir.join(file))?;
    file.write_all(b"\xef\xbb\xbf")?;
    let mut w = csv::WriterBuilder::new()
        .terminator(csv::Terminator::CRLF)
        .from_writer(file);
    w.write_record(header)?;
    let mut st = db.prepare(query)?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        let mut record = Vec::new();
        for i in 0..header.len() {
            record.push(match r.get_ref(i)? {
                ValueRef::Null => String::new(),
                ValueRef::Text(t) => std::str::from_utf8(t)?.to_string(),
                ValueRef::Integer(v) => v.to_string(),
                ValueRef::Real(v) => v.to_string(),
                _ => return Err(invalid("binary CSV field").into()),
            });
        }
        w.write_record(record)?;
    }
    w.flush()?;
    Ok(())
}
fn tags(db: &Connection) -> AnyResult<()> {
    let equipment = Regex::new(
        r"(?i)(?:^|[| ])([A-Z]\d{3}-\d{2}-[A-Z]{2,}-\d{3,4}[A-Z]?(?:-[A-Z0-9]+)*)(?:$|[| ])",
    )?;
    let instrument =
        Regex::new(r"(?i)(?:^| )I_[^|]*\|((?:[A-Z]\d{3}-)?[A-Z]{2,5}-\d{5}[A-Z]?)(?:$|[| ])")?;
    let conveyor_area = Regex::new(r"(?i)-BC-\d{3,4}$")?;
    let full = Regex::new(r"^[A-Z0-9]+(?:-[A-Z0-9]+)+$")?;
    let area = Regex::new(r"(-[A-Z]{2}-)(\d{3})(-|$)")?;
    let feature = Regex::new(
        r"(?i)\b(guards?|tie[ -]back|safety gate|monorail|access platform|tie[ -]off)\b",
    )?;
    let mut stmt = db.prepare("SELECT wire_id,name FROM node WHERE name IS NOT NULL")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        if let Some(m) = feature.find(&name) {
            insert(
                db,
                "INSERT INTO named_feature VALUES(?,?)",
                params![id, m.as_str().to_lowercase()],
            )?;
        }
        if let Some(m) = equipment
            .captures(&name)
            .or_else(|| instrument.captures(&name))
            && !conveyor_area.is_match(&m[1])
        {
            let tag = area
                .replace(&m[1].to_uppercase(), "${1}0${2}${3}")
                .into_owned();
            insert(
                db,
                "INSERT INTO tag_evidence SELECT path_id,?,?,'CAD node name','candidate' FROM occurrence WHERE wire_id=?",
                params![name, tag, id],
            )?;
        }
    }
    let mut stmt=db.prepare("SELECT DISTINCT path_id,CAST(value AS TEXT) FROM path_properties WHERE category='AutoCAD' AND field='Tag'")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let path: u32 = r.get(0)?;
        let raw: Option<String> = r.get(1)?;
        let v = raw.as_deref().unwrap_or("").trim().to_uppercase();
        let tag = full.is_match(&v).then_some(v);
        insert(
            db,
            "INSERT INTO tag_evidence VALUES(?,?,?,'AutoCAD - Tag',?)",
            params![
                path,
                raw,
                tag,
                if tag.is_some() {
                    "candidate"
                } else {
                    "blank_or_placeholder"
                }
            ],
        )?;
    }
    let mut direct = HashMap::new();
    let mut q=db.prepare("SELECT path_id,CASE WHEN COUNT(DISTINCT tag)=1 THEN min(tag) END FROM tag_evidence WHERE tag IS NOT NULL GROUP BY path_id")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        direct.insert(r.get::<_, u32>(0)?, r.get::<_, Option<String>>(1)?);
    }
    let mut nearest = HashMap::new();
    let mut q = db.prepare("SELECT path_id,parent_path FROM occurrence ORDER BY path_id")?;
    let mut rows = q.query([])?;
    while let Some(r) = rows.next()? {
        let path: u32 = r.get(0)?;
        let par: Option<u32> = r.get(1)?;
        let owner = if direct.contains_key(&path) {
            Some(path)
        } else {
            par.and_then(|p| nearest.get(&p).copied())
        };
        if let Some(o) = owner {
            nearest.insert(path, o);
            let tag = &direct[&o];
            insert(
                db,
                "INSERT INTO tag_context VALUES(?,?,?,?)",
                params![
                    path,
                    o,
                    tag,
                    if tag.is_some() {
                        "candidate"
                    } else {
                        "ambiguous"
                    }
                ],
            )?
        }
    }
    Ok(())
}
pub(super) fn write(dir: &Path, db: &Connection, drawings: &[Json], source: &str) -> AnyResult<()> {
    tags(db)?;
    csv(
        dir,
        db,
        "property_fields.csv",
        &[
            "field_name",
            "internal_name",
            "stored_rows_in_deduplicated_attributes",
            "distinct_nonblank_values",
            "example_min",
            "example_max",
        ],
        "SELECT f.name,f.internal_name,count(*),count(DISTINCT nullif(trim(cast(p.value as text)),'')),min(nullif(trim(cast(p.value as text)),'')),max(nullif(trim(cast(p.value as text)),'')) FROM field f JOIN property p ON f.id=p.field_id GROUP BY f.id ORDER BY f.name COLLATE NOCASE,f.internal_name",
    )?;
    csv(
        dir,
        db,
        "source_links.csv",
        &[
            "source_label",
            "recorded_target",
            "category",
            "distinct_model_paths",
        ],
        "SELECT label,target,category,count(DISTINCT path_id) FROM path_links GROUP BY label,target,category ORDER BY target,label",
    )?;
    csv(
        dir,
        db,
        "equipment_tag_candidates.csv",
        &[
            "tag",
            "direct_evidence_paths",
            "drawings_with_direct_evidence",
            "surface_nodes_with_unambiguous_nearest_evidence",
        ],
        "WITH s AS (SELECT t.tag,count(*) AS n FROM tag_context t JOIN fragment f USING(path_id) JOIN surface ON surface.fragment_id=f.id GROUP BY t.tag) SELECT e.tag,count(DISTINCT e.path_id),count(DISTINCT o.drawing_id),coalesce(s.n,0) FROM tag_evidence e JOIN occurrence o USING(path_id) LEFT JOIN s ON s.tag=e.tag WHERE e.tag IS NOT NULL GROUP BY e.tag ORDER BY e.tag",
    )?;
    let surfaces = drawings
        .iter()
        .filter(|v| v["surface_file"].is_string())
        .count();
    let guide = include_str!("guide.md")
        .replace("{drawing_count}", &drawings.len().to_string())
        .replace("{surface_files}", &surfaces.to_string())
        .replace("{source_file}", source);
    fs::write(dir.join("DATA_GUIDE.md"), guide)?;
    Ok(())
}
pub(super) fn manifest(
    dir: &Path,
    db: &Connection,
    geo: &Connection,
    drawings: &[Json],
    source: &Json,
    scale: f64,
    up: [f64; 3],
) -> AnyResult<()> {
    let mut tables = json!({});
    for t in [
        "drawing",
        "surface",
        "occurrence",
        "node",
        "guid",
        "property_root",
        "attribute",
        "field",
        "property",
        "fragment",
        "world_placement",
        "geometry",
        "geometry_ref",
        "pose",
        "appearance",
        "material",
        "material_asset",
        "text_style",
        "saved_view",
        "selection_set",
        "selection_member",
        "display_override",
        "link",
        "source_section",
    ] {
        tables[t] = json!(db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
            r.get::<_, i64>(0)
        })?);
    }
    let mut files = json!({});
    for f in [
        "DATA_GUIDE.md",
        "drawings.json",
        "equipment_tag_candidates.csv",
        "geometry.sqlite",
        "metadata.sqlite",
        "property_fields.csv",
        "source_links.csv",
        "views_and_sets.json",
    ] {
        files[f] = json!({"bytes":fs::metadata(dir.join(f))?.len(),"sha256":digest(&dir.join(f))?});
    }
    let mut channels = vec![];
    let mut stmt=geo.prepare("SELECT type,count(*),count(normal_xyz),count(uv),count(rgba) FROM vertex_data GROUP BY type ORDER BY type")?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        channels.push(json!({
            "geometry_class": r.get::<_,i64>(0)?,
            "definitions": r.get::<_,u64>(1)?,
            "with_normals": r.get::<_,u64>(2)?,
            "with_uv": r.get::<_,u64>(3)?,
            "with_rgba": r.get::<_,u64>(4)?
        }));
    }
    let mut totals = json!({});
    let mut st=db.prepare("SELECT g.type,count(*) FROM fragment f JOIN geometry g ON g.id=f.geometry_id GROUP BY g.type")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        totals[r.get::<_, i64>(0)?.to_string()] = json!(r.get::<_, u64>(1)?);
    }
    let mut tc = vec![];
    let mut st=db.prepare("SELECT evidence,status,count(DISTINCT raw_value),count(DISTINCT tag) FROM tag_evidence GROUP BY evidence,status ORDER BY evidence,status")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        tc.push(json!({"source":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,"distinct_raw_values":r.get::<_,u64>(2)?,"distinct_candidates":r.get::<_,u64>(3)?}));
    }
    let count = |q: &str| db.query_row(q, [], |r| r.get::<_, u64>(0));
    let integrity =
        |c: &Connection| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0));
    let a = integrity(db)?;
    let b = integrity(geo)?;
    if a != "ok" || b != "ok" {
        return Err(invalid("assembly database integrity check failed").into());
    }
    let surface_glbs = drawings
        .iter()
        .filter(|d| d["surface_file"].is_string())
        .count();
    let empty_drawings = drawings
        .iter()
        .filter(|d| d["surface_file"].is_null())
        .map(|d| &d["name"])
        .collect::<Vec<_>>();
    let areas = drawings
        .iter()
        .filter_map(|d| d["area"].as_str())
        .collect::<BTreeSet<_>>();
    let mut values = json!({
        "source": source,
        "scope": "Local assembly inputs for this NWD snapshot",
        "coordinates": {
            "source_units_to_metres": scale, "source_up": up,
            "surface_files": "right-handed glTF Y-up metres",
            "glb_roots_already_apply_conversion": true
        },
        "tables": tables,
        "source_drawings": drawings.len(), "surface_glbs": surface_glbs,
        "areas": areas, "surface_less_drawings": empty_drawings,
        "placed_triangles": count("SELECT coalesce(sum(triangles),0) FROM surface")?,
        "fragment_totals_by_geometry_class": totals, "geometry_channels": channels,
        "property_pages": count("SELECT count(DISTINCT page) FROM property_root")?,
        "tag_counts": tc,
        "distinct_tag_candidates": count("SELECT count(DISTINCT tag) FROM tag_evidence")?,
        "files": files, "surface_hashes": "drawings.json"
    });
    let axis = if up[2] == 1. { "Z" } else { "Y" };
    let units = match scale {
        1. => "metres",
        0.001 => "millimetres",
        0.01 => "centimetres",
        0.3048 => "feet",
        0.0254 => "inches",
        _ => "model units",
    };
    let axes = if up[2] == 1. {
        ["x", "z", "-y"]
    } else {
        ["x", "y", "z"]
    };
    values["coordinates"]["source"] = json!(format!("right-handed {axis}-up {units}"));
    values["coordinates"]["world_point_mapping"] = json!(axes.map(|v| format!("{v} * {scale}")));
    let missing = count(
        "SELECT count(*) FROM fragment f JOIN geometry g ON g.id=f.geometry_id LEFT JOIN surface s ON s.fragment_id=f.id WHERE g.triangle_count>0 AND (s.fragment_id IS NULL OR s.triangles!=g.triangle_count)",
    )?;
    if missing != 0 {
        return Err(invalid(format!(
            "{missing} fragments are missing their surface placement"
        ))
        .into());
    }
    values["validation"] = json!({
        "metadata_database_integrity":a,"geometry_database_integrity":b,
        "missing_or_ambiguous_surface_links":missing,
        "triangles_in_distinct_definitions":count("SELECT coalesce(sum(triangle_count),0) FROM geometry")?,
        "annotations_checked":geo.query_row("SELECT count(*) FROM text_data",[],|r|r.get::<_,u64>(0))?,
    });
    write_json(&dir.join("manifest.json"), &values)
}
