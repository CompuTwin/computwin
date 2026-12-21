//! computwin: Command-line interface for datacenter fabric graph analysis.

mod cli;
mod cmd;
mod cutsheet_bootstrap;
mod cutsheet_local;
mod info;
mod init;
mod inventory;
mod library;
mod native_manufacturing;
mod ports;
#[cfg(all(test, unix))]
mod ports_term_tests;
mod route;
#[cfg(all(test, unix))]
mod route_ranges_tests;
mod snapshot_compiler;
mod snapshot_topology;
#[cfg(all(test, unix))]
mod source_validate_tests;
mod survivability;
mod target;
mod target_error;
#[cfg(all(test, unix))]
mod target_term_tests;
mod term_analyze;
mod term_artifacts;
#[cfg(all(test, unix))]
mod term_artifacts_tests;
use fabric_dev_context::term_certificate;
#[cfg(all(test, unix))]
mod term_fault_words_tests;
mod term_graph;
#[cfg(all(test, unix))]
mod term_graph_tests;
mod term_query_graph;
mod term_resolver;
mod term_simulate;
#[cfg(all(test, unix))]
mod term_simulate_tests;
mod term_trace;
mod term_validate;
#[cfg(all(test, unix))]
mod term_validate_tests;
mod term_view;
#[cfg(all(test, unix))]
mod term_view_tests;

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use cli::{Cli, Commands};
use cmd::*;

/// A reader that closed the pipe (`computwin ... | head`) is a normal end of output: the print
/// macros panic on EPIPE, and a write error reports it, so both exit quietly (RT-ARCH-808).
fn is_broken_pipe(message: &str) -> bool {
    message.contains("Broken pipe")
}

fn exit_quietly_on_broken_pipe() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or_default();
        if is_broken_pipe(message) {
            std::process::exit(0);
        }
        default_hook(info);
    }));
}

fn main() -> std::process::ExitCode {
    let mut raw_args = std::env::args();
    let _argv0 = raw_args.next();
    if raw_args.next().as_deref() == Some("__yosys") {
        let yosys_args: Vec<String> = raw_args.collect();
        std::process::exit(fabric_yosys_sys::run_main(&yosys_args));
    }
    fabric_verilog::elaborate::enable_self_launch_yosys();
    exit_quietly_on_broken_pipe();
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error)
            if error.chain().any(|cause| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|io| io.kind() == std::io::ErrorKind::BrokenPipe)
            }) =>
        {
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            if !target_error::report(&error) {
                // A closed stderr (the owning app is gone) must not turn the
                // report into a panic.
                let _ = std::io::Write::write_all(
                    &mut std::io::stderr(),
                    format_error(&error).as_bytes(),
                );
            }
            std::process::ExitCode::FAILURE
        }
    }
}

/// Lead with the root cause, then the wrapping context from outermost inward,
/// so the actionable reason is the first line an operator or agent reads.
/// A bare operating-system error leads together with the context naming its
/// file (XIAO w3), as in the JSON diagnostics.
fn format_error(error: &anyhow::Error) -> String {
    let (root, context) = fabric_engine::verilog_diagnostics::cause_and_context(error);
    let mut text = format!("Error: {root}\n");
    // A missing-module error prints its one line; the Yosys log behind it is for -v
    // (RT-ARCH-808 finding 25).
    if VERBOSE.load(std::sync::atomic::Ordering::Relaxed) {
        if let Some(failure) = error
            .chain()
            .find_map(|cause| cause.downcast_ref::<fabric_verilog::elaborate::YosysFailure>())
            .filter(|failure| failure.missing_module().is_some())
        {
            text.push_str(&format!("\nYosys log:\n{}\n", failure.log));
        }
    }
    if !context.is_empty() {
        text.push_str("\nContext, outermost first:\n");
        for (index, cause) in context.iter().enumerate() {
            text.push_str(&format!("    {index}: {cause}\n"));
        }
    }
    text
}

/// Set from `--verbose` before any command runs, for the error report.
static VERBOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn run() -> Result<()> {
    let cli = Cli::parse();
    VERBOSE.store(cli.verbose, std::sync::atomic::Ordering::Relaxed);
    // A workspace may hold a sealed term model; its reader verifies the file against its seal and
    // makes the flat view, and the workspace crate does not depend on the engine.
    fabric_workspace::register_term_model_reader(cmd::read_term_model);
    fabric_workspace::register_term_resolver(term_resolver::resolver);

    // Initialize logging (RT-ARCH-771, RT-ARCH-808): --verbose is debug; otherwise
    // RUST_LOG selects the filter, falling back to warnings, so a command's result is the
    // only default output.
    let filter = if cli.verbose {
        EnvFilter::new("debug")
    } else {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"))
    };
    // Keep stdout available for command results and machine-readable JSON.
    // Diagnostic tracing belongs on stderr, with colors only on a terminal.
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        // A log line written after the reader of stderr has gone (an app
        // owner that was killed) is dropped instead of panicking.
        .log_internal_errors(false)
        .init();

    if cli.verbose {
        match fabric_verilog::project::bundled_root_with_source() {
            Ok((root, source)) => {
                tracing::debug!("bundled tree: {} ({})", root.display(), source.describe())
            }
            Err(error) => tracing::debug!("bundled tree: not found ({error})"),
        }
    }

    match cli.command {
        Commands::PortPeers {
            graph,
            owner,
            source,
        } => snapshot_topology::port_peers(&graph, &owner, &source),
        Commands::Import(args) => inventory::run(args),
        Commands::Target { action } => target::run(action),
        Commands::Route { action } => route::run(action),
        Commands::Init {
            dir,
            template,
            from_cutsheet,
            devices,
            bind,
            medium,
            ignored_columns,
            name,
            cutsheet,
        } => match from_cutsheet {
            Some(sheet) => cutsheet_bootstrap::run(cutsheet_bootstrap::BootstrapArgs {
                sheet,
                out_dir: dir,
                devices,
                bind,
                medium,
                ignored_columns,
                name,
                import: cutsheet,
            }),
            None => {
                anyhow::ensure!(
                    cutsheet.decommissioned.is_none()
                        && cutsheet.planned.is_none()
                        && cutsheet.panels.is_none()
                        && cutsheet.dispositions_out.is_none(),
                    "--decommissioned, --planned, --panels and --dispositions-out apply only with --from-cutsheet"
                );
                init::run(&dir, template)
            }
        },
        Commands::Library { action } => library::run(action),
        Commands::Ports { graph, part, limit } => ports::cmd_ports(&graph, &part, limit),
        Commands::Info { graph } => cmd_info(&graph),
        Commands::Inspect {
            input,
            power_budget,
            member_limit,
        } => match power_budget {
            Some(scope) => cmd_inspect_power_budget(&input, &scope, member_limit.unwrap_or(1_000)),
            None => cmd_inspect(&input),
        },
        Commands::Analyze {
            graph,
            reachability,
            articulation_points: find_ap,
            bridges: find_bridges,
            edge_connectivity: ec,
            routing,
        } => cmd_analyze(
            &graph,
            reachability,
            find_ap,
            find_bridges,
            ec,
            routing.policy(),
        ),
        Commands::Simulate {
            graph,
            workspace,
            fail_cable,
            fail_vertex,
            fail_scope,
            json,
            find_critical,
            max_critical,
            routing,
        } => cmd_simulate(
            graph,
            workspace,
            fail_cable,
            fail_vertex,
            fail_scope,
            find_critical,
            max_critical,
            routing.policy(),
            cli.verbose,
            json,
        ),
        Commands::Reach { graph, from, to } => cmd_reach(&graph, &from, &to),
        Commands::Trace {
            graph,
            from,
            to,
            fail_cables,
            routing,
        } => cmd_trace(
            &graph,
            &from,
            &to,
            &fail_cables,
            routing.policy(),
            cli.verbose,
        ),
        Commands::Validate {
            input,
            checks,
            denied_warnings,
            temp_root,
            format,
            require_checked,
            constraints,
            sources,
        } => cmd_validate(
            &input,
            checks,
            &denied_warnings,
            format,
            temp_root.as_deref(),
            AuthorityPolicy::from_require_checked(require_checked),
            constraints.mode(),
            sources.as_deref(),
        ),
        Commands::Build {
            input,
            output,
            emit_evidence,
            require_checked,
            constraints,
        } => cmd_build(
            &input,
            &output,
            emit_evidence,
            AuthorityPolicy::from_require_checked(require_checked),
            constraints.mode(),
        ),
        Commands::View {
            input,
            port,
            output_dir,
            threads,
            launch,
        } => cmd_view(&input, output_dir, port, threads, launch),
        Commands::Design {
            input,
            workspace,
            name,
            report,
            require_checked,
        } => cmd_design(
            &input,
            &workspace,
            name,
            report,
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::CostedBom {
            workspace,
            parts,
            output,
            require_checked,
        } => cmd_costed_bom(
            &workspace,
            &parts,
            &output,
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::Apply {
            workspace,
            output,
            dry_run,
            require_checked,
        } => cmd_apply(
            &workspace,
            &output,
            dry_run,
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::RenderArtifacts {
            workspace,
            output,
            dry_run,
            require_checked,
        } => cmd_render_artifacts(
            &workspace,
            &output,
            dry_run,
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::VerifyArtifacts {
            dir,
            price_list,
            workspace,
        } => cmd_verify_artifacts(&dir, price_list.as_ref(), workspace.as_ref()),
        Commands::Artifacts {
            workspace,
            output,
            cable_schedule,
            bom,
            labels,
            face_sheets,
            work_orders,
            all,
            manufacturing,
            parts,
            anchor_source,
            require_checked,
        } => cmd_artifacts(
            &workspace,
            &output.unwrap_or_else(|| workspace.join("artifacts")),
            cable_schedule,
            bom,
            labels,
            face_sheets,
            work_orders,
            all,
            manufacturing,
            parts.as_ref(),
            anchor_source.as_ref(),
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::ImportManufacturing {
            input,
            workspace,
            anchor_source,
            require_checked,
        } => cmd_import_manufacturing(
            &input,
            &workspace,
            anchor_source.as_ref(),
            AuthorityPolicy::from_require_checked(require_checked),
        ),
        Commands::Gather {
            input,
            workspace,
            provider,
            url,
            token,
            site,
            netbox_map,
            propose_map,
            field_maps,
            field_map_file,
            devices,
            name,
            medium,
            ignored_columns,
            cutsheet,
        } => cmd_gather(
            input.as_deref(),
            &workspace,
            &provider,
            url.as_deref(),
            token.as_deref(),
            site.as_deref(),
            netbox_map,
            propose_map,
            field_maps,
            field_map_file,
            devices,
            &name,
            medium,
            ignored_columns,
            cutsheet,
        ),
        Commands::Plan {
            workspace,
            lens,
            stale_days,
            approve,
        } => cmd_plan(&workspace, &lens, stale_days, approve),
        Commands::Diff {
            desired,
            observed,
            lens,
            stale_days,
            format,
            name,
            medium,
            devices,
            ignored_columns,
            local_port_names,
            wiring_only,
            cutsheet,
        } => cmd_diff(
            &desired,
            &observed,
            &lens,
            stale_days,
            format,
            &name,
            medium,
            devices.as_deref(),
            &ignored_columns,
            local_port_names,
            wiring_only,
            &cutsheet,
        ),
        Commands::Capture {
            workspace,
            observed,
        } => cmd_capture(&workspace, observed),
        Commands::Change { action } => cmd_change(action),
        Commands::Delta {
            workspace,
            from,
            to,
            format,
        } => cmd_delta(&workspace, &from, &to, format),
        Commands::Baseline { workspace, set } => cmd_baseline(&workspace, set),
    }
}
