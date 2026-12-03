use crate::{Document, Result, binary::Cursor, invalid};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct PathRemap {
    pub original_path: String,
    pub remapped_path: String,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct ExternalReferences {
    #[serde(rename = "Type")]
    pub kind: String,
    pub version: u32,
    #[serde(default)]
    pub saved_filename: String,
    pub table: Vec<PathRemap>,
}
impl ExternalReferences {
    pub fn read_path<'a>(&'a self, original: &'a str) -> &'a str {
        if original.is_empty() {
            return original;
        }
        self.table
            .iter()
            .rev()
            .find(|e| e.original_path == original)
            .map_or(original, |e| e.remapped_path.as_str())
    }
}
#[derive(Debug, Serialize)]
pub struct Camera {
    pub projection: u32,
    pub position: [f64; 3],
    pub orientation_xyzw: [f64; 4],
    pub aspect: f64,
    pub vertical_extent: f64,
    pub near: f64,
    pub far: f64,
    pub offsets: Option<[f64; 2]>,
}
#[derive(Default, Debug, Serialize)]
pub struct ViewFields {
    pub numbers: Vec<f64>,
    pub integers: Vec<u32>,
    pub strings: Vec<Option<String>>,
}
impl ViewFields {
    fn numbers(&mut self, r: &mut Cursor, n: usize) -> Result<()> {
        for _ in 0..n {
            self.numbers.push(r.f64()?)
        }
        Ok(())
    }
    fn integer(&mut self, r: &mut Cursor, max: u32) -> Result<()> {
        let x = r.u32()?;
        check!(x <= max, "invalid viewpoint enum");
        self.integers.push(x);
        Ok(())
    }
}
#[derive(Debug, Serialize)]
pub struct Viewpoint {
    pub parts: u32,
    pub camera: Option<Camera>,
    pub viewer: ViewFields,
    pub state: ViewFields,
    pub declared_planes: u32,
    pub planes: Vec<ViewFields>,
    pub clip_set: ViewFields,
}
impl Viewpoint {
    fn decode(data: &[u8], v: u32) -> Result<Self> {
        let mut r = Cursor::new(data);
        let view = Self::read(&mut r, v)?;
        r.exact()?;
        Ok(view)
    }
    pub(crate) fn read(r: &mut Cursor, v: u32) -> Result<Self> {
        check!(v >= 46, "unsupported legacy viewpoint");
        let parts = r.u32()?;
        check!(parts & !4095 == 0, "unrecognized viewpoint fields");
        let camera = if parts & 1 != 0 {
            let projection = r.u32()?;
            check!(projection <= 1, "invalid camera projection");
            let mut position = [0.; 3];
            for x in &mut position {
                *x = r.f64()?
            }
            let mut orientation_xyzw = [0.; 4];
            for x in &mut orientation_xyzw {
                *x = r.f64()?
            }
            Some(Camera {
                projection,
                position,
                orientation_xyzw,
                aspect: r.f64()?,
                vertical_extent: r.f64()?,
                near: r.f64()?,
                far: r.f64()?,
                offsets: if v >= 425 {
                    Some([r.f64()?, r.f64()?])
                } else {
                    None
                },
            })
        } else {
            None
        };
        let mut viewer = ViewFields::default();
        if parts & 2 != 0 {
            viewer.numbers(r, 4)?;
            viewer.strings.push(r.string()?);
            viewer.integer(r, u32::MAX)?;
            viewer.numbers(r, 3)?;
            for _ in 0..3 {
                viewer.integer(r, 1)?
            }
            if v >= 50 {
                viewer.numbers(r, 2)?
            }
            if v >= 55 {
                viewer.integer(r, 1)?
            }
        }
        let mut state = ViewFields::default();
        for (bit, n) in [(4, 3), (8, 1), (16, 1), (32, 1)] {
            if parts & bit != 0 {
                state.numbers(r, n)?
            }
        }
        if parts & 64 != 0 {
            state.integer(r, if v < 120 { 12 } else { 699 })?
        }
        if parts & 128 != 0 {
            state.numbers(r, 2)?
        }
        if parts & 256 != 0 {
            state.integer(r, 3)?
        }
        if parts & 512 != 0 {
            state.integer(r, 4)?
        }
        if parts & 1024 != 0 {
            state.numbers(r, 1)?
        }
        if parts & 2048 != 0 {
            state.integer(r, u32::MAX)?
        }
        if v >= 425 {
            for _ in 0..2 {
                state.numbers(r, 1)?;
                state.integer(r, u32::MAX)?
            }
            state.integer(r, u32::MAX)?;
            state.numbers(r, 3)?
        }
        let read_plane = |r: &mut Cursor| -> Result<ViewFields> {
            let mut p = ViewFields::default();
            p.integer(r, if v >= 116 { u32::MAX } else { 1 })?;
            p.integer(r, u32::MAX)?;
            p.numbers(r, if v >= 116 { 9 } else { 5 })?;
            Ok(p)
        };
        let mut planes = Vec::new();
        if v < 116 {
            planes.push(read_plane(r)?)
        }
        let declared_planes = r.u32()?;
        check!(
            declared_planes <= 6 && (v < 116 || declared_planes == 6),
            "invalid clip plane count"
        );
        for _ in planes.len()..declared_planes as usize {
            planes.push(read_plane(r)?)
        }
        let mut clip_set = ViewFields::default();
        clip_set.integer(r, 1)?;
        clip_set.integer(r, u32::MAX)?;
        clip_set.numbers(r, 6)?;
        if v >= 107 {
            clip_set.integer(r, u32::MAX)?;
            clip_set.integer(r, 1)?;
            clip_set.numbers(r, 6)?
        }
        if v >= 118 {
            clip_set.numbers(r, 4)?
        }
        Ok(Self {
            parts,
            camera,
            viewer,
            state,
            declared_planes,
            planes,
            clip_set,
        })
    }
}
impl Document {
    pub fn external_references(&self) -> Result<Option<ExternalReferences>> {
        let Some(i) = self.named("", "LcOpXRefTable")? else {
            return Ok(None);
        };
        let bytes = self.read_chunk(i)?;
        let mut r = Cursor::new(&bytes);
        let json = r.string()?.ok_or_else(|| invalid("null XRef table"))?;
        r.exact()?;
        let table: ExternalReferences = serde_json::from_str(&json)?;
        check!(
            table.kind == "XRefTable"
                && table.version == 1
                && table.table.len() <= self.limits.objects,
            "unsupported XRef table"
        );
        Ok(Some(table))
    }
    pub fn read_viewpoint(&self, index: usize) -> Result<Viewpoint> {
        let leaf = self.chunk(index)?.name.rsplit('\\').next().unwrap_or("");
        check!(
            matches!(
                leaf,
                "LcOpCurrentViewElement"
                    | "LcOpHomeViewElement"
                    | "LcOpPlanViewElement"
                    | "LcOpSectionViewElement"
            ),
            "chunk is not a standalone viewpoint"
        );
        Viewpoint::decode(&self.read_chunk(index)?, self.version())
    }
}
