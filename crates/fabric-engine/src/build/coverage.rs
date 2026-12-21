//! What the row oracle compares, in one table.
//!
//! For each moved table, which fields of its payloads and which rows are compared against the rows
//! the grouping producer derives from today's flat model. Anything not covered names the flat
//! stage that sets it, so a later stage removes its entry and the oracle then covers it. The test
//! fails on an entry that is no longer needed (removing it leaves every design equal).
use fabric_model::normalized::Table;
use serde_json::Value;

/// Which fields of a payload are compared.
#[derive(Clone, Copy)]
pub enum Fields {
    All,
    /// Every field except these JSON pointers, each with the flat stage that sets it.
    Except(&'static [(&'static str, &'static str)]),
}

/// Which rows of a table are compared.
#[derive(Clone, Copy)]
pub enum RowSet {
    All,
    /// Only rows for which the predicate holds (on either side's payload), with the reason the
    /// others are not covered yet.
    Where(fn(&Value) -> bool, &'static str),
    /// The grouping producer may hold rows the term lowering does not (nodes and rows that a later
    /// stage adds, named by the reason); every term row must be there and equal.
    Subset(&'static str),
}

/// How a row of the term lowering is matched with a row of the grouping producer.
#[derive(Clone, Copy)]
pub enum Identity {
    /// The local key (an ordinal for a list, the relative path for a keyed table).
    Key,
    /// The string at a JSON pointer, within the same term: the key is not compared (a later stage
    /// shifts ordinals by adding rows), but the order of the matched rows must agree.
    Field(&'static str, &'static str),
}

#[derive(Clone, Copy)]
pub struct Coverage {
    pub table: Table,
    pub fields: Fields,
    pub rows: RowSet,
    pub identity: Identity,
}

pub const COVERAGE: &[Coverage] = &[
    Coverage {
        table: Table::Switches,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::Computes,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::Racks,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    // The positions of the placement (RT-ARCH-814 step 4b.3b): a rack row carries no `position_3d`
    // a frame derives, so the racks compare with the field null on both sides.
    Coverage {
        table: Table::PlacementFrames,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    // Installed optics and the patch panels that are rack inventory (RT-ARCH-814 step 4b.5a): both
    // are functions of the bound specification and the cell's place, so every field compares.
    Coverage {
        table: Table::Transceivers,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::Panels,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::DeviceRackPlacements,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::DeviceHardwareFacts,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    // The authored face offset and faceplate label of each port, and passive rack inventory
    // (RT-ARCH-814 step 4b.6-2): functions of the bound specification and the place of the cell.
    // `RackFaceGeometry` is not compared here: the grouping producer owns a rack's row at the
    // rack's own placement and forks a variant where two Rows face differently, the term track
    // gives it to the Row that holds the rack with the Row's own facing (decision of the stage);
    // the whole-model oracle (`expand_full`) compares it.
    Coverage {
        table: Table::PortFaces,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::PortFaceplateLabels,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::RackEquipment,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::ComponentStandIns,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::ComponentOmissions,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::AuxiliarySwitchKinds,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopologyScopes,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::GraphHierarchy,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoHierarchy,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoDeviceForwarding,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoInstances,
        // `fabric_terminals` (the terminals a cable ends on that are no port of a device or a
        // panel) is compared too. The first designs that have one are the two site-to-die
        // designs; the term rows carry them (RT-ARCH-959, `build::terminal_ends`).
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoLogicalLinks,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    // The fabric services (RT-ARCH-814 step 4b.5d-2): rows of the placement that holds every path
    // they name, the rule of the grouping producer.
    Coverage {
        table: Table::TopoFabricServiceResources,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoFabricServiceTransits,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoFabricServiceLinks,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
    Coverage {
        table: Table::TopoRequiredNvlinkPorts,
        fields: Fields::All,
        rows: RowSet::All,
        identity: Identity::Key,
    },
];

/// `value` without the excluded pointers.
pub fn project(value: &Value, fields: Fields) -> Value {
    let mut value = value.clone();
    if let Fields::Except(excluded) = fields {
        for (pointer, _) in excluded {
            remove_pointer(&mut value, pointer);
        }
    }
    value
}

/// Remove the leaf a JSON pointer names, if present.
pub fn remove_pointer(value: &mut Value, pointer: &str) {
    let Some((parent, last)) = pointer.rsplit_once('/') else {
        return;
    };
    let last = last.replace("~1", "/").replace("~0", "~");
    if let Some(Value::Object(map)) = value.pointer_mut(parent) {
        map.remove(&last);
    }
}
