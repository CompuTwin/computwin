// The destination of link `link` of source `source` in `libraries/topologies/rotating_tier.v`
// (`rt_rotating_tier_ports`), written from its parameters: the destination switch is
// `(source + link) % destinations`, and its port is the count of earlier arrivals at that switch
// (whole link cycles of the earlier sources, plus the residual arrivals of the sources inside
// the current cycle). Included by the tests that check rotating-tier wiring.
#[allow(dead_code)]
pub fn rotating_destination(
    source: usize,
    link: usize,
    destinations: usize,
    links_per_source: usize,
) -> (usize, usize) {
    let d = (source + link) % destinations;
    let remaining_sources = source % destinations;
    let remaining_links = links_per_source % destinations;
    let mut port = (source / destinations) * links_per_source
        + remaining_sources * (links_per_source / destinations)
        + link / destinations;
    for s in 0..remaining_sources {
        if (d + destinations - s) % destinations < remaining_links {
            port += 1;
        }
    }
    (d, port)
}
