//! Export placed models as GLBs with native field and resource sidecars.
mod glb;
use crate::{Asset, Document, Result, invalid};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Component, Path, PathBuf},
};
#[derive(Default, Serialize, Debug)]
pub struct ModelStats {
    pub geometries: usize,
    pub instances: usize,
    pub paths: usize,
    pub property_attributes: usize,
    pub vertex_slots: u64,
    pub unique_triangles: u64,
    pub placed_triangles: u64,
    pub unique_line_segments: u64,
    pub unique_points: u64,
    pub non_mesh_records: usize,
    pub empty_primitives: usize,
    pub omitted_normal_arrays: usize,
}
#[derive(Serialize)]
pub struct Report {
    pub version: u32,
    pub models: Vec<ModelStats>,
    pub resources: usize,
    pub asset_files: usize,
    pub unresolved_files: usize,
}
fn json_file(path: PathBuf, value: &impl Serialize) -> Result<()> {
    let mut w = BufWriter::new(File::create(path)?);
    serde_json::to_writer(&mut w, value)?;
    w.flush()
}
fn extension(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(&[255, 216, 255]) {
        "jpg"
    } else if bytes.starts_with(b"DDS ") {
        "dds"
    } else if bytes.starts_with(b"BM") {
        "bmp"
    } else if bytes.starts_with(b"GIF8") {
        "gif"
    } else {
        "bin"
    }
}
struct Resources<'a> {
    dir: &'a Path,
    doc: &'a Document,
    references: Option<crate::ExternalReferences>,
    search: Vec<PathBuf>,
    chunks: HashMap<String, String>,
    external: HashMap<PathBuf, String>,
    rows: Vec<Value>,
    missing: usize,
}
impl Resources<'_> {
    fn save(&self, id: &str, b: &[u8]) -> Result<String> {
        let file = format!("resources/{id}.{}", extension(b));
        fs::write(self.dir.join(&file), b)?;
        Ok(file)
    }
    fn load_external(&mut self, source: &str) -> Result<(Option<String>, &'static str)> {
        if source.is_empty() {
            return Ok((None, "empty_path"));
        }
        let key = source
            .strip_prefix("nwd:///.#")
            .or_else(|| source.strip_prefix("nwd:.#"))
            .map(|k| format!("nwd:{k}"));
        if let Some(file) = self.chunks.get(key.as_deref().unwrap_or(source)) {
            return Ok((Some(file.clone()), "embedded_chunk"));
        }
        let normalized = source.replace('\\', "/");
        let path = Path::new(&normalized);
        // Prefer the exact saved relative path beside the NWD before filename fallback.
        if path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        {
            let owner = &self.search[0];
            if let Ok(p) = owner.join(path).canonicalize()
                && p.starts_with(owner)
                && p.is_file()
            {
                return self.copy_external(p);
            }
        }
        let mut found = Vec::new();
        for root in &self.search {
            let Some(name) = path.file_name() else {
                continue;
            };
            let mut candidates = vec![root.join(name)];
            if path
                .components()
                .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
            {
                candidates.insert(0, root.join(path))
            } else if path.is_absolute() && path.starts_with(root) {
                candidates.insert(0, path.to_owned())
            }
            for candidate in candidates {
                if let Ok(p) = candidate.canonicalize()
                    && p.starts_with(root)
                    && p.is_file()
                    && !found.contains(&p)
                {
                    found.push(p)
                }
            }
        }
        if found.len() != 1 {
            return Ok((
                None,
                if found.is_empty() {
                    "missing"
                } else {
                    "ambiguous"
                },
            ));
        }
        self.copy_external(found.pop().unwrap())
    }
    fn copy_external(&mut self, p: PathBuf) -> Result<(Option<String>, &'static str)> {
        if let Some(file) = self.external.get(&p) {
            return Ok((Some(file.clone()), "external"));
        }
        check!(
            fs::metadata(&p)?.len() <= self.doc.limits.decoded_bytes as u64,
            "external resource too large"
        );
        let bytes = fs::read(&p)?;
        let file = self.save(&format!("external-{}", self.external.len()), &bytes)?;
        self.external.insert(p, file.clone());
        Ok((Some(file), "external"))
    }
    fn asset(&mut self, owner: &str, a: &Asset) -> Result<Option<String>> {
        let first = self.rows.len();
        let mut base_color = None;
        let mut embedded = HashMap::new();
        for (i, f) in a.files.iter().enumerate() {
            if let Some(b) = &f.bytes {
                let file = self.save(&format!("{owner}-{i}"), b)?;
                embedded.entry(f.name.as_str()).or_insert(file.clone());
                self.rows.push(
                    json!({"owner":owner,"alias":f.name,"file":file,"status":"embedded_asset"}),
                )
            }
        }
        let mut refs: Vec<_> = a
            .files
            .iter()
            .filter_map(|f| f.path.as_ref().map(|p| (f.name.clone(), p.clone())))
            .collect();
        if let Some(s) = &a.json
            && !s.is_empty()
        {
            let data: Value = serde_json::from_str(s)?;
            base_color = base_color_alias(&data).map(str::to_owned);
            if let Some(mats) = data["materials"].as_object() {
                for mat in mats.values() {
                    if let Some(uris) = mat["properties"]["uris"].as_object() {
                        for (usage, u) in uris {
                            if usage == "thumbnail" {
                                continue;
                            }
                            if let Some(values) = u["values"].as_array() {
                                for uri in values.iter().filter_map(Value::as_str) {
                                    if !uri.is_empty()
                                        && !refs.iter().any(|(alias, _)| alias == uri)
                                        && !embedded.contains_key(uri)
                                    {
                                        refs.push((uri.into(), uri.into()))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let stored_count = a.files.iter().filter(|f| f.path.is_some()).count();
        for (i, (alias, path)) in refs.into_iter().enumerate() {
            let is_file = i < stored_count;
            let resolved = if is_file {
                self.references
                    .as_ref()
                    .map_or(path.as_str(), |r| r.read_path(&path))
            } else {
                &path
            }
            .to_owned();
            let (file, status) = if let Some(file) = embedded
                .get(path.as_str())
                .or_else(|| embedded.get(alias.as_str()))
            {
                (Some(file.clone()), "embedded_alias")
            } else {
                self.load_external(&resolved)?
            };
            if file.is_none() {
                self.missing += 1
            }
            self.rows.push(
                json!({"owner":owner,"alias":alias,"requested":path,"readPath":resolved,"file":file,"status":status}),
            );
        }
        Ok(base_color.and_then(|alias| {
            self.rows[first..]
                .iter()
                .filter(|row| row["alias"].as_str() == Some(&alias))
                .filter_map(|row| row["file"].as_str())
                .find(|p| p.ends_with(".png") || p.ends_with(".jpg"))
                .map(str::to_owned)
        }))
    }
}
// A bitmap can also be a bump map, cutout, or thumbnail. Bind only an explicit
// diffuse connection with one enabled bitmap. All other URIs stay in the manifest.
fn base_color_alias(data: &Value) -> Option<&str> {
    let [root] = data["userassets"].as_array()?.as_slice() else {
        return None;
    };
    let materials = &data["materials"];
    let color = &materials[root.as_str()?]["properties"]["colors"]["generic_diffuse"];
    if color["IsConnectionEnabled"].as_bool() == Some(false) {
        return None;
    }
    let [connection] = color["connections"].as_array()?.as_slice() else {
        return None;
    };
    let uri = &materials[connection.as_str()?]["properties"]["uris"]["unifiedbitmap_Bitmap"];
    let [alias] = uri["values"].as_array()?.as_slice() else {
        return None;
    };
    alias.as_str()
}
fn extract_to(doc: &Document, input: &Path, dir: &Path, search: &[PathBuf]) -> Result<Report> {
    let mut roots = vec![
        input
            .canonicalize()?
            .parent()
            .ok_or_else(|| invalid("missing model directory"))?
            .to_owned(),
    ];
    for p in search {
        roots.push(p.canonicalize()?)
    }
    fs::create_dir(dir.join("resources"))?;
    let mut res = Resources {
        dir,
        doc,
        references: doc.external_references()?,
        search: roots,
        chunks: HashMap::new(),
        external: HashMap::new(),
        rows: vec![],
        missing: 0,
    };
    let mut chunks = Vec::new();
    for (id, c) in doc.chunks().iter().enumerate() {
        if c.name.starts_with("nwd:") {
            let b = doc.read_resource(id)?;
            let path = res.save(&format!("chunk-{id}"), &b)?;
            res.chunks.entry(c.name.clone()).or_insert(path.clone());
            chunks.push(json!({"chunk":id,"name":c.name,"file":path}))
        }
    }
    let mut report = Report {
        version: doc.version(),
        models: vec![],
        resources: chunks.len(),
        asset_files: 0,
        unresolved_files: 0,
    };
    let mut names = Vec::new();
    for (id, name) in doc.model_names().into_iter().enumerate() {
        let mut meta = doc.read_metadata(name)?;
        let prefix = format!("model-{id}");
        let mut stats = ModelStats {
            paths: meta.paths.len(),
            property_attributes: meta.property_attribute_count,
            ..Default::default()
        };
        json_file(dir.join(format!("{prefix}.metadata.json")), &meta)?;
        let mut graph_assets = Vec::new();
        for (graph, g) in meta.graphs.iter_mut().enumerate() {
            for (i, o) in g.objects.iter_mut().enumerate() {
                if let Some(a) = o.asset.take() {
                    graph_assets.push((graph, i, a));
                }
            }
        }
        let hierarchy = glb::Hierarchy::from_metadata(meta)?;
        let m = doc.read_model(name)?;
        stats.geometries = m.geometry_count;
        stats.instances = m.instances.len();
        let mut color_maps = Vec::with_capacity(m.assets.len());
        for (i, a) in m.assets.iter().enumerate() {
            color_maps.push(res.asset(&format!("{prefix}-asset-{i}"), a)?)
        }
        for (graph, i, a) in graph_assets {
            res.asset(&format!("{prefix}-graph-{graph}-object-{i}"), &a)?;
        }
        json_file(dir.join(format!("{prefix}.model.json")), &m)?;
        let files = glb::Scene {
            dir,
            prefix: &prefix,
            model: &m,
            hierarchy: &hierarchy,
            color_maps: &color_maps,
        }
        .write(doc, &mut stats)?;
        let mut entry = json!({"name":name,"model":format!("{prefix}.model.json"),"metadata":format!("{prefix}.metadata.json"),"special":format!("{prefix}.special.jsonl")});
        if let [one] = files.as_slice() {
            entry["glb"] = json!(one);
        } else {
            entry["glbs"] = json!(files);
        }
        names.push(entry);
        report.models.push(stats);
    }
    check!(!names.is_empty(), "no embedded NWD geometry store");
    report.asset_files = res.rows.len();
    report.unresolved_files = res.missing;
    json_file(
        dir.join("manifest.json"),
        &json!({"models":names,"chunks":chunks,"assetFiles":res.rows,"summary":report}),
    )?;
    Ok(report)
}
/// Extract to a new directory. Each manifest model has a `glb` filename or
/// an ordered `glbs` array for multipart exports. Each part uses the same
/// coordinate system and includes the hierarchy branches of its placements.
/// A failure removes only this invocation's staging directory.
pub fn extract(input: &Path, destination: &Path, search: &[PathBuf]) -> Result<Report> {
    check!(!destination.exists(), "output directory already exists");
    let doc = Document::open(input)?;
    staged(destination, |temp| extract_to(&doc, input, temp, search))
}
pub(crate) fn staged<T>(destination: &Path, write: impl FnOnce(&Path) -> Result<T>) -> Result<T> {
    check!(!destination.exists(), "output directory already exists");
    let parent = destination
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(
        ".nwd-extract-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    fs::create_dir(&temp)?;
    let result = (|| {
        fs::write(temp.join(".gitignore"), b"*\n")?;
        let report = write(&temp)?;
        check!(
            !destination.exists(),
            "output directory appeared during extraction"
        );
        fs::rename(&temp, destination)?;
        Ok(report)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&temp);
    }
    result
}
