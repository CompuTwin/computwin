//! Clap CLI type definitions for the computwin binary.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use fabric_model::CableMedium;

/// The version `--version` prints (RT-ARCH-771): the release package version
/// when the build sets `COMPUTWIN_RELEASE_VERSION` (release packaging does,
/// and `scripts/release/assemble.py` checks it), otherwise the crate version.
pub const VERSION: &str = match option_env!("COMPUTWIN_RELEASE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

/// The design.json fields, printed by `validate --help` and `build --help` so the manifest is
/// documented in the binary (RT-ARCH-808 finding 22). Keep it in step with `Manifest`.
macro_rules! manifest_fields {
    () => {
        "design.json is the design manifest: JSON beside design.v; `computwin init DIR` writes one. Paths are relative to it, and a path starting with bundled: names a file or directory of the bundled libraries and specifications (see `computwin library list`). Fields:\n  format            required; exactly \"computwin.design.v1\"\n  top               required; the top module's name\n  sources           required; the Verilog files, in order\n  include_dirs      directories searched for `include files (bundled: allowed)\n  library_dirs      directories whose modules are found by name (bundled: allowed)\n  defines           object of Verilog macros, NAME: \"value\"\n  specifications    JSON files with the physical facts of the parts used (bundled: allowed)\n  constraints       Tcl files that bind requirements to exact ports\n  parameters        object of fixed top-module parameter values\n  parameter_domains object of parameter name to the list of values the build may choose from\n  objectives        list of objective names for the choice among parameter_domains\n  generation_locks  list of {path, root} offline generation locks\n  vendor_pin_tables list of {specification, path} CSV pin tables\n  resource_budgets  optional positive limits (elaboration_seconds, constraint_commands, ...). Every build stores the normalized hierarchy\nExample:\n  {\"format\": \"computwin.design.v1\", \"top\": \"design\", \"sources\": [\"design.v\"],\n   \"library_dirs\": [\"bundled:libraries/devices\", \"bundled:libraries/topologies\"],\n   \"specifications\": [\"bundled:specifications/illustrative.json\"], \"constraints\": [\"constraints.tcl\"]}"
    };
}

/// How power is authored and queried, printed by `validate --help` and `simulate --help`
/// (RT-ARCH-808 finding 1 of the fourth trial). Keep it in step with the bundled power parts.
macro_rules! power_authoring {
    () => {
        "Power is authored as connections, like data (RT-ARCH-387):\n  1. Add \"bundled:specifications/configured/illustrative-power.json\" to \"specifications\" in design.json. `computwin library list power` shows the parts: rt_power_feed (a source), rt_pdu (current-limited), rt_server_psu (a converter), rt_powered_server and rt_powered_leaf16 (loads with power-in terminals), rt_power_cord (joins one power output to one power input) and rt_powered_rack (a rack of them). `computwin library show MODULE` lists a part's power terminals with their voltage and current limit.\n  2. In design.v, cable each source output to a load input with rt_power_cord: feed -> PDU -> server. A server with two power inputs (rt_powered_server ac[0] and ac[1]) on two different feeds is dual-fed.\n  3. `computwin validate` then checks P1:DownstreamPowerBudget (the load behind a terminal fits its current limit), P2:PowerLinkCompatibility (voltage ranges agree) and P3:PowerLoadSourced (every required power input has a cord). A design with no power terminals shows none of these rows.\n  4. To ask what loses power, put each feed's outputs and the power inputs it supplies in a reachability domain in constraints.tcl (create_network_domain NAME; set_property RT_REACHABILITY_TERMINALS PINS [get_domains NAME]), one domain per feed so independent feeds stay independent; the domain's feed output is its source.\n  5. Build, then `computwin simulate GRAPH --fail-vertex feed_a` (a feed, a PDU such as 'racks[0]/rack/pdu_a' (quote paths that have brackets), or any device path) lists the loads that lost every source, and apart from them the devices that lost some members but stay connected through others (a server that lost one power input and keeps the other). A load fed by one feed only is lost with it.\nThe worked example is `computwin init DIR --template dual-rack-power`; its design.v and constraints.tcl show each step."
    };
}

#[derive(Parser)]
#[command(name = "computwin", bin_name = "computwin")]
#[command(
    about = "Design, validate and inspect physical computer systems from site to die",
    long_about = "Design, validate and inspect physical computer systems from site to die.\n\nImport this computer with `computwin import local`. For a Kubernetes node pool or a cable survey, see `computwin import --help`.\n\nStart a design with `computwin init DIR`, which writes a runnable design from a template: the default leaf-spine, or `--template dual-rack-power` (`computwin init --help` lists the templates). `computwin library list` lists the bundled library modules (servers, switches, cables, topologies) with their ports and parameters. Then `computwin validate DIR/design.v` and `computwin build DIR/design.v -o design.graph`. To list the cables, devices and connections of a built graph, use `computwin target query design.graph --operation list --arguments '{\"kinds\":[\"cable\"]}'` (`computwin target --help`).\n\nThe bundled libraries and specifications, which design.json names with the `bundled:` prefix, are found by one rule: the directory in COMPUTWIN_SHARE when that is set; otherwise `share/computwin` beside the `bin` directory the binary runs from (the installed package layout); otherwise, on the machine that built the binary, the checkout it was built in. For a binary copied elsewhere, set COMPUTWIN_SHARE to a directory that holds `libraries/` and `specifications/`."
)]
#[command(version = VERSION)]
pub struct Cli {
    /// Enable verbose logging; `trace` also prints its attachment and internal hops
    #[arg(short, long, global = true)]
    pub verbose: bool,

    #[command(subcommand)]
    pub command: Commands,
}

/// `--format` of diff, delta and change log (RT-ARCH-771). Values are
/// case-insensitive; an unknown value is a usage error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum OutputFormat {
    /// Human-readable text
    #[value(alias = "human")]
    Text,
    /// JSON
    Json,
}

/// `--format` of validate (RT-ARCH-771). Values are case-insensitive; an
/// unknown value is a usage error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ValidateFormat {
    /// Human-readable report
    #[value(alias = "human")]
    Text,
    /// computwin.validate-json/v1 report with the authority and warning-denial outcomes
    Json,
    /// The lossless computwin.validation-report/v1 ledger and verdict
    #[value(name = "validation-report-v1")]
    ValidationReportV1,
}

const CONSTRAINTS_HELP: &str = concat!(
    "Choose how to report optical and latency findings. These include fiber loss, reach, ",
    "type and polarity, and domain latency and latency spread. Constraints that determine ",
    "placement, rack units, link requests, ports, devices or wiring remain mandatory."
);

/// `--constraints` of build and validate (RT-ARCH-817): how an assessment of the finished model
/// that fails is treated. It never relaxes a constraint that decides the model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum ConstraintsArg {
    /// Fail on an optical or latency assessment finding (default)
    #[default]
    Strict,
    /// Record the finding as a warning and continue
    Warn,
}

impl ConstraintsArg {
    pub fn mode(self) -> fabric_model::optical::ConstraintMode {
        match self {
            Self::Strict => fabric_model::optical::ConstraintMode::Strict,
            Self::Warn => fabric_model::optical::ConstraintMode::Warn,
        }
    }
}

/// Routing policy for path, reachability and failure analysis (RT-ARCH-772).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum RoutingArg {
    /// Every graph path
    #[default]
    Any,
    /// Up/down paths over the persisted leaf/spine/core tiers
    ValleyFree,
}

impl RoutingArg {
    /// The analysis policy this argument selects.
    pub fn policy(self) -> fabric_analysis::RoutingPolicy {
        match self {
            Self::Any => fabric_analysis::RoutingPolicy::Any,
            Self::ValleyFree => fabric_analysis::RoutingPolicy::ValleyFree,
        }
    }
}

/// Cut-sheet import policy shared by `gather` and `diff`; a future import
/// command flattens the same struct.
#[derive(clap::Args, Debug, Clone, Default)]
pub struct CutSheetImportArgs {
    /// Policy for cut-sheet rows with status decommissioned: `exclude` drops
    /// them (each is reported), `include` imports them as cables. Without it a
    /// decommissioned row stops the import.
    #[arg(long, value_name = "exclude|include")]
    pub decommissioned: Option<fabric_model::DecommissionedRowPolicy>,
    /// Policy for cut-sheet rows with status planned (a cable not installed
    /// yet): `exclude` drops them (each is reported), `include` imports them as
    /// cables. Without it a planned row stops the import.
    #[arg(long, value_name = "exclude|include")]
    pub planned: Option<fabric_model::PlannedRowPolicy>,
    /// Typed panel contract (computwin.cutsheet-panels/v1 JSON): panel
    /// identity, faces, capacities and wiring for the cut sheet's panel rows
    #[arg(long, value_name = "PANELS.JSON")]
    pub panels: Option<PathBuf>,
    /// Write the disposition of every row and column
    /// (computwin.cutsheet-dispositions/v1 JSON) to this new file
    #[arg(long, value_name = "OUT.JSON")]
    pub dispositions_out: Option<PathBuf>,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Resolve forwarding between boundary pins inside one installed component.
    #[command(name = "__port-peers", hide = true)]
    PortPeers {
        graph: PathBuf,
        owner: String,
        source: String,
    },
    /// Import this computer, a Kubernetes node group, a cable sheet or a provider inventory
    Import(crate::inventory::Import),
    /// Start a design: write a small runnable design (design.json, design.v, constraints.tcl)
    /// into DIR, built from the bundled libraries; --template picks which
    #[command(
        after_help = "Templates (--template NAME):\n  leaf-spine        the default: a dual-homed leaf-spine, four servers, two leaves, two spines\n  dual-rack-power   two racks of four dual-homed, dual-fed servers with two ToR switches each,\n                    joined by two spines, on two independent power feeds (feed_a, feed_b); a\n                    worked example of power as connections\n\nExamples:\n  computwin init my-design\n  computwin init my-design --template dual-rack-power\n  computwin validate my-design/design.v\n\nBring your own hardware:\n  computwin init hall --from-cutsheet links.csv --devices devices.json\n\nCSV header and sample row (length_m may be blank or omitted):\n  cable_id,a_device,a_port,b_device,b_port,medium,connector_a,connector_b,strands,length_m\n  A,api,eth0,sw,E1,copper,RJ45,RJ45,8,\n\nExample devices.json (roles are never inferred from names):\n  {\"format\":\"computwin.cutsheet-devices/v1\",\"devices\":[{\"name\":\"api\",\"type\":\"compute\"},{\"name\":\"sw\",\"type\":\"switch\",\"tier\":\"leaf\"}]}\n\n--from-cutsheet writes design.v (one instance per device, one link per cable row), design.json, specifications.json (a stand-in stub per device and cable), constraints.tcl and a TODO list, and never infers a device class from a name; `computwin diff hall/design.v sheet.csv --local-port-names --wiring-only` checks the design against its sheet.\n\nThe three files validate and build as written, from any directory. design.json is the design manifest; `computwin validate --help` lists its fields and explains how power is authored."
    )]
    Init {
        /// Directory to write; created when missing. Existing files are never overwritten
        dir: PathBuf,
        /// Starting design to write
        #[arg(long, value_enum, default_value_t = crate::init::Template::default())]
        template: crate::init::Template,
        /// Instead of a template, bootstrap the design from an existing cut sheet (CSV): one
        /// instance per device and one link per cable row, every device and cable a stand-in
        /// stub, and a to-do list of what the sheet cannot say (RT-ARCH-813)
        #[arg(long, value_name = "SHEET.csv", conflicts_with = "template")]
        from_cutsheet: Option<PathBuf>,
        /// With --from-cutsheet: exact device classes (computwin.cutsheet-devices/v1 JSON); a
        /// device without one stays unresolved
        #[arg(long, requires = "from_cutsheet")]
        devices: Option<PathBuf>,
        /// With --from-cutsheet: bind devices to existing vendor specifications
        /// (computwin.cutsheet-bindings/v1 JSON: {format, specifications: [files], devices:
        /// [{names: [...], specification: ID}]}); the specification's faceplate numbering
        /// resolves the sheet's port labels
        #[arg(long, value_name = "BINDINGS.json", requires = "from_cutsheet")]
        bind: Option<PathBuf>,
        /// With --from-cutsheet: exact physical medium for rows without a `medium` cell
        #[arg(long, requires = "from_cutsheet")]
        medium: Option<CableMedium>,
        /// With --from-cutsheet: ignore a sheet header that is not a cut-sheet field (rack, U
        /// and label columns need no listing)
        #[arg(
            long = "ignore-column",
            value_name = "HEADER",
            value_delimiter = ',',
            requires = "from_cutsheet"
        )]
        ignored_columns: Vec<String>,
        /// With --from-cutsheet: fabric name recorded for the import
        #[arg(long, default_value = "cutsheet", requires = "from_cutsheet")]
        name: String,
        #[command(flatten)]
        cutsheet: CutSheetImportArgs,
    },
    /// List and show the bundled library modules (servers, switches, cables, topologies) a
    /// design instantiates
    #[command(
        after_help = "The list has hundreds of modules; filter it: `computwin library list FILTER` keeps the modules whose name or file contains FILTER (case-insensitive), for example `computwin library list server` or `computwin library list devices/fabric.v`. `computwin library show MODULE` gives one module's ports, parameters, instantiation and specification file."
    )]
    Library {
        #[command(subcommand)]
        action: crate::library::LibraryAction,
    },
    /// List and inspect the cables, devices and connections of a built model, for program
    /// development (`target query GRAPH --operation list --arguments '{"kinds":["cable"]}'`)
    Target {
        #[command(subcommand)]
        action: crate::target::TargetAction,
    },
    /// Run a router you installed and check its copper against the links
    /// that must connect (RT-ARCH-796); nothing is bundled
    Route {
        #[command(subcommand)]
        action: crate::route::RouteAction,
    },
    /// List the ports of one part of a built model (a device, board, package or die), each
    /// with the source port or export it comes from
    #[command(
        after_help = "Examples:\n  computwin ports /tmp/design.graph 'hosts[0]/server'\n\nPART is the path above a port path, as trace and target print it. Each line is a port path that trace, simulate and analyze accept, `from port NAME` for the Verilog port that binds it and `export INNER/NAME` for the inner port it re-exports, and the modes it supports. A part with no ports of its own lists the parts inside it, so a board, package or die is reached by its full path."
    )]
    Ports {
        /// Built graph directory or its sealed model.sqlite
        graph: PathBuf,
        /// Path of the part, for example 'hosts[0]/server' (quote it in the shell)
        part: String,
        /// Most ports listed
        #[arg(long, default_value = "100")]
        limit: usize,
    },

    /// Show information about a graph
    Info {
        /// Built graph directory or its sealed model.sqlite
        graph: PathBuf,
    },

    /// Inspect a Verilog project or built native system model as JSON
    Inspect {
        /// design.v, design.json, a built graph directory, or its sealed model file
        input: PathBuf,
        /// List exact members of this reported power-budget scope in a sealed term model
        #[arg(long)]
        power_budget: Option<String>,
        /// Maximum exact members to return
        #[arg(long, requires = "power_budget")]
        member_limit: Option<usize>,
    },

    /// Run analysis on a graph
    #[command(group(
        clap::ArgGroup::new("action")
            .required(true)
            .multiple(true)
            .args(["reachability", "articulation_points", "bridges", "edge_connectivity"])
    ))]
    Analyze {
        /// Built graph directory or its sealed model.sqlite
        graph: PathBuf,

        /// Compute reachability from a tier
        #[arg(long)]
        reachability: bool,

        /// Find articulation points: graph vertices (ports, internal crossbars
        /// and terminals included) whose removal splits the graph. Not device
        /// failure domains; for those use `simulate --fail-vertex DEVICE`
        /// or `--find-critical TIER`
        #[arg(long)]
        articulation_points: bool,

        /// Find cable bridges: physical cables or internal links (graph edges,
        /// not devices) whose loss disconnects the graph; for device failure
        /// domains use `simulate --fail-vertex DEVICE`
        #[arg(long)]
        bridges: bool,

        /// Count cable-disjoint paths between two vertex paths (A,B)
        #[arg(long)]
        edge_connectivity: Option<String>,

        /// Paths --reachability accepts: any graph path, or valley-free
        /// (up/down over the persisted leaf/spine/core tiers)
        #[arg(long, value_enum, default_value_t = RoutingArg::Any)]
        routing: RoutingArg,
    },

    /// Simulate failures and analyze impact
    #[command(
        after_help = concat!("Examples:\n  computwin simulate design.graph --fail-vertex leaf_a\n  computwin simulate design.graph --find-critical leaf\n\nsimulate needs a built graph (`computwin build`). Build writes no graph for a design that fails validation, so fix the failing `computwin validate` rows first: a failing reachability row already names the components the cut separates and the devices in them. To see the effect of a failure on a design that passes, name a device by its path (`target describe` prints them) or a cable by its instance name.\n\nWhat loses power when a feed or PDU fails: `--fail-vertex PATH` on the feed or PDU lists the power loads that lost every source and, apart from them, the devices that lost some members but stay connected through others (a server that keeps power through its other feed). ", power_authoring!())
    )]
    #[command(group(
        clap::ArgGroup::new("action")
            .required(true)
            .multiple(true)
            .args(["fail_cable", "fail_vertex", "fail_scope", "find_critical"])
    ))]
    Simulate {
        /// Built graph directory or its sealed model.sqlite (exclusive with --workspace)
        graph: Option<PathBuf>,

        /// Use observed state from a workspace instead of a pre-built graph
        #[arg(short, long)]
        workspace: Option<PathBuf>,

        /// Fail a cable, or any other conductor (a board trace, a bus bar, a
        /// rail), by name; repeat to fail several together (their union)
        #[arg(long)]
        fail_cable: Vec<String>,

        /// Fail a vertex by path, or every vertex of a device by its path
        #[arg(long)]
        fail_vertex: Option<String>,

        /// Fail a unit: everything under a hierarchy path (the devices' vertices, the cables
        /// instantiated below it, and the cables mated to the faces of a passive part below it).
        /// A rack, a hall, a device, a shuffle part, a breakout cassette, a cable or any
        /// path prefix of the design's instances is a unit; repeat to fail several together
        /// (their union)
        #[arg(long, value_name = "PATH")]
        fail_scope: Vec<String>,

        /// Print one JSON document for physical failures on a sealed model.
        /// Repeated scopes or cables form a union. Each action is a separate
        /// scenario against the original model. Check survivors.complete.
        #[arg(long, conflicts_with_all = ["workspace", "find_critical"])]
        json: bool,

        /// Find critical vertices in a tier: compute, leaf, spine or core
        #[arg(long, value_name = "TIER", value_parser = ["compute", "leaf", "spine", "core"])]
        find_critical: Option<String>,

        /// Maximum critical vertices to report
        #[arg(long, default_value = "10")]
        max_critical: usize,

        /// Paths that count when lost required pairs are computed: any graph
        /// path, or valley-free (up/down over the persisted leaf/spine/core
        /// tiers)
        #[arg(long, value_enum, default_value_t = RoutingArg::Any)]
        routing: RoutingArg,
    },

    /// Query a forwarding witness between installed vertices of a sealed physical model
    Reach {
        graph: PathBuf,
        from: String,
        to: String,
    },

    /// Trace the physical graph path between two endpoint vertex paths
    Trace {
        /// Built graph directory or its sealed model.sqlite
        graph: PathBuf,
        /// Source endpoint vertex path
        #[arg(long)]
        from: String,
        /// Target endpoint vertex path
        #[arg(long)]
        to: String,
        /// Treat a cable, or any other conductor (a board trace, a bus bar, a
        /// rail), as failed while tracing; repeatable
        #[arg(long = "fail-cable")]
        fail_cables: Vec<String>,
        /// Paths to accept: any graph path, or valley-free (up/down over the
        /// persisted leaf/spine/core tiers)
        #[arg(long, value_enum, default_value_t = RoutingArg::Any)]
        routing: RoutingArg,
    },

    /// Validate a Verilog project or a built native graph directory
    #[command(
        after_help = concat!("Examples:\n  computwin validate design.v\n  computwin validate design.json --format json\n  computwin validate /tmp/design.graph\n\nWarnings are reported without failing by default. Use --deny-warning CHECK to reject a selected warning, or --require-checked to require the supported checked chain.\n\n", power_authoring!(), "\n\n", manifest_fields!())
    )]
    Validate {
        /// Verilog project, built graph directory or its sealed model.sqlite
        input: PathBuf,
        /// Display matching checks (comma-separated; each name matches every check whose
        /// name contains it); the exact graph.fabric_only_n_minus_1_resilience (per device:
        /// a server keeps its path through any NIC) or
        /// graph.fabric_only_n_minus_1_per_nic_resilience (every NIC keeps its paths) also
        /// opts into that check. A name that matches nothing fails, and the error lists
        /// every valid check name: `computwin validate design.v --checks list` prints them
        #[arg(long)]
        checks: Option<String>,
        /// Fail when any selected check emits a Warning. Check names are exact;
        /// repeat the flag or pass a comma-separated list.
        #[arg(long = "deny-warning", value_name = "CHECK", value_delimiter = ',')]
        denied_warnings: Vec<String>,
        /// Directory for temporary graph builds
        #[arg(long)]
        temp_root: Option<PathBuf>,
        /// Output format: text, json (computwin.validate-json/v1), or
        /// validation-report-v1 (the lossless
        /// computwin.validation-report/v1 ledger and verdict; every u64 is a
        /// decimal string)
        #[arg(long, value_enum, ignore_case = true, default_value_t = ValidateFormat::Text)]
        format: ValidateFormat,
        /// Require checked authority: mint and verify the native checked
        /// certificate, failing instead of downgrading when it cannot be minted.
        #[arg(long)]
        require_checked: bool,
        #[arg(long, value_enum, default_value_t = ConstraintsArg::Strict, help = CONSTRAINTS_HELP)]
        constraints: ConstraintsArg,
        /// For a sealed term model: build the model again from
        /// this design.v or design.json and require the same model id and report rows
        #[arg(long, value_name = "DESIGN")]
        sources: Option<PathBuf>,
    },

    /// Build a validated, normalized system model from a Verilog project
    #[command(
        after_help = concat!("Examples:\n  computwin build design.v -o design.graph\n  computwin build design.json -o design.graph\n\n", manifest_fields!())
    )]
    Build {
        /// design.v or design.json (native Verilog project)
        input: PathBuf,
        /// Directory for model.sqlite and its trust records
        #[arg(short, long, default_value = "fabric.graph")]
        output: PathBuf,
        /// Write the elaboration evidence JSON alongside the system model
        #[arg(long)]
        emit_evidence: bool,
        /// Publish only with checked authority: mint the native checked
        /// certificate and persist it beside the model.
        #[arg(long)]
        require_checked: bool,
        #[arg(long, value_enum, default_value_t = ConstraintsArg::Strict, help = CONSTRAINTS_HELP)]
        constraints: ConstraintsArg,
    },

    /// Open a design in the native 3D desktop viewer
    #[command(
        after_help = "Examples:\n  computwin view design.v --port 0\n  computwin view /tmp/design.graph --no-open\n  computwin view /tmp/design.graph/model.sqlite --no-open\n\nOpens the CompuTwin desktop app. Closing it stops its local backend. Use --no-open for a backend managed by another app.\n\nA --no-open backend stops by itself and says why on stderr: after --idle-timeout seconds (default 1800; 0 never) with no request, and, when it has no controlling terminal (a coding agent, CI, cron), when its launching process exits. Started from a terminal, including with & or nohup, it keeps running until the idle timeout or a signal.\n\nSaved native models open without HDL or an elaborator. A built graph directory requires the complete graph and sealed model; an explicit model.sqlite requires its matching sidecar in trust/. Evidence remains diagnostic_only."
    )]
    View {
        /// Path to design.v, design.json, a built graph directory, or a sealed model.sqlite
        input: PathBuf,
        #[command(flatten)]
        launch: fabric_viewer::desktop::ViewerLaunchOptions,
        /// Local API port on IPv4 loopback 127.0.0.1 only; no remote bind or
        /// cross-origin (CORS) access is offered (0 chooses an available port)
        #[arg(short, long, default_value = "0")]
        port: u16,
        /// Write model.sqlite and its seal to this directory.
        #[arg(long)]
        output_dir: Option<PathBuf>,
        /// Rayon worker threads for preparing and serving the model; the
        /// default is one per CPU
        #[arg(long)]
        threads: Option<usize>,
    },

    /// Gather observed state from a CSV cut-sheet into a workspace
    Gather {
        /// Path to cut-sheet CSV file (required for csv provider)
        input: Option<PathBuf>,
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Data source provider: csv or netbox
        #[arg(long, default_value = "csv")]
        provider: String,
        /// NetBox base URL (or set NETBOX_URL env var)
        #[arg(long, env = "NETBOX_URL")]
        url: Option<String>,
        /// NetBox API token (or set NETBOX_TOKEN env var)
        #[arg(long, env = "NETBOX_TOKEN")]
        token: Option<String>,
        /// NetBox site slug to filter by
        #[arg(long)]
        site: Option<String>,
        /// NetBox identity map (computwin.netbox-map/v1 JSON): maps NetBox
        /// device and port IDs to design paths. Required for the netbox
        /// provider. Shape: {"format": "computwin.netbox-map/v1", "devices":
        /// [{"netbox_id": 5, "design_path": "leaf_a"}], "ports": [{"object_type":
        /// "dcim.interface", "netbox_id": 50, "design_path": "leaf_a/p8"}]}; format,
        /// devices and ports are required, object_type is dcim.interface,
        /// dcim.frontport or dcim.rearport, and decommissioning_cables
        /// (include or exclude), excluded_termination_types and cable_types
        /// are optional. --propose-map drafts one
        #[arg(long, value_name = "MAP.JSON")]
        netbox_map: Option<PathBuf>,
        /// Write a reviewable computwin.netbox-map-proposal/v1 draft of the
        /// NetBox identity map to this new file and gather nothing. Its `map`
        /// holds exact matches; review it, then save the `map` object as the
        /// --netbox-map file
        #[arg(long, value_name = "OUT.JSON", conflicts_with = "netbox_map")]
        propose_map: Option<PathBuf>,
        /// Map a CSV column to an internal field: --map csv_col=canonical_field (repeatable)
        #[arg(long = "map", value_name = "COL=FIELD")]
        field_maps: Vec<String>,
        /// Load column mappings from a JSON file
        #[arg(long)]
        field_map_file: Option<PathBuf>,
        /// Optional device metadata JSON (computwin.cutsheet-devices/v1):
        /// {format, devices: [{name, type, tier}]}, where type is compute,
        /// switch or patch_panel and a switch needs a tier
        #[arg(long)]
        devices: Option<PathBuf>,
        /// Fabric name for the observation
        #[arg(long, default_value = "cutsheet")]
        name: String,
        /// Exact physical medium for CSV rows without a `medium` cell. A
        /// `medium` column (fiber or copper) gives each row its own medium;
        /// when both are given they must agree.
        #[arg(long)]
        medium: Option<CableMedium>,
        /// Ignore a CSV header that is not a cut-sheet field, such as the
        /// projection-only columns of an exported cable schedule
        /// (comma-separated or repeated).
        #[arg(long = "ignore-column", value_name = "HEADER", value_delimiter = ',')]
        ignored_columns: Vec<String>,
        #[command(flatten)]
        cutsheet: CutSheetImportArgs,
    },

    /// Compare desired vs observed state and produce a reconciliation plan
    Plan {
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Reconciliation lens (observed-only, mixed, desired-only)
        #[arg(long, default_value = "mixed")]
        lens: String,
        /// Days before an observed link is considered stale
        #[arg(long, default_value = "90")]
        stale_days: u64,
        /// Explicitly approve this plan for apply and work-order egress.
        #[arg(long)]
        approve: bool,
    },

    /// Compare two state files directly and print a reconciliation plan.
    ///
    /// Compare external physical cables from Verilog projects, sealed term
    /// models, or cut-sheet CSVs.
    Diff {
        /// Desired state: design.v, design.json, sealed model.sqlite or its directory, or a cut-sheet CSV
        desired: PathBuf,
        /// Observed state: cut-sheet CSV, design.v, design.json, or sealed model.sqlite or its directory
        observed: PathBuf,
        /// Reconciliation lens (observed-only, mixed, desired-only)
        #[arg(long, default_value = "mixed")]
        lens: String,
        /// Days before an observed link is considered stale
        #[arg(long, default_value = "90")]
        stale_days: u64,
        /// Output format: text (alias human) or json
        #[arg(long, value_enum, ignore_case = true, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
        /// Fabric name to use when an input is a cut-sheet CSV
        #[arg(long, default_value = "cutsheet")]
        name: String,
        /// Exact physical medium for CSV rows without a `medium` cell. A
        /// `medium` column (fiber or copper) gives each row its own medium;
        /// when both are given they must agree.
        #[arg(long)]
        medium: Option<CableMedium>,
        /// Exact device metadata JSON (computwin.cutsheet-devices/v1) for CSV
        /// inputs: {format, devices: [{name, type, tier}]}, where type is
        /// compute, switch or patch_panel and a switch needs a tier
        #[arg(long)]
        devices: Option<PathBuf>,
        /// Ignore a CSV header that is not a cut-sheet field, such as the
        /// projection-only columns of an exported cable schedule
        /// (comma-separated or repeated).
        #[arg(long = "ignore-column", value_name = "HEADER", value_delimiter = ',')]
        ignored_columns: Vec<String>,
        /// Cut-sheet port names are local to their device (`Ethernet1/49`, `swp1s0`): read
        /// each as DEVICE/PORT, resolved through the faceplate numbering of the design's
        /// specification where it has one, else as the terminal of that name. Needs exactly one
        /// cut-sheet CSV and one design.
        #[arg(long)]
        local_port_names: bool,
        /// Compare cables only: a CSV device that has no entry in --devices needs no class
        #[arg(long)]
        wiring_only: bool,
        #[command(flatten)]
        cutsheet: CutSheetImportArgs,
    },

    /// Export a cable schedule and BOM from a saved design
    #[command(
        after_help = "With no format flags, exports the cable schedule and BOM for diagnostic engineering review. Use individual flags to select exports, or --all for every artifact type.\n\nThe workspace is made by `computwin design`; create one first:\n  computwin design design.v\n  computwin artifacts\n\nBoth default to the workspace `fabric.workspace`; the exports land in `fabric.workspace/artifacts` (--output changes that). Rerun design after editing the source, then rerun artifacts to refresh its exports. A BOM line is `bound` when its component's specification declares a part_number; without one it is `unbound` (see the warning artifacts prints). --parts FILE prices the bound lines."
    )]
    Artifacts {
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Output directory for artifacts (default: `artifacts` inside the workspace)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Generate cable schedule CSV
        #[arg(long)]
        cable_schedule: bool,
        /// Generate BOM CSV
        #[arg(long)]
        bom: bool,
        /// Generate cable labels CSV
        #[arg(long)]
        labels: bool,
        /// Generate panel face-sheet CSVs
        #[arg(long)]
        face_sheets: bool,
        /// Generate work orders from latest plan
        #[arg(long)]
        work_orders: bool,
        /// Generate all artifact types, including labels, face sheets and work orders
        #[arg(long)]
        all: bool,
        /// Include a source-bound native manufacturing companion (schedule + BOM only).
        /// Selected automatically for mapped binary cables whenever anything other than
        /// the BOM is exported: such designs export only the schedule + BOM bundle, or a
        /// BOM / priced BOM on its own.
        #[arg(long)]
        manufacturing: bool,
        /// Optional parts JSON/CSV used to join BOM lines into costed_bom.csv
        #[arg(
            short = 'p',
            long = "parts",
            alias = "price-list",
            value_name = "PARTS_FILE"
        )]
        parts: Option<PathBuf>,
        /// Authored project (design.v or design.json) to re-elaborate. The persisted
        /// native bindings are then admitted only if they match it exactly and the model
        /// carries a `computwin.binding-anchor.v1`. Without it they are unanchored.
        #[arg(long, value_name = "PROJECT")]
        anchor_source: Option<PathBuf>,
        /// Require complete checked construction authority. Current
        /// materialized-artifact validation fails closed in this mode.
        #[arg(long)]
        require_checked: bool,
    },

    /// Verify and import a complete model-backed manufacturing bundle into a new workspace.
    /// CSV edits are refused; edit HDL/specifications and regenerate changed designs.
    ImportManufacturing {
        /// Complete artifact-set directory, including native model and companion.
        input: PathBuf,
        /// New workspace directory; existing workspaces are not replaced.
        #[arg(short, long)]
        workspace: PathBuf,
        /// Authored project to re-elaborate; admits the bundle's native bindings
        /// only if they match it exactly (`computwin.binding-anchor.v1`).
        #[arg(long, value_name = "PROJECT")]
        anchor_source: Option<PathBuf>,
        /// Require checked authority (currently unsupported for this diagnostic path).
        #[arg(long)]
        require_checked: bool,
    },

    /// Generate a costed BOM by matching components against a parts JSON file
    CostedBom {
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Path to parts JSON file used to price BOM line items
        #[arg(
            short = 'p',
            long = "parts",
            alias = "price-list",
            value_name = "PARTS_FILE"
        )]
        parts: PathBuf,
        /// Output directory for the costed BOM
        #[arg(short, long, default_value = "./artifacts")]
        output: PathBuf,
        /// Require complete checked construction authority. Current
        /// materialized-artifact validation fails closed in this mode.
        #[arg(long)]
        require_checked: bool,
    },

    /// Physical apply (unavailable). The public core has no versioned
    /// actuation/commit adapter, so this command always fails without writing
    /// anything. Use `render-artifacts` to generate construction artifacts and
    /// work orders; that changes no physical or topology state.
    Apply {
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Output directory (unused: physical apply is unavailable)
        #[arg(short, long, default_value = "./artifacts")]
        output: PathBuf,
        /// Accepted for compatibility; physical apply is unavailable either way
        #[arg(long)]
        dry_run: bool,
        /// Accepted for compatibility; physical apply is unavailable either way
        #[arg(long)]
        require_checked: bool,
    },

    /// Render construction artifacts and work orders from the desired state
    /// and latest reconciliation plan into one verifiable artifact set. This
    /// only writes files; it changes no physical or topology state.
    RenderArtifacts {
        /// Workspace directory
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Output directory for rendered artifacts
        #[arg(short, long, default_value = "./artifacts")]
        output: PathBuf,
        /// Show what would be rendered without writing anything
        #[arg(long)]
        dry_run: bool,
        /// Require complete checked construction authority. Current
        /// materialized-artifact validation fails closed in this mode.
        #[arg(long)]
        require_checked: bool,
    },

    /// Verify an artifact set's manifest: exact bytes, completeness, paths,
    /// versions and (optionally) the bound pricing input. With --workspace,
    /// also reject a set that is stale for the workspace's current design,
    /// approved plan and HEAD-desired change.
    VerifyArtifacts {
        /// Artifact output directory containing computwin-artifact-set.v1.json
        dir: PathBuf,
        /// Exact price list the set's costed BOM must be bound to
        #[arg(long = "price-list", alias = "parts", value_name = "PARTS_FILE")]
        price_list: Option<PathBuf>,
        /// Workspace whose current design, approved plan and HEAD-desired
        /// change the set must be bound to. Without it only the set's own
        /// integrity is checked.
        #[arg(short, long)]
        workspace: Option<PathBuf>,
    },

    /// Save a complete system model and its revision to a workspace
    #[command(
        after_help = "Example:\n  computwin design design.v\n  computwin artifacts\n\nBoth default to the workspace `fabric.workspace`, and artifacts writes to `fabric.workspace/artifacts`. Rerun design after editing the source, then rerun artifacts to refresh its exports. The validation report is summarised in one line; add -v or --report for every row."
    )]
    Design {
        /// Path to design.v/design.json, a normalized build directory, or sealed model.sqlite
        input: PathBuf,
        /// Workspace directory (created if it doesn't exist)
        #[arg(short, long, default_value = "fabric.workspace")]
        workspace: PathBuf,
        /// Fabric name (defaults to name from input file)
        #[arg(long)]
        name: Option<String>,
        /// Print the full validation report (also printed with -v); by default one summary line
        #[arg(long)]
        report: bool,
        /// Save only with checked authority. Native models carry
        /// diagnostic-only evidence, so this rejects them.
        #[arg(long)]
        require_checked: bool,
    },

    /// Capture the current desired or observed state into the drift timeline.
    Capture {
        /// Workspace directory.
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        /// Capture the observed (gathered) state. Default captures desired.
        #[arg(long)]
        observed: bool,
    },

    /// Author or inspect desired-design changes (git-for-topology).
    Change {
        #[command(subcommand)]
        action: ChangeAction,
    },

    /// Show the topology delta between two timeline refs.
    Delta {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        #[arg(long, default_value = "baseline")]
        from: String,
        #[arg(long, default_value = "HEAD-observed")]
        to: String,
        /// Output format: text (alias human) or json
        #[arg(long, value_enum, ignore_case = true, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },

    /// Show or pin the approved baseline change.
    Baseline {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        /// Change id to pin; omit to show the current baseline.
        set: Option<String>,
    },
}

#[derive(Subcommand)]
pub enum ChangeAction {
    /// Author a change from the current desired HEAD to a new design.
    Apply {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        #[arg(short = 'm', long)]
        message: String,
        #[arg(long)]
        scope: Option<String>,
        /// New design.v/design.json, a normalized build directory, or sealed model.sqlite.
        spec: PathBuf,
    },
    /// Restore the complete desired snapshot preceding an existing change.
    Revert {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        change_id: String,
    },
    /// List the desired change chain.
    Log {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        /// Output format: text (alias human) or json
        #[arg(long, value_enum, ignore_case = true, default_value_t = OutputFormat::Text)]
        format: OutputFormat,
    },
    /// Show one change's message and expected delta.
    Show {
        #[arg(short = 'w', long = "workspace")]
        workspace: PathBuf,
        change_id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument_help(command: &clap::Command, path: &[&str], argument: &str) -> String {
        let mut command = command;
        for name in path {
            command = command
                .find_subcommand(name)
                .unwrap_or_else(|| panic!("no subcommand {name}"));
        }
        command
            .get_arguments()
            .find(|candidate| candidate.get_id() == argument)
            .and_then(|candidate| candidate.get_help())
            .unwrap_or_else(|| panic!("no help for {path:?} --{argument}"))
            .to_string()
    }

    /// Finding 27: help stands alone. No command's help (long form, with its examples and the
    /// help of every argument) names a file of the repository: a binary-only user cannot read it.
    #[test]
    fn no_help_text_names_a_repository_file() {
        use clap::CommandFactory;
        fn walk(command: &mut clap::Command, path: String, offenders: &mut Vec<String>) {
            let help = command.render_long_help().to_string();
            for needle in [
                ".md",
                ".html",
                "docs/",
                "examples/",
                "tests/",
                "tools/",
                "scripts/",
                "crates/",
                "contracts/",
                "packages/",
                "python/",
            ] {
                if let Some(at) = help.find(needle) {
                    let start = help[..at].rfind('\n').map_or(0, |index| index + 1);
                    let end = help[at..].find('\n').map_or(help.len(), |index| at + index);
                    offenders.push(format!("{path}: {needle}: {}", &help[start..end]));
                }
            }
            let names = command
                .get_subcommands()
                .map(|subcommand| subcommand.get_name().to_owned())
                .collect::<Vec<_>>();
            for name in names {
                if let Some(subcommand) = command.find_subcommand_mut(&name) {
                    walk(subcommand, format!("{path} {name}"), offenders);
                }
            }
        }
        let mut command = Cli::command();
        command.build();
        let mut offenders = Vec::new();
        walk(&mut command, "computwin".to_owned(), &mut offenders);
        assert!(offenders.is_empty(), "{}", offenders.join("\n"));
    }

    #[test]
    fn the_manifest_help_names_the_accepted_format_and_every_field() {
        let help = manifest_fields!();
        assert!(
            help.contains(fabric_verilog::project::MANIFEST_FORMAT),
            "{help}"
        );
        // Every key `Manifest` serializes (the optional ones included) is documented.
        let manifest = serde_json::to_value(fabric_verilog::project::Manifest {
            format: String::new(),
            top: String::new(),
            sources: vec![],
            include_dirs: vec![],
            library_dirs: vec![],
            defines: Default::default(),
            specifications: vec![],
            constraints: vec![],
            generation_locks: vec![fabric_verilog::project::GenerationLockDeclaration {
                path: String::new(),
                root: String::new(),
            }],
            vendor_pin_tables: vec![fabric_design_pin_table()],
            parameters: Default::default(),
            parameter_domains: Default::default(),
            objectives: vec![],
            resource_budgets: fabric_verilog::project::ResourceBudgets {
                elaboration_seconds: Some(1),
                ..Default::default()
            },
        })
        .unwrap();
        for key in manifest.as_object().unwrap().keys() {
            assert!(help.contains(key.as_str()), "{key}: {help}");
        }
    }

    fn fabric_design_pin_table() -> fabric_verilog::project::VendorPinTable {
        fabric_verilog::project::VendorPinTable {
            specification: String::new(),
            path: String::new(),
        }
    }

    #[test]
    fn device_metadata_and_entity_help_name_current_formats() {
        use clap::CommandFactory;
        let command = Cli::command();
        for subcommand in ["gather", "diff"] {
            let help = argument_help(&command, &[subcommand], "devices");
            assert!(help.contains("JSON"), "{subcommand}: {help}");
            assert!(
                help.contains(fabric_model::cutsheet::CUTSHEET_DEVICES_FORMAT),
                "{subcommand}: {help}"
            );
            assert!(!help.contains("YAML"), "{subcommand}: {help}");
            // XIAO w3: the help names the document's shape (RT-ARCH-808 finding 27: and no
            // repository file).
            for needle in [
                "{format, devices: [{name, type, tier}]}",
                "compute, switch or patch_panel",
            ] {
                assert!(help.contains(needle), "{subcommand}: {needle}: {help}");
            }
        }
        let help = argument_help(&command, &["target", "inspect"], "entity");
        assert!(help.contains("EntityRef JSON"), "{help}");
        let lowered = help.to_ascii_lowercase();
        assert!(
            !lowered.contains("development-v") && !lowered.contains("v1"),
            "{help}"
        );
    }

    #[test]
    fn exact_reachability_cli_has_no_ignored_sampling_or_tier_knobs() {
        Cli::try_parse_from(["computwin", "analyze", "fabric.graph", "--reachability"])
            .expect("exact compute reachability invocation");
        for obsolete in ["--sample-size", "--from-tier"] {
            let result = Cli::try_parse_from([
                "computwin",
                "analyze",
                "fabric.graph",
                "--reachability",
                obsolete,
                "10",
            ]);
            assert!(
                result.is_err(),
                "obsolete ignored knob {obsolete} must be rejected"
            );
        }
    }
}
