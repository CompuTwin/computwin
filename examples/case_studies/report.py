"""Produce a browsable case-study report from completed evidence, never sample success."""
import argparse
from datetime import datetime, timezone
from html import escape
from pathlib import Path
from statistics import median
from .io import read_json, write_json, write_text, ensure_directory, write_cost_plot


MODEL_ROLES = {
    'hpcg-placement': ('NUMA / placement', 'Which partitions should share a socket when halo traffic is uneven?', 'Explicit socket membership and workload geometry jointly determine the chosen balanced cut.'),
    'ring-reduce': ('NVL topology / collectives', 'Which ranks should be neighbors to avoid unnecessary crossings between connected domains?', 'Connected-domain membership changes neighbor ordering. Chunking is an additional algorithmic change to the educational baseline.'),
    'rack-aggregation': ('Datacenter / aggregation', 'Where should repeated keys be combined before their payload crosses a rack boundary?', 'Configured compute/rack membership defines the additional combine groups. Serialization and the extra stage are counted.'),
    'transpose': ('GPU / memory access', 'Which existing transpose variant fits the declared memory-access assumptions?', 'Native topology supplies GPU domains; a separate stated supplement supplies warp, bank and sector properties for the address analysis.'),
    'fused-norm': ('NUMA / kernel fusion', 'Can the residual update compute its norm while the data is already being touched?', 'The model supplies domain-local partitions. Fusion itself is a general optimization and its savings do not depend on CompuTwin.'),
    'block-spmv': ('NUMA / sparse data reuse', 'Can several right-hand sides reuse each sparse coefficient load?', 'The model supplies matrix ownership by domain. Register batching is a general kernel optimization, tested independently of physical NUMA affinity.'),
    'cached-inference': ('Inference / state reuse', 'Which decoder state can be reused, and where should its cache heads belong?', 'Connectivity informs replica and cache-head placement. KV reuse is a general inference technique; the local timing gain is not a topology speedup.'),
}


def metrics(case, result):
    """Controller: translate each verified measurement contract into display quantities."""
    first = result.get('cases', [{}])[0]
    if case == 'hpcg-placement':
        return first['baseline_cross_socket_bytes'], first['optimized_cross_socket_bytes'], 'bytes per SpMV', first
    if case == 'fused-norm':
        return first['baseline_logical_bytes'], first['optimized_logical_bytes'], 'logical vector-pass bytes', first
    if case == 'block-spmv':
        first = result['cases'][1]
        return first['baseline_matrix_logical_bytes'], first['optimized_matrix_logical_bytes'], 'logical coefficient/index bytes', first
    if case == 'cached-inference':
        return first['baseline_projected_token_positions'], first['optimized_projected_token_positions'], 'projected token positions', first
    if case == 'ring-reduce':
        variants = result['configured_plan']['variants']
        return variants[0]['cross_domain_payload_bytes'], variants[1]['cross_domain_payload_bytes'], 'bytes; ordering alone', None
    if case == 'rack-aggregation':
        return first['baseline']['cross_rack_bytes'], first['optimized']['cross_rack_bytes'], 'encoded cross-rack bytes', first
    if case == 'transpose':
        analysis = result['analysis']
        return analysis['variants'][0]['column_read_rounds'], analysis['selected']['column_read_rounds'], 'modeled bank rounds', None
    raise ValueError('No metric contract for ' + case)


def generate(evidence, site):
    """Process: read actual results, derive display facts, plot and write static pages."""
    checkpoint = read_json(evidence / 'checkpoint.json')
    source_evidence = Path(checkpoint.get('source_evidence', str(evidence)))
    if checkpoint['status'] != 'passed':
        raise ValueError('Use completed evidence; failed runs cannot be presented as successful studies')
    catalog = {case['id']: case for case in read_json(Path(__file__).with_name('catalog.json'))}
    records = []
    for entry in checkpoint['cases']:
        result = read_json(Path(entry['result']))
        before, after, unit, timing = metrics(entry['case'], result)
        records.append({'id': entry['case'], 'catalog': catalog[entry['case']], 'result': result,
                        'before': before, 'after': after, 'unit': unit,
                        'reduction': 1 - after / before if before else 0, 'timing': timing})
    ensure_directory(site / 'assets')
    write_cost_plot(records, site / 'assets/case-costs.svg')
    title = 'What changes when the machine is explicit?'
    nav = navigation()
    rows, pages = [], []
    for record in records:
        case, result = record['catalog'], record['result']
        name = record['id']; timing = record['timing']
        local = 'No target timing claim'
        if timing and 'baseline_median_seconds' in timing:
            ratio = timing['baseline_median_seconds'] / timing['optimized_median_seconds']
            local = f"{ratio:.2f}× ratio of local medians"
        elif timing and 'local_serial_median_seconds' in timing:
            local = 'Serial control timings approximately unchanged'
        rows.append(f'<tr><td><a href="case-{name}.html">{escape(case["title"])}</a></td><td>{escape(case["metric"])}</td><td>{record["reduction"]:.2%} lower</td><td>{escape(local)}</td></tr>')
        conditions = ''.join('<li>' + escape(str(value)) + '</li>' for value in result.get('not_established', []))
        role = MODEL_ROLES[name]
        detail = f'''<p class="eyebrow">Case study · {escape(role[0])}</p><h1>{escape(case['title'])}</h1>
<p><strong>{record['reduction']:.2%} lower {escape(case['metric'].lower())}</strong> under the recorded conditions.</p>
<h2>The engineering decision</h2><p>{escape(role[1])}</p>
<h2>The baseline and change</h2><p>{escape(case['baseline'])}.</p><p>{escape(case['change'])}.</p>
<h2>What the machine model contributes</h2><p>{escape(case['machine'])}. {escape(role[2])}</p>
<h2>Evidence</h2><p>{escape(case['evidence'])}.</p>
<table><tr><th>Baseline</th><th>Candidate</th><th>Unit</th></tr><tr><td>{record['before']:,}</td><td>{record['after']:,}</td><td>{escape(record['unit'])}</td></tr></table>
<p>{escape(local)}. Local measurements are from one recorded environment and do not establish performance on the modeled machine.</p>
<h2>Controls and tradeoffs</h2><p>{escape(case['control'])}.</p>
<p><a href="model-validation.html#use-case-tests">Use-case tests and controls</a> describes the relevant numerical, model-change and failure checks. Zero savings is a valid outcome when the baseline already suits the supplied model.</p>
<h2>Repeat it</h2><pre><code>python3 -m examples.case_studies.run --sources /path/to/sources.json --cases {name}</code></pre>
<p>See <code>examples/case_studies/README.md</code> for fetching the reviewed sources, replay fixtures, full commands and interpretation.</p>
<h2>Execution scope</h2><p>{escape(case['runtime_scope'])}.</p><ul>{conditions}</ul>
<p><a href="{escape(case['source'], quote=True)}">Upstream source</a>. This is a separate experiment, not an upstream benchmark score or a claim to outperform an optimized production implementation.</p>'''
        detail += '<p>The figures retain the original workload, measurements and timing samples. Later regression checks do not replace those samples.</p>'
        if name == 'rack-aggregation':
            detail += '<p>This page is the 24-rack replay: 192 configured compute devices. The first-rack scope of the same authored definition is owner <code>DC.HALL.ROW_0.RACK_0</code>. <a href="datacenter.html">The datacenter inference path</a> names both scopes, the capture command, and the launch mapping a program reads.</p>'
        if name == 'ring-reduce':
            counterexample = result['runtime'].get('floating_point_counterexample')
            if counterexample:
                detail += '<h2>Numerical association matters</h2><p>The actual floating-point counterexample produced different results after reordering. Exact toy sums do not establish bitwise equivalence for arbitrary gradients.</p>'
        if name == 'block-spmv':
            detail += '<p>The generic three-RHS path is included as a performance counterexample: fewer modeled coefficient loads can still yield slower code. One RHS delegates to the upstream kernel. Input packing is timed separately; output unpacking is not included.</p>'
        page = f'case-{name}.html'
        write_text(site / page, html(case['title'], nav, detail))
        pages.append(page)
    body = f'''<p class="eyebrow">Existing-code portfolio</p><h1>{title}</h1>
<p class="lead">Explore {len(records)} recorded {'study' if len(records) == 1 else 'studies'} below. Start with the machine fact, follow the code change, then inspect the evidence.</p>
<div class="cards two"><article><h2>Decisions driven by topology</h2><p>HPCG placement uses domain/socket membership. Ring ordering uses connected domains. Rack aggregation uses compute/rack membership. CUDA variant selection additionally uses an explicit memory-system supplement.</p></article><article><h2>Workload techniques placed on the model</h2><p>Fusion, batched SpMV and KV reuse are general software optimizations. The model contributes partition ownership, replica layout or cache-head placement; it does not cause their underlying algorithmic savings.</p></article></div>
<p>Each study separates defined cost, actual numerical execution and measured local timing. <a href="portable-stencil.html">The Python, Chapel and Julia stencil</a> carries one of these ideas through three working language implementations.</p>
<p><a href="model-validation.html#use-case-tests">See which tests support each use case</a>, including alternate models, no-benefit controls and explicit failure paths. The figures below retain their original recorded inputs and timing samples.</p>
<img src="assets/case-costs.svg" alt="Baseline-normalized defined costs for the recorded studies" style="width:100%;height:auto">
<table><thead><tr><th>Study</th><th>Defined cost</th><th>Recorded reduction</th><th>Local measurement</th></tr></thead><tbody>{''.join(rows)}</tbody></table>
<p>These percentages use different units and objectives; they are not a ranking of target speedups. The ring headline measures ordering alone; chunking is a separate additional variant. CUDA has analysis and CPU semantic evidence, with target execution unfinished.</p>
<h2>Run one useful experiment first</h2><p>The rack aggregation case needs only Python and no source download:</p><pre><code>python3 -m examples.case_studies.run --cases rack-aggregation</code></pre><h2>Repeat the complete portfolio</h2><pre><code>python3 -m examples.case_studies.fetch_sources
python3 -m examples.case_studies.run --sources /path/to/sources.json</code></pre>
<p>The source runner uses passive model snapshots by default. No native service, target hardware or cluster is required. An explicit fetch command retrieves upstream code into isolated local checkouts; the run command does not download code.</p>
<p><a href="hpcg-explorer.html">Explore NUMA placement interactively</a>: change the stencil dimensions and inspect the exact balanced cut. This calculation is separate from the recorded numerical kernel tests.</p>
<p>Read <code>examples/case_studies/README.md</code> for prerequisites and individual commands. Open that directory as a VS Code workspace to use the supplied machine profiles and source bindings.</p>
<p>Each reproduction writes source revisions, commands, raw samples, numerical comparisons and failures to its output directory. Compare those results with the stated conditions; timings depend on the execution environment.</p>'''
    index_nav = nav.replace('href="case-studies.html"', 'href="case-studies.html" aria-current="page"')
    write_text(site / 'case-studies.html', html(title, index_nav, body))
    write_json(evidence / 'report.json', {'status': 'generated', 'site': str(site), 'pages': pages,
                                         'source_evidence': str(source_evidence), 'generated_utc': datetime.now(timezone.utc).isoformat()})
    return records


def navigation():
    return '<nav aria-label="Main"><a href="index.html">Overview</a><a href="getting-started.html">Get started</a><a href="llm-examples.html">Inference</a><a href="hardware-runs.html">Hardware runs</a><a href="datacenter.html">Datacenter</a><a href="how-it-works.html">How it works</a><a href="case-studies.html">Case studies</a><a href="contributing.html">Contribute</a></nav>'


def html(title, nav, body):
    body = body.replace('<table>', '<div class="table-scroll"><table>').replace('</table>', '</table></div>')
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><meta name="description" content="{escape(title, quote=True)}: model facts, a concrete code change and reproducible evidence."><title>{escape(title)} · CompuTwin</title><link rel="stylesheet" href="style.css"></head>
<body><a class="skip-link" href="#main">Skip to content</a><header><a class="brand" href="index.html"><span class="brand-mark" aria-hidden="true">▦</span>CompuTwin<span class="brand-detail">Machine-aware development</span></a>{nav}</header><main id="main">{body}</main><footer><div><strong>CompuTwin</strong><p>Machine facts. Explainable choices. Executable code.</p></div><nav aria-label="More"><a href="status.html">Capabilities &amp; evidence</a><a href="playthrough.html">Watch the walkthrough</a><a href="contributing.html#license">MIT OR Apache-2.0</a></nav><p class="fine">Results describe the recorded experiment. Defined costs, local execution and target performance remain distinct.</p></footer></body></html>
'''


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('evidence', type=Path)
    parser.add_argument('--site', type=Path, default=Path('docs/wiki'))
    args = parser.parse_args()
    generate(args.evidence.resolve(), args.site.resolve())


if __name__ == '__main__':
    main()
