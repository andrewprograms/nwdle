use nwdle::{Document, Result, export};
use serde_json::json;
use std::{
    env,
    ffi::OsString,
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};
const USAGE: &str = "nwdle inspect FILE\nnwdle tree FILE [--model INDEX]\nnwdle geometry FILE RECORD [--model INDEX]\nnwdle properties FILE PATH_ID [--model INDEX]\nnwdle view FILE CHUNK_INDEX\nnwdle chunk|resource FILE CHUNK_INDEX --out FILE\nnwdle assembly FILE --out NEW_DIRECTORY\nnwdle extract FILE --out NEW_DIRECTORY [--search DIRECTORY ...]";
fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn number(v: Option<&OsString>) -> Result<usize> {
    v.and_then(|v| v.to_str())
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| bad("expected numeric index"))
}
fn model_arg(args: &[OsString]) -> Result<usize> {
    match args {
        [] => Ok(0),
        [key, value] if key == "--model" => number(Some(value)),
        _ => Err(bad(USAGE)),
    }
}
fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let cmd = args.first().and_then(|v| v.to_str()).unwrap_or("--help");
    if matches!(cmd, "--help" | "-h" | "help") {
        println!("{USAGE}");
        return Ok(());
    }
    let input = Path::new(args.get(1).ok_or_else(|| bad(USAGE))?);
    let mut stdout = BufWriter::new(io::stdout().lock());
    match cmd {
        "inspect" if args.len() == 2 => {
            let d = Document::open(input)?;
            serde_json::to_writer_pretty(
                &mut stdout,
                &json!({"version":d.version(),"header":d.header(),"models":d.model_names(),"chunks":d.chunks()}),
            )?
        }
        "tree" => {
            let index = model_arg(&args[2..])?;
            let d = Document::open(input)?;
            let models = d.model_names();
            let name = models
                .get(index)
                .ok_or_else(|| bad("model index outside file"))?;
            let meta = d.read_metadata(name)?;
            for warning in &meta.warnings {
                eprintln!("{warning}")
            }
            for (i, p) in meta.paths.iter().enumerate() {
                serde_json::to_writer(
                    &mut stdout,
                    &json!({"path":i,"parent":p.parent,"name":meta.path_name(i),"object":p.object}),
                )?;
                stdout.write_all(b"\n")?
            }
        }
        "geometry" | "properties" if args.len() >= 3 => {
            let d = Document::open(input)?;
            let models = d.model_names();
            let scope = models
                .get(model_arg(&args[3..])?)
                .ok_or_else(|| bad("model index outside file"))?;
            let id = number(args.get(2))?;
            if cmd == "geometry" {
                let g = d.read_geometry(scope, id)?;
                serde_json::to_writer(
                    &mut stdout,
                    &json!({"geometry":g,"triangleIndices":g.triangles()}),
                )?;
            } else {
                let meta = d.read_metadata(scope)?;
                let path = meta
                    .paths
                    .get(id)
                    .ok_or_else(|| bad("path ID outside hierarchy"))?;
                let object = meta
                    .object(path.object)
                    .ok_or_else(|| bad("unresolved path object"))?;
                let mut attrs = Vec::new();
                for &address in object.attributes.iter().flatten() {
                    let graph = &meta.graphs[address.graph as usize];
                    let attr = &graph.objects[address.object as usize];
                    let string = |id: Option<u32>| id.and_then(|i| graph.strings.get(i as usize));
                    let name_pair = |id: Option<u32>| {
                        id.and_then(|i| graph.objects.get(i as usize))
                            .map(|o| o.strings.iter().map(|&s| string(s)).collect::<Vec<_>>())
                    };
                    let values: Vec<_> = attr
                        .properties
                        .iter()
                        .map(|p| {
                            let value = match p.value {
                                nwdle::Value::String(s) => json!(string(s)),
                                nwdle::Value::Reference(i) => {
                                    json!({"object":i,"names":name_pair(i)})
                                }
                                _ => json!(p.value),
                            };
                            json!({"name":name_pair(p.name),"tag":p.tag,"value":value})
                        })
                        .collect();
                    attrs.push(json!({"address":address,"name":string(attr.name),"class":name_pair(attr.class),"object":attr,"properties":values}));
                }
                serde_json::to_writer(
                    &mut stdout,
                    &json!({"path":id,"name":meta.path_name(id),"attributes":attrs}),
                )?;
            }
            stdout.write_all(b"\n")?;
        }
        "view" if args.len() == 3 => {
            let doc = Document::open(input)?;
            serde_json::to_writer(&mut stdout, &doc.read_viewpoint(number(args.get(2))?)?)?;
            stdout.write_all(b"\n")?;
        }
        "chunk" | "resource" if args.len() == 5 && args[3] == "--out" => {
            let d = Document::open(input)?;
            let id = number(args.get(2))?;
            let data = if cmd == "resource" {
                d.read_resource(id)?
            } else {
                d.read_chunk(id)?
            };
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&args[4])?;
            f.write_all(&data)?
        }
        "assembly" if args.len() == 4 && args[2] == "--out" => {
            nwdle::assembly::export(input, Path::new(&args[3]))?;
        }
        "extract" => {
            let mut dest = None;
            let mut search = Vec::new();
            let mut iter = args[2..].iter();
            while let Some(key) = iter.next() {
                let v = PathBuf::from(iter.next().ok_or_else(|| bad(USAGE))?);
                match key.to_str() {
                    Some("--out") if dest.is_none() => dest = Some(v),
                    Some("--search") => search.push(v),
                    _ => return Err(bad(USAGE)),
                }
            }
            let report = export::extract(
                input,
                &dest.ok_or_else(|| bad("extract requires --out NEW_DIRECTORY"))?,
                &search,
            )?;
            serde_json::to_writer_pretty(&mut stdout, &report)?
        }
        _ => return Err(bad(USAGE)),
    }
    if cmd == "inspect" || cmd == "extract" {
        stdout.write_all(b"\n")?
    }
    stdout.flush()
}
fn main() {
    if let Err(e) = run()
        && e.kind() != io::ErrorKind::BrokenPipe
    {
        eprintln!("nwdle: {e}");
        std::process::exit(1)
    }
}
