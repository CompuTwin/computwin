use super::*;

pub(crate) fn cmd_gather(
    input: Option<&std::path::Path>,
    workspace_path: &PathBuf,
    provider_name: &str,
    url: Option<&str>,
    token: Option<&str>,
    site: Option<&str>,
    netbox_map: Option<PathBuf>,
    propose_map: Option<PathBuf>,
    field_maps: Vec<String>,
    field_map_file: Option<PathBuf>,
    devices: Option<PathBuf>,
    name: &str,
    medium: Option<CableMedium>,
    ignored_columns: Vec<String>,
    cutsheet: CutSheetImportArgs,
) -> Result<()> {
    let start = Instant::now();
    anyhow::ensure!(
        provider_name == "csv"
            || (cutsheet.decommissioned.is_none()
                && cutsheet.planned.is_none()
                && cutsheet.panels.is_none()
                && cutsheet.dispositions_out.is_none()),
        "--decommissioned, --planned, --panels and --dispositions-out apply only to the csv provider"
    );
    anyhow::ensure!(
        ignored_columns.is_empty() || provider_name == "csv",
        "--ignore-column applies only to the csv provider"
    );
    anyhow::ensure!(
        netbox_map.is_none() || provider_name == "netbox",
        "--netbox-map applies only to the netbox provider"
    );
    anyhow::ensure!(
        propose_map.is_none() || provider_name == "netbox",
        "--propose-map applies only to the netbox provider"
    );
    let mut ws = Workspace::open(workspace_path).with_context(|| {
        format!(
            "Failed to open workspace at {}. Run 'design' first to create one.",
            workspace_path.display()
        )
    })?;
    let desired_state = ws
        .load_desired()
        .context("Failed to load exact desired-state co-constraints")?;
    // A flat design gives one exact device rule per device. A term model gives them for the
    // devices the cut sheet names only (RT-ARCH-1036). The NetBox provider still reads the
    // catalog of a bounded flat view of a term model: its map resolves every device (v1.1,
    // RT-ARCH-758 deferred), kept in the ticket as open.
    // The catalog the NetBox identity map is checked against: a flat design lists its devices, a
    // term model answers by path down its cell chain (RT-ARCH-1036: no flat view).
    let fabric_workspace::DesiredState::TermModel(desired_model) = &desired_state;
    let term_resolver = desired_model.resolver()?;
    let catalog = || -> Result<Box<dyn fabric_reconcile::desired_catalog::DesignCatalog + '_>> {
        Ok(Box::new(fabric_reconcile::term_plan::TermCatalog(
            term_resolver.session(),
        )))
    };

    if let Some(out) = propose_map.as_deref() {
        return propose_netbox_map(&*catalog()?, url, token, site, out);
    }

    let (observed, provider_label) = match provider_name {
        "csv" => {
            // RT-ARCH-771: a medium column gives each row its medium; --medium
            // covers rows without one and must agree with the rest.
            let input =
                input.ok_or_else(|| anyhow::anyhow!("CSV provider requires an input file path"))?;
            info!("Gathering observed state from {:?}", input);

            // Build field mapping
            let mut field_mapping = match field_map_file {
                Some(ref path) => FieldMapping::from_json_file(path)
                    .context("Failed to load field mapping file")?,
                None => FieldMapping::new(),
            };
            if !field_maps.is_empty() {
                let cli_mapping =
                    FieldMapping::from_pairs(&field_maps).context("Invalid --map argument")?;
                field_mapping.field_map.extend(cli_mapping.field_map);
            }

            let options = CutSheetOptions {
                name: name.to_string(),
                device_metadata: devices,
                field_mapping,
                medium,
                ignored_columns,
                ..Default::default()
            };
            let file = std::fs::File::open(input)
                .with_context(|| format!("Failed to open cut-sheet CSV {}", input.display()))?;
            let lookup = |names: &[String]| {
                crate::term_resolver::device_rules(&desired_model.facts().model, names)
            };
            let rules: Option<&fabric_model::cutsheet::CutSheetDeviceLookup<'_>> = Some(&lookup);
            let result = import_cutsheet_with_device_lookup(file, options, &cutsheet, rules)
                .context("Failed to parse cut-sheet")?;

            for w in &result.import.warnings {
                println!("  WARNING: {}", w);
            }
            for line in &result.disposition_lines {
                println!("  {line}");
            }
            let result = result.import;

            let evidence = Evidence::import_now(format!("cutsheet:{}", input.display()));
            let obs = fabric_to_observed(&result.fabric, evidence)?;
            let label = format!("{}", input.display());
            (obs, label)
        }
        "netbox" => {
            let url = url.ok_or_else(|| {
                anyhow::anyhow!("NetBox provider requires --url or NETBOX_URL env var")
            })?;
            let token = token.ok_or_else(|| {
                anyhow::anyhow!("NetBox provider requires --token or NETBOX_TOKEN env var")
            })?;

            // Parse the map and check it against the design before any request.
            let map_path = netbox_map.as_deref().ok_or_else(|| {
                anyhow::anyhow!(
                    "NetBox provider requires --netbox-map <map.json>, a {} document that maps \
                     NetBox device and port IDs to design paths",
                    fabric_reconcile::netbox_map::NETBOX_MAP_FORMAT
                )
            })?;
            let map = fabric_reconcile::netbox_map::read_map_file(map_path)?;
            let catalog = catalog()?;
            map.check_against_design(&*catalog)
                .with_context(|| format!("Invalid NetBox map {}", map_path.display()))?;

            info!("Gathering observed state from NetBox: {}", url);
            println!("Connecting to NetBox: {}", url);
            if let Some(s) = site {
                println!("  Filtering by site: {}", s);
            }

            let client = fabric_reconcile::netbox::NetBoxClient::new(url, token)?;
            let gathered =
                fabric_reconcile::netbox::gather_from_netbox(&client, site, &map, &*catalog)?;
            let report = &gathered.report;
            println!(
                "  NetBox cables: {} gathered, {} planned skipped, {} decommissioning excluded, {} excluded by termination type; {} NetBox devices not in the map",
                report.cables_gathered,
                report.planned_cables_skipped,
                report.decommissioning_cables_excluded,
                report.excluded_cables,
                report.devices_not_in_map
            );
            let obs = gathered.topology;
            let label = format!("netbox:{}", url);
            (obs, label)
        }
        other => anyhow::bail!(
            "Unknown provider '{}'. Available providers: csv, netbox",
            other
        ),
    };

    println!(
        "Gathered: {} devices, {} links",
        observed.devices.len(),
        observed.links.len(),
    );

    // Validate the existing timeline before saving the gathered snapshot. A
    // corrupt timeline is part of the workspace's durable state, not an
    // optional side channel that gather may silently ignore.
    let timeline_store = fabric_workspace::timeline::TimelineStore::open(&ws.root)
        .context("Failed to open drift timeline")?;
    fabric_workspace::timeline::change::validate_observed_append(&timeline_store)
        .context("Failed to validate drift timeline before gathering observed state")?;

    let snapshot_path = ws
        .save_observed(&observed)
        .context("Failed to save observed snapshot")?;

    fabric_workspace::timeline::change::capture_observed(&timeline_store, &observed, "gather")
        .context("Failed to capture gathered state in the drift timeline")?;

    ws.append_audit(fabric_workspace::AuditEntry::now(
        fabric_workspace::AuditAction::ObservedGathered {
            provider: provider_name.into(),
        },
        format!(
            "Gathered {} links from {}",
            observed.links.len(),
            provider_label,
        ),
    ))?;

    println!(
        "Observed state saved to {:?} in {:.2}s",
        snapshot_path,
        start.elapsed().as_secs_f64()
    );
    Ok(())
}

/// `gather --provider netbox --propose-map OUT`: draft the identity map for review.
/// Gathers nothing and writes no workspace state. Never overwrites a file, so a
/// reviewed map is not lost to a rerun.
fn propose_netbox_map(
    catalog: &dyn fabric_reconcile::desired_catalog::DesignCatalog,
    url: Option<&str>,
    token: Option<&str>,
    site: Option<&str>,
    out: &std::path::Path,
) -> Result<()> {
    use fabric_reconcile::netbox::{NetBoxClient, NetBoxSnapshot};
    use fabric_reconcile::netbox_map_proposal::{propose_map, SuggestionKind};

    anyhow::ensure!(
        !out.exists(),
        "{} already exists; --propose-map never overwrites a file",
        out.display()
    );
    let url =
        url.ok_or_else(|| anyhow::anyhow!("NetBox provider requires --url or NETBOX_URL env var"))?;
    let token = token.ok_or_else(|| {
        anyhow::anyhow!("NetBox provider requires --token or NETBOX_TOKEN env var")
    })?;
    println!("Connecting to NetBox: {}", url);
    let client = NetBoxClient::new(url, token)?;
    let snapshot = NetBoxSnapshot::fetch(&client, site)?;
    let proposal = propose_map(&snapshot, catalog);
    std::fs::write(out, proposal.encode()?)
        .with_context(|| format!("Failed to write {}", out.display()))?;
    let suggested = |kind| {
        proposal
            .suggestions
            .iter()
            .filter(|suggestion| suggestion.kind == kind)
            .count()
    };
    println!(
        "Proposal written to {}: {} devices and {} ports matched exactly; {} device and {} port suggestions; {} unresolved",
        out.display(),
        proposal.map.devices.len(),
        proposal.map.ports.len(),
        suggested(SuggestionKind::Device),
        suggested(SuggestionKind::Port),
        proposal.unresolved.len()
    );
    println!(
        "Nothing was gathered. Review the proposal, then save its `map` object as a {} file and pass it with --netbox-map.",
        fabric_reconcile::netbox_map::NETBOX_MAP_FORMAT
    );
    Ok(())
}
