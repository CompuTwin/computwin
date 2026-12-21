"""Table definitions shared by the loaders (RT-ARCH-815). Column order is the CSV column order."""

# name -> [(column, sqlite type, duckdb type)]
TABLES = {
    "entity": [
        ("id", "INTEGER", "BIGINT"),
        ("kind", "TEXT", "VARCHAR"),
        ("label", "TEXT", "VARCHAR"),
        ("owner_path", "TEXT", "VARCHAR"),
        ("parent_id", "INTEGER", "BIGINT"),
        ("ref_json", "TEXT", "VARCHAR"),
        ("evidence_id", "INTEGER", "BIGINT"),
        ("n_relations", "INTEGER", "BIGINT"),
    ],
    "property": [
        ("entity_id", "INTEGER", "BIGINT"),
        ("name", "TEXT", "VARCHAR"),
        ("state", "TEXT", "VARCHAR"),
        ("value_json", "TEXT", "VARCHAR"),
        ("unit", "TEXT", "VARCHAR"),
        ("evidence_id", "INTEGER", "BIGINT"),
        ("extra_json", "TEXT", "VARCHAR"),
    ],
    "relation": [
        ("id", "INTEGER", "BIGINT"),
        ("kind", "TEXT", "VARCHAR"),
        ("ref_json", "TEXT", "VARCHAR"),
        ("facts_json", "TEXT", "VARCHAR"),
        ("evidence_id", "INTEGER", "BIGINT"),
    ],
    "incidence": [
        ("relation_id", "INTEGER", "BIGINT"),
        ("entity_id", "INTEGER", "BIGINT"),
        ("role", "TEXT", "VARCHAR"),
    ],
    "evidence": [
        ("id", "INTEGER", "BIGINT"),
        ("category", "TEXT", "VARCHAR"),
        ("method", "TEXT", "VARCHAR"),
        ("source_refs_json", "TEXT", "VARCHAR"),
    ],
    "hierarchy": [
        ("path", "TEXT", "VARCHAR"),
        ("parent_path", "TEXT", "VARCHAR"),
        ("kind", "TEXT", "VARCHAR"),
        ("local_id", "TEXT", "VARCHAR"),
        ("sibling_order", "INTEGER", "BIGINT"),
        ("traversal_order", "INTEGER", "BIGINT"),
    ],
    "specification": [("sha256", "TEXT", "VARCHAR"), ("json", "TEXT", "VARCHAR")],
    "membership": [("domain_id", "INTEGER", "BIGINT"), ("member_path", "TEXT", "VARCHAR")],
}

# SQLite clustering. entity, relation and evidence are rowid tables whose id is the rowid;
# the rest are WITHOUT ROWID tables clustered on their primary key.
SQLITE_PRIMARY_KEY = {
    "entity": "id",
    "relation": "id",
    "evidence": "id",
    "property": "entity_id, name",
    "incidence": "entity_id, relation_id",
    "hierarchy": "path",
    "specification": "sha256",
    "membership": "domain_id, member_path",
}
SQLITE_ROWID_TABLES = {"entity", "relation", "evidence"}
# Secondary indexes, created after the bulk load.
SQLITE_INDEXES = [
    "CREATE INDEX entity_label ON entity(label, owner_path)",
    "CREATE INDEX entity_kind ON entity(kind, id)",
    "CREATE INDEX entity_parent ON entity(parent_id)",
    "CREATE INDEX entity_owner ON entity(owner_path)",
    "CREATE INDEX property_value ON property(name, value_json)",
    "CREATE INDEX incidence_relation ON incidence(relation_id, entity_id)",
    "CREATE INDEX hierarchy_parent ON hierarchy(parent_path)",
]
# DuckDB "as designed": columnar tables stored in id order, zonemap pruning, no secondary
# indexes. The `duckdb_idx` variant adds ART indexes for the point-lookup columns.
DUCKDB_ART = [
    "CREATE INDEX entity_label ON entity(label, owner_path)",
    "CREATE INDEX entity_parent ON entity(parent_id)",
    "CREATE INDEX property_entity ON property(entity_id)",
    "CREATE INDEX incidence_entity ON incidence(entity_id)",
    "CREATE INDEX incidence_relation ON incidence(relation_id)",
    "CREATE INDEX hierarchy_parent ON hierarchy(parent_path)",
]
