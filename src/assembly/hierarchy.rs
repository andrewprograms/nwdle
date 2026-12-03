use super::*;
use crate::{Graph, Metadata, Object, Value};
use rusqlite::types::Value as Sql;
use std::collections::HashMap;
fn string(g: &Graph, id: Option<u32>) -> Option<&str> {
    id.and_then(|i| g.strings.get(i as usize))
        .map(String::as_str)
}
fn names(g: &Graph, id: Option<u32>) -> [Option<&str>; 2] {
    let obj = id.and_then(|i| g.objects.get(i as usize));
    [0, 1].map(|i| {
        obj.and_then(|o| o.strings.get(i))
            .and_then(|s| string(g, *s))
    })
}
fn value(g: &Graph, v: &Value) -> Json {
    match v {
        Value::Empty => Json::Null,
        Value::Number(n) => json!(n),
        Value::Signed(i) => json!(i),
        Value::Unsigned(i) => json!(i),
        Value::String(i) => json!(string(g, *i)),
        Value::Reference(i) => json!(names(g, *i)),
        Value::Vector(v) => json!(v),
    }
}
fn sql(v: &Json) -> Sql {
    match v {
        Json::Null => Sql::Null,
        Json::Number(n) => n
            .as_i64()
            .map_or_else(|| Sql::Real(n.as_f64().unwrap()), Sql::Integer),
        Json::String(s) => Sql::Text(s.clone()),
        v => Sql::Text(v.to_string()),
    }
}
fn body(g: &Graph, o: &Object) -> (&'static str, Json) {
    match o.kind {
        84 | 86 => (
            "property",
            Json::Array(
                o.properties
                    .iter()
                    .map(|p| json!([names(g, p.name), p.tag, value(g, &p.value)]))
                    .collect(),
            ),
        ),
        64 | 66 | 67 => ("property", json!([[names(g, o.class), 2, o.integers[0]]])),
        68 | 70 => (
            "property",
            json!([[names(g, o.class), 4, string(g, o.name)]]),
        ),
        74 | 76 => (
            "property",
            json!([[names(g, o.class), 4, string(g, o.strings[0])]]),
        ),
        31 => ("material", json!(o.numbers)),
        39..=41 => ("transform", json!([o.numbers, o.integers.first()])),
        200 => {
            let a = o
                .references
                .first()
                .copied()
                .flatten()
                .and_then(|i| g.objects[i as usize].asset.as_ref());
            (
                "extended_material",
                a.map(|a| json!([a.json, a.extra, super::scene::files(a)]))
                    .unwrap_or(Json::Null),
            )
        }
        77 | 79 => {
            let mut off = 0;
            let mut links = Vec::new();
            for (i, &r) in o.references.iter().enumerate() {
                let count = o.integers[i + 1] as usize;
                let pts = o.numbers[off..off + 3 * count]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .collect::<Vec<_>>();
                off += 3 * count;
                links.push(json!([
                    string(g, o.strings[2 * i]),
                    string(g, o.strings[2 * i + 1]),
                    names(g, r),
                    pts
                ]));
            }
            ("links", json!(links))
        }
        _ => ("native", json!(o)),
    }
}
type Fields = HashMap<[Option<String>; 2], usize>;
fn attribute(
    db: &Connection,
    g: &Graph,
    o: &Object,
    id: i64,
    kind: &str,
    payload: &Json,
    fields: &mut Fields,
) -> AnyResult<()> {
    let [cat, key] = names(g, o.class);
    let name = string(g, o.name);
    let other = (kind != "property").then(|| payload.to_string());
    insert(
        db,
        "INSERT INTO attribute VALUES(?,?,?,?,?,?,?)",
        params![id, kind, name, cat, key, o.flags, other],
    )?;
    if id < 0 {
        insert(
            db,
            "INSERT INTO inline_attribute VALUES(?,?,?,?,?,?,?)",
            params![-id, kind, name, cat, key, o.flags, payload.to_string()],
        )?;
    }
    let properties = if kind == "property" {
        payload.as_array().map(Vec::as_slice).unwrap_or_default()
    } else {
        &[]
    };
    for (i, p) in properties.iter().enumerate() {
        let pair = [0, 1].map(|j| p[0][j].as_str().map(str::to_owned));
        let fid = if let Some(&f) = fields.get(&pair) {
            f
        } else {
            let f = fields.len() + 1;
            insert(
                db,
                "INSERT INTO field VALUES(?,?,?)",
                params![f, pair[0], pair[1]],
            )?;
            fields.insert(pair, f);
            f
        };
        insert(
            db,
            "INSERT INTO property VALUES(?,?,?,?,?)",
            params![id, i, fid, p[1].as_u64(), sql(&p[2])],
        )?;
    }
    if kind == "links" {
        for (i, v) in payload.as_array().unwrap().iter().enumerate() {
            insert(
                db,
                "INSERT INTO link VALUES(?,?,?,?,?,?,?)",
                params![
                    id,
                    i,
                    v[0].as_str(),
                    v[1].as_str(),
                    v[2][0].as_str(),
                    v[2][1].as_str(),
                    v[3].to_string()
                ],
            )?;
        }
    }
    Ok(())
}

fn partition(g: &Graph, o: &Object) -> Json {
    let n = &o.numbers;
    let i = &o.integers;
    json!([
        "",
        i[2],
        i[0],
        &n[..3],
        i[3],
        string(g, o.strings[0]),
        i[4],
        i[5],
        i[6],
        n.get(3..9),
        i[7],
        string(g, o.strings[1]),
        i[8],
        string(g, o.strings[2]),
        n.get(9..),
        i.get(9..)
    ])
}
pub(super) fn write(db: &Connection, m: &Metadata) -> AnyResult<()> {
    let mut fields = Fields::new();
    let mut seen = HashMap::<String, i64>::new();
    let mut ordinal = 0;
    for (page, g) in m.graphs.iter().skip(2).enumerate() {
        let mut ids = HashMap::new();
        for &root in &g.roots {
            let o = &g.objects[root as usize];
            let id = if let Some(&id) = ids.get(&root) {
                id
            } else {
                let (kind, b) = body(g, o);
                let key =
                    json!([kind, string(g, o.name), names(g, o.class), o.flags, b]).to_string();
                let id = if let Some(&id) = seen.get(&key) {
                    id
                } else {
                    let id = seen.len() as i64 + 1;
                    attribute(db, g, o, id, kind, &b, &mut fields)?;
                    seen.insert(key, id);
                    id
                };
                ids.insert(root, id);
                id
            };
            insert(
                db,
                "INSERT INTO property_root VALUES(?,?,?,?)",
                params![ordinal, id, page, o.wire_id],
            )?;
            ordinal += 1;
        }
    }
    drop(seen);
    for (i, &root) in m.shared.roots.iter().enumerate() {
        let o = &m.shared.objects[root as usize];
        if o.kind == 102 {
            insert(
                db,
                "INSERT INTO text_style VALUES(?,?,?,?)",
                params![
                    i,
                    string(&m.shared, o.strings[0]),
                    o.numbers[0],
                    json!(o.integers).to_string()
                ],
            )?;
        }
    }
    let Some(g) = m.graphs.get(1) else {
        // Geometry-only containers carry native fragment path numbers without a logical tree.
        db.execute_batch(
            "INSERT INTO occurrence SELECT DISTINCT path_id,NULL,1,NULL FROM fragment",
        )?;
        return Ok(());
    };
    let mut next = 0;
    for o in &g.objects {
        if o.wire_id == 0 {
            continue;
        }
        if matches!(o.kind, 22 | 25 | 32 | 53) {
            let [class, key] = names(g, o.class);
            let guid = o.integers[usize::from(o.kind == 32)];
            insert(
                db,
                "INSERT INTO node VALUES(?,?,?,?,?,?)",
                params![
                    o.wire_id,
                    string(g, o.name),
                    class,
                    key,
                    o.flags,
                    (guid != 0).then_some(guid)
                ],
            )?;
            if o.kind == 32 {
                insert(
                    db,
                    "INSERT INTO partition VALUES(?,?,?,?)",
                    params![
                        o.wire_id,
                        string(g, o.name),
                        string(g, o.strings[2]),
                        partition(g, o).to_string()
                    ],
                )?;
            }
            for (i, a) in o.attributes.iter().enumerate() {
                let a = a.ok_or_else(|| invalid("unbound node attribute"))?;
                let (ord, inline) = if a.graph >= 2 {
                    next += 1;
                    (Some(next - 1), None)
                } else {
                    (None, Some(g.objects[a.object as usize].wire_id))
                };
                insert(
                    db,
                    "INSERT INTO node_attribute VALUES(?,?,?,?)",
                    params![o.wire_id, i, ord, inline],
                )?;
            }
        } else if o.class.is_some() || matches!(o.kind, 77 | 79 | 84 | 86 | 200 | 31 | 39..=41) {
            let (kind, b) = body(g, o);
            attribute(db, g, o, -i64::from(o.wire_id), kind, &b, &mut fields)?;
        }
    }
    if ordinal != next {
        return Err(invalid("property root binding count mismatch").into());
    }
    let mut drawings = Vec::with_capacity(m.paths.len());
    let mut drawing = 0;
    for (path, p) in m.paths.iter().enumerate() {
        let owner = match p.parent {
            None => 0,
            Some(0) => {
                drawing += 1;
                drawing
            }
            Some(i) => drawings[i as usize],
        };
        drawings.push(owner);
        insert(
            db,
            "INSERT INTO occurrence VALUES(?,?,?,?)",
            params![
                path,
                p.parent,
                owner,
                p.parent
                    .map(|_| g.objects[p.object.object as usize].wire_id)
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_cad_attributes_use_their_native_category_as_the_field() -> AnyResult<()> {
        let graph = Graph {
            strings: vec![
                "Handle".into(),
                "CadHandle".into(),
                "external.dwg".into(),
                "annotation".into(),
            ],
            objects: vec![Object {
                kind: 52,
                strings: vec![Some(0), Some(1)],
                ..Object::default()
            }],
            ..Graph::default()
        };
        let db = Connection::open_in_memory()?;
        db.execute_batch(include_str!("metadata_tables.sql"))?;
        let mut fields = Fields::new();
        for (kind, expected_type, expected_value) in [
            (66, 2, json!(17)),
            (70, 4, json!("external.dwg")),
            (76, 4, json!("annotation")),
        ] {
            let obj = Object {
                kind,
                class: Some(0),
                name: Some(2),
                strings: vec![Some(3)],
                integers: vec![17],
                ..Object::default()
            };
            let (name, payload) = body(&graph, &obj);
            assert_eq!(name, "property");
            attribute(
                &db,
                &graph,
                &obj,
                -i64::from(kind),
                name,
                &payload,
                &mut fields,
            )?;
            let (tag, value): (u32, Sql) = db.query_row(
                "SELECT value_type,value FROM property WHERE attribute_id=?",
                [-i64::from(kind)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            assert_eq!((tag, value), (expected_type, sql(&expected_value)));
        }
        assert_eq!(fields.len(), 1);
        Ok(())
    }
}
