//! Command implementations for the computwin binary.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use serde::ser::SerializeStruct;
use tracing::info;

use fabric_analysis::{articulation_points, FailureSimulator};
use fabric_artifacts::ArtifactOptions;
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, NodeType, Tier, TopologyMetadata};
use fabric_model::format_id::SystemModelFormat as PersistedModelFormat;
use fabric_model::{CableMedium, CutSheetOptions, CutSheetPanelContract, FieldMapping};
use fabric_reconcile::{
    fabric_to_observed, observed_to_fabric_def, reconcile, Evidence, Lens, ObservedTopology,
    ReconcileOptions,
};
#[cfg(test)]
use fabric_verify::design_validation::DesignValidationOptions;
use fabric_workspace::Workspace;

use crate::cli::{ChangeAction, CutSheetImportArgs, OutputFormat, ValidateFormat};

mod authority;
pub(crate) use self::authority::*;
mod view;
pub(crate) use self::view::*;
mod info;
pub(crate) use self::info::*;
mod analyze;
pub(crate) use self::analyze::*;
mod ports;
pub(crate) use self::ports::*;
mod trace;
pub(crate) use self::trace::*;
mod inspect;
pub(crate) use self::inspect::*;
mod simulate;
pub(crate) use self::simulate::*;
mod build;
pub(crate) use self::build::*;
mod graph_output;
pub(crate) use self::graph_output::*;
mod artifacts;
pub(crate) use self::artifacts::*;
mod gather;
pub(crate) use self::gather::*;
mod plan;
pub(crate) use self::plan::*;
mod design;
pub(crate) use self::design::*;
mod workspace;
pub(crate) use self::workspace::*;
mod validate;
pub(crate) use self::validate::*;
mod checks;
pub(crate) use self::checks::*;
mod validate_term;
pub(crate) use self::validate_term::*;

/// Every command admits only native inputs. Anything else fails with the
/// accepted native forms named, instead of being parsed as a retired format.
pub(crate) fn unsupported_input_error(command: &str, input: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "{command}: '{}' is not a native input. Pass a Verilog project (design.v or design.json), \
         a built graph directory, or a sealed model.sqlite",
        input.display()
    )
}

/// Open a built graph directory. A path that does not exist says why a graph may be missing:
/// `build` writes one only for a design that passes validation (RT-ARCH-808 finding 31).
pub(crate) fn open_graph(path: &Path) -> Result<FabricGraph> {
    if !path.exists() {
        anyhow::bail!(
            "no graph at {}. `computwin build DESIGN -o {}` writes a graph only for a design that passes validation; \
             if build refused, run `computwin validate DESIGN` and fix its failing rows first (a reachability row names the \
             components the cut separates and the devices in them), then build again",
            path.display(),
            path.display()
        );
    }
    FabricGraph::open(path).with_context(|| format!("Failed to open graph {}", path.display()))
}

/// What `main` registers for the product, registered for a test that reaches a term model through
/// the workspace reader (RT-ARCH-833): a test that does not call it fails when run alone.
#[cfg(test)]
pub(crate) fn register() {
    fabric_workspace::register_term_model_reader(read_term_model);
    fabric_workspace::register_term_resolver(crate::term_resolver::resolver);
}
