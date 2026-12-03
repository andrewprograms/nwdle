"""Compare two assembly exports. Only reads files. Requires Python 3.11 or later."""
import argparse
import collections
import csv
import hashlib
import itertools
import json
from pathlib import Path
import sqlite3
import struct
import sys
import zlib


def read_json(path):
    return json.loads(path.read_bytes())


def fingerprint(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def database(path):
    return sqlite3.connect(path.resolve().as_uri() + "?mode=ro&immutable=1", uri=True)


KEYS = {"property": "attribute_id,ordinal", "node_attribute": "wire_id,slot",
        "selection_member": "set_id,ordinal", "tag_evidence": "path_id,evidence,raw_value",
        "named_feature": "wire_id,matched_term"}
PACKED = {"position_xyz", "position_index", "normal_xyz", "uv", "rgba",
          "strip_lengths", "corner_indices", "record_zlib"}


def compare_database(reference, actual, name, tables):
    a, b = (database(p / name) for p in (reference, actual))
    schema = "SELECT type,name,sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY type,name"
    diffs = {}
    def definitions(db):
        return [(kind, obj, sql.replace("\r\n","\n")) for kind,obj,sql in db.execute(schema)]
    if definitions(a) != definitions(b):
        print(f"{name} schema differs",flush=True)
        diffs["schema"] = 1
    for (table,) in a.execute("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name"):
        if tables and table not in tables:
            continue
        columns = list(a.execute(f'PRAGMA table_info("{table}")'))
        keys = KEYS.get(table) or ",".join(c[1] for c in sorted(columns, key=lambda c: c[5]) if c[5])
        names = [c[1] for c in columns]
        select = "*"
        if table == "property":
            names.append("SQLite value type")
            select = "*,typeof(value)"
        q = f'SELECT {select} FROM "{table}" ORDER BY {keys}'
        error = collections.Counter()
        n = 0
        for x, y in itertools.zip_longest(a.execute(q), b.execute(q)):
            n += 1
            if x == y:
                continue
            if x is None or y is None:
                error["missing/extra row"] += 1
                continue
            for col, left, right in zip(names, x, y):
                if left == right or (table == "drawing" and col == "sha256"):
                    continue
                if col in PACKED and left is not None and right is not None:
                    if zlib.decompress(left) == zlib.decompress(right):
                        continue
                if (col.endswith("_json") or (table == "document" and x[0] == "current_camera")) and left and right:
                    if json.loads(left) == json.loads(right):
                        continue
                error[col] += 1
        print(f"{name} {table} {n:,} rows  {dict(error)}", flush=True)
        if error:
            diffs[table] = dict(error)
    a.close()
    b.close()
    return diffs


def glb(path):
    with path.open("rb") as f:
        magic, version, size, length, typ = struct.unpack("<4sIII4s", f.read(20))
        assert (magic, version, size, typ) == (b"glTF", 2, path.stat().st_size, b"JSON")
        doc = json.loads(f.read(length))
        binary_len, typ = struct.unpack("<I4s", f.read(8))
        assert typ == b"BIN\0" and binary_len == size - f.tell()
        return doc, hashlib.file_digest(f, "sha256").digest()


def compare_files(ref, out):
    differences = {}
    expected = {p.relative_to(ref) for p in ref.rglob("*") if p.is_file() and p.name != ".gitignore"}
    actual = {p.relative_to(out) for p in out.rglob("*") if p.is_file() and p.name != ".gitignore"}
    required = {"DATA_GUIDE.md", "manifest.json", "drawings.json", "views_and_sets.json",
                "equipment_tag_candidates.csv", "property_fields.csv", "source_links.csv",
                "geometry.sqlite", "metadata.sqlite"}
    if not required.issubset(p.as_posix() for p in expected):
        raise ValueError("Reference directory is missing required assembly files")
    if expected != actual:
        differences["inventory"] = [str(p) for p in sorted(expected ^ actual)]
    for path in sorted(expected & actual):
        name = path.name
        if path.suffix == ".glb":
            l, lb = glb(ref / path)
            r, rb = glb(out / path)
            l["asset"].pop("generator", None)
            r["asset"].pop("generator", None)
            bad = [k for k in l.keys() | r.keys() if l.get(k) != r.get(k)]
            if lb != rb:
                bad.append("BIN")
            if bad:
                differences[str(path)] = bad
        elif path.suffix == ".csv":
            with (ref / path).open(encoding="utf-8-sig", newline="") as x, (out / path).open(encoding="utf-8-sig", newline="") as y:
                l,r = list(csv.reader(x)), list(csv.reader(y))
                if l != r:
                    differences[name] = {"reference":len(l), "actual":len(r), "rows":sum(v != w for v,w in itertools.zip_longest(l,r))}
        elif name == "drawings.json":
            l, r = read_json(ref/path),read_json(out/path)
            for folder, rows in ((ref,l),(out,r)):
                for row in rows:
                    sha = row.pop("sha256")
                    if row["surface_file"] and fingerprint(folder / row["surface_file"]) != sha:
                        differences[f"{folder.name} drawing hash"] = row["drawing_id"]
            if l != r:
                differences[name] = sorted({k for x,y in zip(l,r) for k in x.keys()|y.keys() if x.get(k) != y.get(k)})
                if len(l) != len(r):
                    differences[name].append("drawing count")
        elif name == "manifest.json":
            l,r = read_json(ref/path), read_json(out/path)
            for folder,manifest in ((ref,l),(out,r)):
                for f,spec in manifest["files"].items():
                    if (folder/f).stat().st_size != spec["bytes"] or fingerprint(folder/f) != spec["sha256"]:
                        differences[f"{folder.name} manifest hash"] = f
            # Guide prose, generator provenance, validation history and resulting file hashes vary.
            for key in ("source", "surface_files", "world_point_mapping", "glb_roots_already_apply_conversion"):
                if l["coordinates"].get(key) != r["coordinates"].get(key):
                    differences.setdefault(name, []).append("coordinates." + key)
            for k in ("source","tables","source_drawings","surface_glbs","areas","placed_triangles",
                      "fragment_totals_by_geometry_class","surface_less_drawings","geometry_channels",
                      "property_pages","tag_counts","distinct_tag_candidates","surface_hashes"):
                if l[k] != r[k]:
                    differences.setdefault(name,[]).append(k)
        elif path.suffix == ".json" and read_json(ref/path) != read_json(out/path):
            differences[name] = "content"
    print("Files",json.dumps(differences),flush=True)
    return differences


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("reference",type=Path)
    ap.add_argument("actual",type=Path)
    ap.add_argument("--only",choices=("files","geometry","metadata"))
    ap.add_argument("--tables",nargs="+",help="Limit the database comparison to these tables")
    args = ap.parse_args()
    failed = False
    if args.only in (None,"files"):
        failed |= bool(compare_files(args.reference,args.actual))
    for name in ("metadata","geometry"):
        if args.only in (None,name):
            failed |= bool(compare_database(args.reference,args.actual,name+".sqlite",args.tables))
    if not failed:
        print("Comparison passed",flush=True)
    sys.exit(int(failed))
