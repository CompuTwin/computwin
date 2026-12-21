CREATE UNIQUE INDEX physical_cell_name ON cell(owner,physical_name);
CREATE INDEX wire_delta ON wire_shape(shape,delta);
CREATE INDEX wire_binding_net ON wire_binding(owner,least);
CREATE UNIQUE INDEX base_definition ON physical_term(definition) WHERE base IS NULL;
