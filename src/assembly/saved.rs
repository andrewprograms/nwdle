use super::*;
use crate::{Viewpoint, binary::Cursor};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Serialize)]
pub(super) struct Catalog {
    current_camera: Option<StoredCamera>,
    saved_views: Vec<SavedView>,
    selection_sets: Vec<SelectionSet>,
}
#[derive(Serialize)]
struct SavedView {
    id: usize,
    name: Option<String>,
    guid: Option<String>,
    camera: StoredCamera,
}
#[derive(Serialize)]
struct SelectionSet {
    id: usize,
    name: Option<String>,
    guid: Option<String>,
    stored_query: Option<Query>,
    serialized_path_references: usize,
}
#[derive(Serialize)]
struct StoredCamera {
    flags: u32,
    #[serde(flatten)]
    fields: Option<CameraFields>,
}
#[derive(Serialize)]
struct CameraFields {
    projection: u32,
    position_mm: [f64; 3],
    quaternion_xyzw: [f64; 4],
    parameters: Vec<f64>,
}
#[derive(Serialize)]
#[serde(untagged)]
enum Query {
    Condition {
        field: Json,
        native_flags: u32,
        native_operator: u32,
        value: Json,
        condition_prefix: Json,
    },
    Path([Option<String>; 2]),
    Locator {
        locator: String,
    },
    List(Vec<Query>),
}

fn guid(b: &[u8]) -> String {
    let order = [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15];
    let mut s = String::new();
    use std::fmt::Write;
    for (i, k) in order.into_iter().enumerate() {
        if [4, 6, 8, 10].contains(&i) {
            s.push('-')
        }
        write!(s, "{:02x}", b[k]).unwrap()
    }
    s
}
fn camera(v: &Viewpoint) -> StoredCamera {
    let fields = v.camera.as_ref().map(|c| {
        let mut parameters = vec![c.aspect, c.vertical_extent, c.near, c.far];
        parameters.extend(c.offsets.into_iter().flatten());
        CameraFields {
            projection: c.projection,
            position_mm: c.position,
            quaternion_xyzw: c.orientation_xyzw,
            parameters,
        }
    });
    StoredCamera {
        flags: v.parts,
        fields,
    }
}
fn pair(r: &mut Cursor, refs: &mut HashMap<u32, Json>) -> AnyResult<Json> {
    let id = r.u32()?;
    match id {
        0 => Ok(Json::Null),
        1 => refs
            .get(&r.u32()?)
            .cloned()
            .ok_or_else(|| invalid("unresolved search field").into()),
        _ => {
            let kind = r.u32()?;
            if !matches!(kind, 52 | 82) {
                return Err(invalid(format!("unexpected search field class {kind}")).into());
            }
            let p = json!([r.string()?, r.string()?]);
            refs.insert(id, p.clone());
            Ok(p)
        }
    }
}
fn read_selection(
    r: &mut Cursor,
    refs: &mut HashMap<u32, Json>,
    limit: usize,
) -> AnyResult<(Option<Query>, Vec<u32>)> {
    let mut q = Vec::new();
    let mut paths = Vec::new();
    let kind = r.u32()?;
    if kind == 1 {
        for _ in 0..r.count(limit)? {
            let cat = pair(r, refs)?;
            let field = pair(r, refs)?;
            let flags = r.u32()?;
            let op = r.u32()?;
            let tag = r.u32()?;
            let value = match tag {
                0 => Json::Null,
                4 | 9 => json!(r.string()?),
                1 | 6 | 7 | 10 | 11 => json!(r.f64()?),
                2 | 3 => json!(r.i32()?),
                _ => return Err(invalid("unsupported saved search value").into()),
            };
            q.push(Query::Condition {
                field,
                native_flags: flags,
                native_operator: op,
                value,
                condition_prefix: if cat.is_null() { json!(0) } else { cat },
            });
        }
    }
    match kind {
        0 | 1 => {
            let locator = if kind == 1 { r.string()? } else { None };
            if locator.as_deref() == Some("/") {
                // The assembly interchange table represents the root locator with its slash token.
                paths.push(u32::from(b'/'));
            } else if locator.as_deref().unwrap_or_default().is_empty() {
                for _ in 0..r.count(limit)? {
                    paths.push(r.u32()?)
                }
            } else if let Some(locator) = locator {
                q.push(Query::Locator { locator });
            }
            if kind == 1 {
                r.u32()?;
                r.u32()?;
            }
        }
        2 => {
            for _ in 0..r.count(limit)? {
                q.push(Query::Path([r.string()?, r.string()?]))
            }
            r.u32()?;
        }
        _ => return Err(invalid("unsupported selection kind").into()),
    }
    r.string()?;
    r.u64()?;
    let q = match q.len() {
        0 => None,
        1 => q.pop(),
        _ => Some(Query::List(q)),
    };
    Ok((q, paths))
}
fn items(
    r: &mut Cursor,
    doc: &Document,
    db: &Connection,
    views: &mut Vec<SavedView>,
    sets: &mut Vec<SelectionSet>,
    refs: &mut HashMap<u32, Json>,
    depth: usize,
) -> AnyResult<()> {
    if depth > 128 {
        return Err(invalid("excessive saved item nesting").into());
    }
    let limit = doc.limits.objects;
    let v = doc.version();
    for _ in 0..r.count(limit)? {
        let start = r.pos;
        let kind = r.u32()?;
        let name = r.string()?;
        for _ in 0..r.count(limit)? {
            r.string()?;
            r.string()?;
            r.u64()?;
            r.u64()?;
            r.i32()?;
        }
        let guid = if v >= 246 {
            r.align(4)?;
            Some(guid(r.take(16)?))
        } else {
            None
        };
        if v >= 410 && r.u32()? != 0 {
            return Err(invalid("unsupported saved item schema properties").into());
        }
        match kind {
            0 => {
                let cam = camera(&Viewpoint::read(r, v)?);
                let red = r.u32()?;
                let elements = r.u32()?;
                if red != 0 || elements != 0 {
                    return Err(invalid(format!(
                        "saved view has {red} redlines and {elements} element records"
                    ))
                    .into());
                }
                let id = views.len();
                insert(
                    db,
                    "INSERT INTO saved_view VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        name,
                        guid,
                        serde_json::to_string(&cam)?,
                        start,
                        r.pos - start
                    ],
                )?;
                views.push(SavedView {
                    id,
                    name,
                    guid,
                    camera: cam,
                });
            }
            5 => {
                let (query, paths) = read_selection(r, refs, limit)?;
                let id = sets.len();
                insert(
                    db,
                    "INSERT INTO selection_set VALUES(?,?,?,?,?,?)",
                    params![
                        id,
                        name,
                        guid,
                        query.as_ref().map(serde_json::to_string).transpose()?,
                        start,
                        r.pos - start
                    ],
                )?;
                for (i, path) in paths.iter().enumerate() {
                    insert(
                        db,
                        "INSERT INTO selection_member VALUES(?,?,?)",
                        params![id, i, path],
                    )?
                }
                sets.push(SelectionSet {
                    id,
                    name,
                    guid,
                    stored_query: query,
                    serialized_path_references: paths.len(),
                });
            }
            4 | 34 | 53 => items(r, doc, db, views, sets, refs, depth + 1)?,
            _ => return Err(invalid(format!("unsupported saved item {kind} at {start}")).into()),
        }
    }
    Ok(())
}
pub(super) fn write(doc: &Document, db: &Connection) -> AnyResult<Catalog> {
    let mut views = Vec::new();
    let mut sets = Vec::new();
    let mut current = None;
    for (id, c) in doc.chunks().iter().enumerate() {
        let leaf = c.name.rsplit('\\').next().unwrap();
        match leaf {
            "LcOpGuidStore" => {
                let bytes = doc.read_chunk(id)?;
                let mut r = Cursor::new(&bytes);
                if r.u32()? != 0 {
                    for i in 0..r.count(doc.limits.objects)? {
                        insert(
                            db,
                            "INSERT INTO guid VALUES(?,?)",
                            params![i + 1, guid(r.take(16)?)],
                        )?
                    }
                }
                r.exact()?;
            }
            "LcOpShadOverridesElement" if doc.version() >= 437 => {
                let bytes = doc.read_chunk(id)?;
                let mut r = Cursor::new(&bytes);
                for _ in 0..r.count(doc.limits.objects)? {
                    let path = r.u32()?;
                    let flags = u16::from_le_bytes(r.take(2)?.try_into()?);
                    insert(
                        db,
                        "INSERT INTO display_override VALUES(?,?)",
                        params![path, flags],
                    )?
                }
                if r.u32()? != 0 {
                    return Err(invalid("unsupported node-selected overrides").into());
                }
                r.exact()?;
            }
            "LcOpNwdStats" | "LcOpXRefTable" => {
                let b = doc.read_chunk(id)?;
                let s = Cursor::new(&b).string()?;
                insert(db, "INSERT INTO document VALUES(?,?)", params![leaf, s])?;
            }
            "LcOpCurrentViewElement" => {
                current = Some(camera(&doc.read_viewpoint(id)?));
                insert(
                    db,
                    "INSERT INTO document VALUES('current_camera',?)",
                    params![serde_json::to_string(&current)?],
                )?;
            }
            "LcOpSavedViewsElement" | "LcOpSelectionSetsElement" => {
                let b = doc.read_chunk(id)?;
                let mut r = Cursor::new(&b);
                items(
                    &mut r,
                    doc,
                    db,
                    &mut views,
                    &mut sets,
                    &mut HashMap::new(),
                    0,
                )?;
                r.exact()?;
            }
            _ => (),
        }
    }
    Ok(Catalog {
        current_camera: current,
        saved_views: views,
        selection_sets: sets,
    })
}
