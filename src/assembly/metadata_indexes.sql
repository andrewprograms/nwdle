CREATE INDEX property_field ON property(field_id);

CREATE INDEX property_attribute ON property(attribute_id);

CREATE INDEX occurrence_node ON occurrence(wire_id);

CREATE INDEX attr_owner ON node_attribute(wire_id);

CREATE INDEX attr_root ON node_attribute(root_ordinal);

CREATE INDEX occurrence_parent ON occurrence(parent_path);

CREATE INDEX fragment_path_geom on fragment(path_id,geometry_id);

CREATE INDEX property_root_attribute ON property_root(attribute_id);

CREATE INDEX node_attribute_inline ON node_attribute(inline_id);

CREATE INDEX occurrence_drawing ON occurrence(drawing_id);

CREATE INDEX fragment_geometry ON fragment(geometry_id);

CREATE INDEX attribute_category ON attribute(category);

CREATE INDEX selection_path ON selection_member(path_id);

CREATE VIEW node_attributes AS
 SELECT a.wire_id,a.slot,r.attribute_id FROM node_attribute a JOIN property_root r ON r.ordinal=a.root_ordinal
 UNION ALL SELECT wire_id,slot,-inline_id FROM node_attribute WHERE inline_id IS NOT NULL;

CREATE VIEW node_properties AS
 SELECT n.wire_id,n.slot,a.category,a.category_key,f.name AS field,f.internal_name AS field_key,p.value_type,p.value
 FROM node_attributes n JOIN attribute a ON a.id=n.attribute_id JOIN property p ON p.attribute_id=a.id JOIN field f ON f.id=p.field_id;

CREATE VIEW path_properties AS
 SELECT o.path_id,o.drawing_id,p.* FROM occurrence o JOIN node_properties p ON p.wire_id=o.wire_id;

CREATE VIEW surface_info AS
 SELECT s.drawing_id,s.glb_node,s.glb_mesh,s.fragment_id,f.path_id,f.geometry_id,o.wire_id,n.name,n.class,gg.guid,
 f.appearance_id,m.id AS material_id,m.diffuse_r,m.diffuse_g,m.diffuse_b,m.transparency,s.triangles
 FROM surface s JOIN fragment f ON f.id=s.fragment_id JOIN occurrence o ON o.path_id=f.path_id JOIN node n ON n.wire_id=o.wire_id
 LEFT JOIN guid gg ON gg.guid_index=n.guid_index LEFT JOIN appearance a ON a.id=f.appearance_id LEFT JOIN material m ON m.id=a.material_id;

CREATE INDEX tag_evidence_tag ON tag_evidence(tag);

CREATE INDEX tag_context_tag ON tag_context(tag);

CREATE INDEX named_feature_wire ON named_feature(wire_id);

CREATE VIEW drawing_file_reference AS SELECT o.path_id,o.drawing_id,n.wire_id,n.field,n.value FROM node_properties n JOIN occurrence o ON o.wire_id=n.wire_id WHERE n.category='Xref' OR n.field='Saved Path';

CREATE VIEW path_links as select o.path_id,o.drawing_id,l.* from node_attributes a join link l on a.attribute_id=l.attribute_id join occurrence o on o.wire_id=a.wire_id;

CREATE VIEW display_override_bytes as select path_id,native_flags,(native_flags & 255) as low_byte,((native_flags >> 8) & 255) as high_byte from display_override;
