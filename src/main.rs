use nwdle::{Document, Result, export};
use serde_json::json;
use std::{
    env,
    ffi::OsStr,
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};
const USAGE: &str = "\
Usage:
  nwdle --extract FILE --output NEW_DIRECTORY [--search DIRECTORY]...
  nwdle inspect FILE
  nwdle tree FILE [--model INDEX]
  nwdle geometry FILE RECORD [--model INDEX]
  nwdle properties FILE PATH_ID [--model INDEX]
  nwdle view FILE CHUNK_INDEX
  nwdle chunk|resource FILE CHUNK_INDEX --output FILE
  nwdle assembly FILE --output NEW_DIRECTORY

Options:
  -h, --help           Display usage and available arguments
  -e, --extract        Extract contents (also: extract)
  -V, --version        Display program version
  -o, --output <PATH>  Output destination (also: --out)
      --search <DIR>   Search for external assets during extraction (repeatable)
      --model <INDEX>  Select a model by index (default: 0)";
fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg)
}
fn number(v: &OsStr) -> Result<usize> {
    v.to_str()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| bad("expected numeric index"))
}
fn run() -> Result<()> {
    let mut args = env::args_os().skip(1);
    if args.len() == 0 {
        println!("{USAGE}");
        return Ok(());
    }
    let mut positional = Vec::new();
    let mut extract = false;
    let mut output = None;
    let mut search = Vec::new();
    let mut model = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("-e" | "--extract") => extract = true,
            Some("-V" | "--version") => {
                println!("nwdle {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            Some("-o" | "--output" | "--out") => {
                if output.is_some() {
                    return Err(bad("output destination specified more than once"));
                }
                output = Some(PathBuf::from(
                    args.next().ok_or_else(|| bad("expected output path"))?,
                ));
            }
            Some("--search") => {
                search.push(PathBuf::from(
                    args.next()
                        .ok_or_else(|| bad("expected search directory"))?,
                ));
            }
            Some("--model") => {
                if model.is_some() {
                    return Err(bad("model index specified more than once"));
                }
                model = Some(number(
                    &args.next().ok_or_else(|| bad("expected model index"))?,
                )?);
            }
            Some("--") => {
                positional.extend(args);
                break;
            }
            _ => positional.push(arg),
        }
    }
    let (cmd, operands) = if extract {
        ("extract", positional.as_slice())
    } else {
        let (command, operands) = positional.split_first().ok_or_else(|| bad(USAGE))?;
        if command == "help" {
            println!("{USAGE}");
            return Ok(());
        }
        (command.to_str().ok_or_else(|| bad(USAGE))?, operands)
    };
    if (!search.is_empty() && cmd != "extract")
        || (model.is_some() && !matches!(cmd, "tree" | "geometry" | "properties"))
    {
        return Err(bad(USAGE));
    }
    let (input, rest) = operands.split_first().ok_or_else(|| bad(USAGE))?;
    let input = Path::new(input);
    let mut stdout = BufWriter::new(io::stdout().lock());
    match (cmd, rest, output.as_deref()) {
        ("inspect", [], None) => {
            let d = Document::open(input)?;
            serde_json::to_writer_pretty(
                &mut stdout,
                &json!({"version":d.version(),"header":d.header(),"models":d.model_names(),"chunks":d.chunks()}),
            )?
        }
        ("tree", [], None) => {
            let d = Document::open(input)?;
            let models = d.model_names();
            let name = models
                .get(model.unwrap_or(0))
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
        ("geometry" | "properties", [id], None) => {
            let d = Document::open(input)?;
            let models = d.model_names();
            let scope = models
                .get(model.unwrap_or(0))
                .ok_or_else(|| bad("model index outside file"))?;
            let id = number(id)?;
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
        ("view", [index], None) => {
            let doc = Document::open(input)?;
            serde_json::to_writer(&mut stdout, &doc.read_viewpoint(number(index)?)?)?;
            stdout.write_all(b"\n")?;
        }
        ("chunk" | "resource", [index], Some(dest)) => {
            let d = Document::open(input)?;
            let id = number(index)?;
            let data = if cmd == "resource" {
                d.read_resource(id)?
            } else {
                d.read_chunk(id)?
            };
            let mut f = OpenOptions::new().write(true).create_new(true).open(dest)?;
            f.write_all(&data)?
        }
        ("assembly", [], Some(dest)) => {
            nwdle::assembly::export(input, dest)?;
        }
        ("extract", [], Some(dest)) => {
            let report = export::extract(input, dest, &search)?;
            serde_json::to_writer_pretty(&mut stdout, &report)?
        }
        ("extract" | "assembly" | "chunk" | "resource", _, None) => {
            return Err(bad("missing output destination (-o, --output <PATH>)"));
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
