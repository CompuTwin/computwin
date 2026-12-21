//! Inspect a Specctra board and optional Freerouting session:
//! `cargo run -p fabric-route --example route_inspect -- board.dsn [session.ses]`
use std::process::ExitCode;

use fabric_route::{connectivity::analyze, contract::Connectivity, specctra};
use sha2::{Digest, Sha256};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dsn_path) = args.first() else {
        eprintln!("usage: route_inspect board.dsn [session.ses]");
        return ExitCode::from(2);
    };
    let bytes = match std::fs::read(dsn_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("{dsn_path}: {e}");
            return ExitCode::from(1);
        }
    };
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let dsn = match specctra::parse_dsn(&String::from_utf8_lossy(&bytes)) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{dsn_path}: {e}");
            return ExitCode::from(1);
        }
    };
    let copper = match args.get(1) {
        Some(path) => match std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|t| specctra::parse_ses(&t).map_err(|e| e.to_string()))
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("{path}: {e}");
                return ExitCode::from(1);
            }
        },
        None => dsn.wiring.clone(),
    };
    // With a session, also count the board copper the router keeps (fix/protect).
    let copper = if args.get(1).is_some() && std::env::var_os("SES_ONLY").is_none() {
        dsn.wiring.kept_by_router().merged(&copper)
    } else {
        copper
    };
    let started = std::time::Instant::now();
    let result = match analyze(&dsn, &copper, &sha) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("analyze: {e}");
            return ExitCode::from(1);
        }
    };
    let open: Vec<_> = result
        .nets
        .iter()
        .filter(|n| matches!(n.connectivity, Connectivity::Open { .. }))
        .collect();
    println!(
        "layers={} placements={} nets={} wires={} vias={} open_nets={} missing_connections={} unsupported={} analyze_ms={}",
        dsn.layers.len(), dsn.placements.len(), dsn.nets.len(), copper.wires.len(), copper.vias.len(),
        open.len(), result.missing_connections(), result.unsupported.len(), started.elapsed().as_millis()
    );
    for item in result.unsupported.iter().take(8) {
        println!("unsupported: {item}");
    }
    for net in open.iter().take(12) {
        if let Connectivity::Open { islands, missing } = &net.connectivity {
            let sizes: Vec<usize> = islands.iter().map(Vec::len).collect();
            println!("open {} missing={} islands={:?}", net.net, missing, sizes);
        }
    }
    ExitCode::SUCCESS
}
