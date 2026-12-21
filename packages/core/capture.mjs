import { TargetSessionClient } from '@memdev/core/target-client';
import { compareMachinePageKeys, developmentContractVersion, machinePageItemKey } from '@memdev/contracts';
import { pathToFileURL } from 'node:url';

// Validate actual captured parent edges; display names are opaque identities.
function hierarchyChain(detail, rows) {
  const property = detail.properties.hierarchy_ancestry;
  if (property?.state !== 'known') return null;
  const chain = property.value;
  if (!Array.isArray(chain) || !chain.length) throw new Error('Invalid captured hierarchy ancestry');
  let expected = detail.entity.path;
  const seen = new Set();
  for (const row of chain) {
    if (row.path !== expected || seen.has(row.path) || typeof row.kind !== 'string') throw new Error('Conflicting or cyclic captured hierarchy ancestry');
    seen.add(row.path);
    const signature = JSON.stringify([row.parent_path,row.kind]);
    if (rows.has(row.path) && rows.get(row.path) !== signature) throw new Error('Conflicting captured hierarchy parent or kind');
    rows.set(row.path,signature);
    expected = row.parent_path;
  }
  if (expected !== null) throw new Error('Incomplete captured hierarchy ancestry');
  return chain;
}

/** Controller: a workload-independent fact projection for non-SDK consumers. */
export function numaFacts(capture) {
  if (capture?.strategy !== 'numa' || !Array.isArray(capture.details)) throw new Error('Configured NUMA capture required');
  const identity = (value, name) => {
    if (typeof value !== 'string' || !value.trim()) throw new Error(`${name} identity must be a nonempty string`);
    return value;
  };
  const owner = identity(capture.scope?.owner, 'Topology owner');
  if (typeof capture.source?.uri !== 'string') throw new Error('Capture source URI must be a string');
  const known = (detail, key) => {
    const property = detail?.properties?.[key];
    if (property?.state !== 'known') throw new Error(`Unknown ${key}`);
    return property.value;
  };
  const domains = new Map(), components = new Set();
  for (const detail of capture.details) {
    const kind = known(detail, 'component_kind');
    if (kind !== 'cpu' && kind !== 'memory') continue;
    const id = identity(known(detail, 'configured_numa_domain_id'), 'Configured NUMA domain');
    const socket = identity(known(detail, 'configured_numa_socket_id'), 'Configured NUMA socket');
    if (detail.entity?.owner_path !== owner) throw new Error('Select one explicit NUMA topology owner');
    const component = identity(detail.entity?.component_id, 'Component');
    if (components.has(component)) throw new Error('Duplicate component identity');
    components.add(component);
    const entry = domains.get(id) ?? { id, socket, owner, cpus: [], memory: [] };
    if (entry.socket !== socket) throw new Error('Conflicting socket membership');
    entry[kind === 'cpu' ? 'cpus' : 'memory'].push(component);
    domains.set(id, entry);
  }
  const result = [...domains.values()].sort((a,b) => a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
  if (!result.length || result.some(d => !d.cpus.length || !d.memory.length)) throw new Error('CPU and memory membership required');
  for (const domain of result) { domain.cpus.sort(); domain.memory.sort(); }
  return { format: 'computwin-numa-facts-v1', source_uri: capture.source.uri, runtime_observed: false, domains: result };
}

/** Target session retrieval; execution decisions belong to the workload. */
export async function captureDefinition(options) {
  let client;
  let snapshot;
  let capture;
  let failure;
  const calls = [];
  const cleanupErrors = [];
  async function call(tool, request) {
    let response;
    try { response = await client.call(tool, { contract_version: developmentContractVersion, ...request }); }
    catch (error) { calls.push({ tool, request, error: { code: error.code, message: error.message } }); throw error; }
    calls.push({ tool, request, response });
    if (response.status !== 'ok') throw new Error(`${tool}: ${JSON.stringify(response.error)}`);
    return response;
  }
  async function pages(tool, request, kind) {
    const items = [], cursors = new Set();
    let cursor, previous, metadata, total;
    const invalid = message => { throw Object.assign(new Error(`Capture page ${message}`), { code: 'PROTOCOL' }); };
    do {
      const page = await call(tool, { ...request, ...(cursor ? { cursor } : {}) });
      // The client validates each page. Reconcile the complete walk using only
      // frozen v1 fields; additive output metadata is not part of its identity.
      const current = JSON.stringify([
        page.snapshot?.session_id, page.snapshot?.snapshot_id, page.snapshot?.fingerprint,
        page.source?.uri, page.source?.sha256, page.source?.kind, page.source?.version,
        page.authority?.policy, page.authority?.evidence_level, page.authority?.policy_satisfied,
        page.coverage?.internal_topology, page.coverage?.runtime,
      ]);
      if (metadata !== undefined && current !== metadata) invalid('metadata changed during traversal');
      metadata ??= current;
      if (page.total_count !== undefined) {
        if (total !== undefined && total !== page.total_count) invalid('exact total changed during traversal');
        total = page.total_count;
      }
      for (const item of page.items) {
        const key = machinePageItemKey(kind, item);
        if (previous !== undefined && compareMachinePageKeys(previous, key) >= 0) invalid('repeated or reordered an item');
        previous = key;
      }
      items.push(...page.items);
      if (total !== undefined && (items.length > total || (page.next_cursor !== null && items.length >= total))) invalid('continuation exceeds the exact total');
      cursor = page.next_cursor;
      if (cursor !== null) {
        if (cursors.has(cursor)) invalid('repeated a continuation cursor');
        cursors.add(cursor);
      }
    } while (cursor !== null);
    if (total !== undefined && items.length !== total) invalid('completed before the exact total was returned');
    return items;
  }
  try {
    if (!['numa','rack','device'].includes(options.strategy)) throw new Error('Unsupported capture strategy');
    if (options.strategy === 'device' && (typeof options.owner !== 'string' || !options.owner.trim())) throw new Error('An exact device identity is required');
    client = await TargetSessionClient.connect({
      command: options.executable, cwd: options.root, roots: [options.root],
      ...(options.scratch ? {env: {TMPDIR: options.scratch, TMP: options.scratch, TEMP: options.scratch}} : {}),
    });
    const resolved = await call('computwin_resolve_machine', { source_uri: pathToFileURL(options.machine).href });
    snapshot = resolved.snapshot;
    // Device scope is one explicitly requested identity, not a hierarchy prefix.
    const items = options.strategy === 'device' ? [{entity:{kind:'device',path:options.owner}}] : await pages('computwin_list_components', {
      snapshot, kinds: [options.strategy === 'numa' ? 'internal_component' : 'device'],
      ...(options.strategy === 'numa' ? { owner_path: options.owner } : { hierarchy_scope: options.owner }), page_size: client.capabilities.limits.default_page_size,
    }, 'components');
    const details = [];
    const components = [];
    const connections = [];
    const scopeRows = new Map(), members = new Set();
    for (const item of items) {
      const detail = (await call('computwin_inspect_component', { snapshot, entity: item.entity })).detail;
      if (options.strategy === 'device' && (detail.entity.kind !== 'device' || detail.entity.path !== options.owner)) throw new Error('Captured identity does not match the exact requested device');
      // Rack membership is an explicit property, independent of path spelling.
      if (options.strategy === 'rack') {
        const rack = detail.properties.rack_id;
        const chain = hierarchyChain(detail, scopeRows);
        if (rack?.state !== 'known') throw new Error('Selected hierarchy device has unknown rack membership');
        if (chain && chain.find(row=>row.kind==='rack')?.path !== rack.value) throw new Error('Captured rack disagrees with exact hierarchy');
        if (rack.value !== options.owner && !chain?.some(row=>row.path===options.owner && ['row','plane','hall','datacenter','floor','campus','region'].includes(row.kind))) throw new Error('Device returned outside selected captured hierarchy scope');
        members.add(rack.value);
      }
      details.push(detail);
      if (options.includeComponents && ['rack','device'].includes(options.strategy)) {
        const internal = await pages('computwin_list_components', {
          snapshot, kinds: ['internal_component'], owner_path: item.entity.path,
          page_size: client.capabilities.limits.default_page_size,
        }, 'components');
        for (const component of internal) {
          components.push((await call('computwin_inspect_component', {snapshot, entity: component.entity})).detail);
        }
      }
      if (options.connections) {
        const requestedPageSize = options.connectionPageSize ?? client.capabilities.limits.default_page_size;
        if (!Number.isSafeInteger(requestedPageSize) || requestedPageSize < 1) throw new Error('connectionPageSize must be a positive safe integer');
        const pageSize = Math.min(requestedPageSize, client.capabilities.limits.max_page_size ?? client.capabilities.limits.default_page_size);
        const includeInternalPorts = options.includeInternalPorts === true && item.entity.kind === 'device';
        connections.push(...await pages('computwin_query_connections', { snapshot, entity: item.entity, direction: 'both',
          ...(includeInternalPorts ? {include_internal_ports: true} : {}), page_size: pageSize }, 'connections'));
      }
    }
    if (options.strategy === 'rack' && !details.length) throw new Error('No devices have the selected rack or captured facility ancestry; recapture known hierarchy facts');
    const scope = {owner:options.owner};
    if (options.strategy === 'rack' && (members.size !== 1 || !members.has(options.owner))) scope.members = [...members].sort();
    capture = { version: 1, strategy: options.strategy, scope,
      source: resolved.source, snapshot, coverage: resolved.coverage, authority: resolved.authority,
      details, ...(options.includeComponents && ['rack','device'].includes(options.strategy) ? { components } : {}),
      ...(options.connections ? { connections } : {}), calls };
  } catch (error) {
    failure = error;
  } finally {
    try {
      if (snapshot) await call('computwin_release_machine', { snapshot });
    } catch (error) {
      failure ??= error;
      cleanupErrors.push({ stage: 'release', code: error.code, message: error.message });
    }
    try { await client?.close(); }
    catch (error) {
      failure ??= error;
      cleanupErrors.push({ stage: 'close', code: error.code, message: error.message });
    }
  }
  if (failure) {
    failure.capture = { ...(capture ?? { snapshot, calls }),
      ...(cleanupErrors.length ? { cleanup_errors: cleanupErrors } : {}) };
    throw failure;
  }
  return capture;
}
