CREATE TABLE snapshot(format TEXT PRIMARY KEY, top TEXT NOT NULL, components_indexed INTEGER NOT NULL);
CREATE TABLE source_artifact(path TEXT PRIMARY KEY, sha256 TEXT NOT NULL, kind TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE definition(id TEXT PRIMARY KEY, kind TEXT NOT NULL, endpoint INTEGER NOT NULL, location TEXT NOT NULL);
CREATE TABLE cell(owner TEXT, name TEXT, child TEXT NOT NULL, location TEXT NOT NULL, ordinal INTEGER NOT NULL, physical_name TEXT NOT NULL, specification TEXT, original_module TEXT NOT NULL, PRIMARY KEY(owner,name)) WITHOUT ROWID;
-- A shape maps bit positions to relative net numbers. A binding gives the
-- declared pin direction, base net, and occupied net bounds for reverse lookup.
CREATE TABLE wire_shape(shape INTEGER, position INTEGER, delta INTEGER NOT NULL, width INTEGER NOT NULL, PRIMARY KEY(shape,position)) WITHOUT ROWID;
CREATE TABLE wire_binding(owner TEXT, cell TEXT, pin TEXT, shape INTEGER NOT NULL, first INTEGER NOT NULL, step INTEGER NOT NULL, net INTEGER NOT NULL, least INTEGER NOT NULL, past INTEGER NOT NULL, PRIMARY KEY(owner,cell,pin)) WITHOUT ROWID;
CREATE VIEW wire_run AS
    SELECT b.owner,b.cell,b.pin,b.first+b.step*s.position AS first,b.step,s.width,b.net+s.delta AS net
    FROM wire_binding b JOIN wire_shape s ON b.shape=s.shape;
CREATE TABLE observation(address TEXT, name TEXT, value TEXT, evidence TEXT, location TEXT, PRIMARY KEY(address,name)) WITHOUT ROWID;
-- A bound alternative is recorded even when no installed definition chose it.
CREATE TABLE component_specification(id TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE component_binding(id TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE installed_component(term INTEGER PRIMARY KEY, binding TEXT NOT NULL);
CREATE VIEW component AS
    SELECT t.definition AS owner,
           json_set(json_remove(b.value,'$.specification_id'),'$.specification',json(s.value)) AS bound
    FROM installed_component i JOIN physical_term t ON t.id=i.term
    JOIN component_binding b ON b.id=i.binding
    JOIN component_specification s ON s.id=json_extract(b.value,'$.specification_id');
CREATE TABLE physical_port(owner TEXT, pin TEXT, terminal TEXT NOT NULL, PRIMARY KEY(owner,pin)) WITHOUT ROWID;
CREATE TABLE transfer(owner TEXT, inlet TEXT, outlet TEXT, ordinal INTEGER NOT NULL, PRIMARY KEY(owner,inlet,outlet)) WITHOUT ROWID;
CREATE TABLE physical_fact(term INTEGER, collection TEXT, key TEXT, value TEXT, PRIMARY KEY(term,collection,key)) WITHOUT ROWID;
CREATE TABLE design_fact(name TEXT PRIMARY KEY, value TEXT) WITHOUT ROWID;
CREATE TABLE authored_clause(owner TEXT, target TEXT, rule TEXT, value TEXT, sets TEXT, location TEXT);
CREATE TABLE physical_term(id INTEGER PRIMARY KEY, definition TEXT NOT NULL, base INTEGER, placements TEXT NOT NULL, reason TEXT);
CREATE TABLE incomplete(rule TEXT PRIMARY KEY, evidence TEXT NOT NULL);
CREATE TABLE context_edge(parent INTEGER, parent_context INTEGER, child INTEGER, first INTEGER, until INTEGER, context INTEGER, ordinal INTEGER NOT NULL, PRIMARY KEY(parent,parent_context,child,first)) WITHOUT ROWID;
CREATE TABLE variant(base INTEGER, context INTEGER, term INTEGER, PRIMARY KEY(base,context)) WITHOUT ROWID;
CREATE TABLE fact_override(term INTEGER, context INTEGER, collection TEXT, key TEXT, pointer TEXT, value TEXT, kind TEXT NOT NULL, PRIMARY KEY(term,context,collection,key,pointer)) WITHOUT ROWID;
CREATE TABLE validation(position INTEGER PRIMARY KEY, result TEXT NOT NULL);
CREATE TABLE assessment(name TEXT PRIMARY KEY, result TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE definition_assessment(term INTEGER, name TEXT, result TEXT NOT NULL, PRIMARY KEY(term,name)) WITHOUT ROWID;
CREATE TABLE device_choice(specification TEXT, region TEXT, ordinal INTEGER, result TEXT NOT NULL, PRIMARY KEY(specification,region,ordinal)) WITHOUT ROWID;
CREATE TABLE placement_context(term INTEGER, ordinal INTEGER, weight TEXT NOT NULL, first TEXT NOT NULL, facts TEXT NOT NULL, PRIMARY KEY(term,ordinal)) WITHOUT ROWID;
CREATE TABLE collection(name TEXT PRIMARY KEY, present INTEGER NOT NULL, ordering TEXT) WITHOUT ROWID;
CREATE TABLE row_rank(collection TEXT, placement INTEGER, key TEXT, rank INTEGER NOT NULL, PRIMARY KEY(collection,placement,key)) WITHOUT ROWID;
CREATE TABLE compiler(profile TEXT NOT NULL, frontend TEXT NOT NULL, version TEXT NOT NULL, constraints_profile TEXT NOT NULL);
