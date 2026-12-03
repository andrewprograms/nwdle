CREATE TABLE attribute(id INTEGER PRIMARY KEY, kind TEXT, name TEXT, category TEXT, category_key TEXT, flags INTEGER, other_json TEXT);

CREATE TABLE field(id INTEGER PRIMARY KEY, name TEXT, internal_name TEXT);

CREATE TABLE property(attribute_id INTEGER, ordinal INTEGER, field_id INTEGER, value_type INTEGER, value);

CREATE TABLE property_root(ordinal INTEGER PRIMARY KEY, attribute_id INTEGER, page INTEGER, wire_id INTEGER);

CREATE TABLE node(wire_id INTEGER PRIMARY KEY, name TEXT, class TEXT, class_key TEXT, flags INTEGER, guid_index INTEGER);

CREATE TABLE occurrence(path_id INTEGER PRIMARY KEY,parent_path INTEGER,drawing_id INTEGER,wire_id INTEGER);

CREATE TABLE node_attribute(wire_id INTEGER,slot INTEGER,root_ordinal INTEGER,inline_id INTEGER);

CREATE TABLE inline_attribute(id INTEGER PRIMARY KEY,kind TEXT,name TEXT,category TEXT,category_key TEXT,flags INTEGER,body_json TEXT);

CREATE TABLE partition(wire_id INTEGER PRIMARY KEY,name TEXT,source_path TEXT,fields_json TEXT);

CREATE TABLE guid(guid_index INTEGER PRIMARY KEY,guid TEXT);

CREATE TABLE material(id INTEGER PRIMARY KEY,diffuse_r REAL,diffuse_g REAL,diffuse_b REAL,transparency REAL,channels_json TEXT);

CREATE TABLE appearance(id INTEGER PRIMARY KEY,flags INTEGER,material_id INTEGER,asset_ref TEXT);

CREATE TABLE material_asset(id TEXT PRIMARY KEY,native_json TEXT,extra TEXT,files_json TEXT);

CREATE TABLE pose(id INTEGER PRIMARY KEY,class_id INTEGER,values_json TEXT);

CREATE TABLE geometry_ref(id INTEGER PRIMARY KEY,geometry_id INTEGER,bounds_source_json TEXT,origin_source_json TEXT,tolerance REAL,checksum INTEGER);

CREATE TABLE fragment(id INTEGER PRIMARY KEY,path_id INTEGER,geometry_id INTEGER,geometry_ref INTEGER,pose_id INTEGER,appearance_id INTEGER,primitive_count INTEGER,bits INTEGER,flags INTEGER,precision REAL);

CREATE TABLE geometry(id INTEGER PRIMARY KEY,type INTEGER,triangle_count INTEGER,annotation TEXT,native_non_surface BLOB);

CREATE TABLE saved_view(id INTEGER PRIMARY KEY,name TEXT,guid TEXT,camera_json TEXT,source_offset INTEGER,source_length INTEGER);

CREATE TABLE selection_set(id INTEGER PRIMARY KEY,name TEXT,guid TEXT,query_json TEXT,source_offset INTEGER,source_length INTEGER);

CREATE TABLE selection_member(set_id INTEGER,ordinal INTEGER,path_id INTEGER);

CREATE TABLE display_override(path_id INTEGER PRIMARY KEY,native_flags INTEGER);

CREATE TABLE source_section(name TEXT PRIMARY KEY,storage_flags INTEGER,original_offset INTEGER,original_length INTEGER,prefix_bytes INTEGER,index_bytes INTEGER,bytes BLOB);

CREATE TABLE document(key TEXT PRIMARY KEY,value TEXT);

CREATE TABLE drawing(id INTEGER PRIMARY KEY,name TEXT,area TEXT,discipline TEXT,source_file TEXT,root_path INTEGER,glb_file TEXT,sha256 TEXT,mesh_nodes INTEGER,placed_triangles INTEGER);

CREATE TABLE surface(fragment_id INTEGER PRIMARY KEY,drawing_id INTEGER,glb_node INTEGER,glb_mesh INTEGER,triangles INTEGER,UNIQUE(drawing_id,glb_node));

CREATE TABLE tag_evidence(path_id INTEGER,raw_value TEXT,tag TEXT,evidence TEXT,status TEXT);

CREATE TABLE tag_context(path_id INTEGER PRIMARY KEY,evidence_path INTEGER,tag TEXT,status TEXT);

CREATE TABLE named_feature(wire_id INTEGER,matched_term TEXT);

CREATE TABLE world_placement(fragment_id INTEGER PRIMARY KEY, matrix_source_mm_f64le BLOB NOT NULL);

CREATE TABLE text_style(style_index INTEGER PRIMARY KEY,font_name TEXT,native_number REAL,native_integers_json TEXT);

CREATE TABLE link(attribute_id INTEGER,ordinal INTEGER,label TEXT,target TEXT,category TEXT,category_key TEXT,anchor_coordinates_json TEXT,primary key(attribute_id,ordinal));
