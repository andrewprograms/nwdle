CREATE TABLE vertex_data(geometry_id INTEGER PRIMARY KEY,type INTEGER,render_vertices INTEGER,position_xyz BLOB,position_index BLOB,normal_xyz BLOB,uv BLOB,rgba BLOB,strip_lengths BLOB,corner_indices BLOB,point_flag INTEGER);

CREATE TABLE text_data(geometry_id INTEGER PRIMARY KEY,label TEXT,native_parameters_json TEXT,style_index INTEGER);

CREATE TABLE undecoded(geometry_id INTEGER PRIMARY KEY,type INTEGER,reason TEXT,record_zlib BLOB);

CREATE TABLE original_geometry(section_name TEXT PRIMARY KEY,section_bytes BLOB);
