// Model facts drive standard Chapel distributions. No RackTwin language SDK.
use IO, JSON, List, Set, Sort, StencilDist;

config const machine = "";
config const nx = 16, ny = 4, nz = 4;

record DomainFact {
  var id: string;
  var socket: string;
  var owner: string;
  var cpus: list(string);
  var memory: list(string);
}
record MachineFacts {
  var format: string;
  var source_uri: string;
  var runtime_observed: bool;
  var domains: list(DomainFact);
}
record DomainOrder : keyComparator {
  proc key(const ref item: DomainFact) { return item.id; }
}
record CaseResult {
  var caseIndex: int;
  var sum_eighths: int;
  var weighted_sum_eighths: int;
}
record Result {
  var status = "passed";
  var language = "chapel";
  var execution = "locales_with_stencil_distribution";
  var source_uri: string;
  var local_shape: [0..<3] int;
  var baseline_cross_socket_bytes: int;
  var optimized_cross_socket_bytes: int;
  var total_halo_bytes: int;
  var assignments_examined: int;
  var socket_assignment: list(int);
  var partition_to_domain: list(string);
  var partition_to_locale: list(int);
  var numerical_cases: [0..<3] CaseResult;
  var all_outputs_equal = true;
  var physical_numa_binding = "not_performed";
  var traffic_scope = "unique FP64 halo values per recipient; not measured Chapel transport bytes";
}

proc processGrid(count: int) {
  var bestSpread = max(int);
  var best = (1, 1, count);
  for px in 1..count {
    if count % px != 0 then continue;
    const rest = count / px;
    for py in 1..rest {
      if rest % py != 0 then continue;
      const pz = rest / py;
      const spread = max(px, py, pz) - min(px, py, pz);
      const smaller = spread < bestSpread || (spread == bestSpread && (px, py, pz) < best);
      if smaller {
        bestSpread = spread;
        best = (px, py, pz);
      }
    }
  }
  return best;
}

proc coordinates(rank: int, grid: 3*int) {
  return (rank % grid[0], (rank / grid[0]) % grid[1], rank / (grid[0] * grid[1]));
}

proc lexicographicallyBefore(const ref candidate: [] int, const ref current: [] int) {
  for rank in candidate.domain {
    if candidate[rank] != current[rank] then return candidate[rank] < current[rank];
  }
  return false;
}

proc derivePlan(const ref facts: MachineFacts, shape: 3*int) {
  if facts.format != "computwin-numa-facts-v1" then
    halt("unsupported NUMA facts format: found " + facts.format + ", accepted computwin-numa-facts-v1");
  if facts.runtime_observed then halt("Portable configured facts require runtime_observed=false");
  const n = facts.domains.size;
  if n < 1 then halt("A stencil needs at least one configured domain");
  var domains = facts.domains.toArray();
  sort(domains, comparator=new DomainOrder());
  var sockets: list(string);
  var components = new set(string);
  var seenIds = new set(string);
  for i in 0..<n {
    for identity in (domains[i].id, domains[i].socket, domains[i].owner) do
      if identity.strip() == "" then halt("Configured identities must be nonempty strings");
    if domains[i].cpus.size == 0 || domains[i].memory.size == 0 then halt("CPU/memory membership required");
    if domains[i].owner != domains[0].owner then halt("Select one topology owner");
    if seenIds.contains(domains[i].id) then halt("Duplicate domain identity");
    seenIds.add(domains[i].id);
    for members in (domains[i].cpus, domains[i].memory) do for component in members {
      if component.strip() == "" then halt("Component identities must be nonempty strings");
      if components.contains(component) then halt("A component has conflicting or duplicated membership");
      components.add(component);
    }
    var knownSocket = false;
    for existing in sockets do if existing == domains[i].socket then knownSocket = true;
    if !knownSocket then sockets.pushBack(domains[i].socket);
  }
  var socketNames = sockets.toArray();
  sort(socketNames);
  var socketIndex: [0..<n] int;
  var capacities: [0..<socketNames.size] int;
  for i in 0..<n {
    var socketOrdinal = -1;
    for s in 0..<socketNames.size do if socketNames[s] == domains[i].socket then socketOrdinal = s;
    socketIndex[i] = socketOrdinal;
    capacities[socketOrdinal] += 1;
  }
  const grid = processGrid(n);
  var traffic: [0..<n, 0..<n] int;
  for s in 0..<n do for d in 0..<n {
    if s == d then continue;
    const a = coordinates(s, grid), b = coordinates(d, grid);
    var values = 1;
    var adjacent = true;
    for param axis in 0..<3 {
      const delta = abs(a[axis] - b[axis]);
      if delta > 1 then adjacent = false;
      else if delta == 0 then values *= shape[axis];
    }
    if adjacent then traffic[s, d] = values * 8;
  }
  var bestCost = max(int);
  var selected: [0..<n] int = socketIndex;
  var examined = 0;
  var picked: [0..<n] bool;
  var current: [0..<n] int;
  proc evaluate() {
    for rank in 0..<n do if !picked[rank] then current[rank] = socketNames.size:int - 1;
    examined += 1;
    var payload = 0;
    for s in 0..<n do for d in 0..<n do
      if current[s] != current[d] then payload += traffic[s, d];
    if payload < bestCost || (payload == bestCost && lexicographicallyBefore(current, selected)) {
      bestCost = payload;
      selected = current;
    }
  }
  proc choose(socket: int, start: int, need: int) {
    if socket == socketNames.size:int - 1 {
      evaluate();
      return;
    }
    if need == 0 {
      choose(socket + 1, 0, capacities[socket + 1]);
      return;
    }
    if start == n then return;
    if !picked[start] {
      picked[start] = true;
      current[start] = socket;
      choose(socket, start + 1, need - 1);
      picked[start] = false;
    }
    choose(socket, start + 1, need);
  }
  if socketNames.size == 1 then evaluate();
  else choose(0, 0, capacities[0]);
  var mapping: [0..<n] int;
  var used: [0..<n] bool;
  for rank in 0..<n do for domainOrdinal in 0..<n {
    if !used[domainOrdinal] && socketIndex[domainOrdinal] == selected[rank] {
      mapping[rank] = domainOrdinal;
      used[domainOrdinal] = true;
      break;
    }
  }
  return (domains, socketIndex, selected, mapping, traffic, examined, grid, bestCost);
}

proc inputValue(globalId: int, total: int, caseIndex: int): real {
  if caseIndex == 0 then return 1.0;
  if caseIndex == 1 then return ((globalId * 17 + 3) % 251 - 125):real / 8;
  return if globalId == total / 2 then 1.0 else 0.0;
}

proc referenceValue(x: int, y: int, z: int, shape: 3*int, grid: 3*int, caseIndex: int): real {
  const (gx, gy, gz) = (grid[0] * shape[0], grid[1] * shape[1], grid[2] * shape[2]);
  const globalId = x + gx * (y + gy * z);
  var value = 0.0;
  for zz in max(0, z - 1)..min(gz - 1, z + 1) do
    for yy in max(0, y - 1)..min(gy - 1, y + 1) do
      for xx in max(0, x - 1)..min(gx - 1, x + 1) {
        const col = xx + gx * (yy + gy * zz);
        value += (if col == globalId then 26.0 else -1.0) * inputValue(col, gx * gy * gz, caseIndex);
      }
  return value;
}

proc rankOf(x: int, y: int, z: int, shape: 3*int, grid: 3*int) {
  return x / shape[0] + grid[0] * (y / shape[1]) + grid[0] * grid[1] * (z / shape[2]);
}

proc executeAssignment(shape: 3*int, grid: 3*int, const ref mapping: [] int) {
  const n = mapping.size;
  const (gx, gy, gz) = (grid[0] * shape[0], grid[1] * shape[1], grid[2] * shape[2]);
  var targets: [0..<grid[0], 0..<grid[1], 0..<grid[2]] locale;
  for rank in 0..<n {
    const (x, y, z) = coordinates(rank, grid);
    targets[x, y, z] = Locales[mapping[rank]];
  }
  const Space = {0..<gx, 0..<gy, 0..<gz};
  const D = stencilDist.createDomain(Space, targetLocales=targets, fluff=(1, 1, 1));
  var input, output: [D] real;
  var errors: [D] int;
  var cases: [0..<3] CaseResult;
  for caseIndex in 0..<3 {
    forall (x, y, z) in D do input[x, y, z] = inputValue(x + gx * (y + gy * z), gx * gy * gz, caseIndex);
    input.updateFluff();
    forall (x, y, z) in D {
      var value = 0.0;
      for dz in -1..1 do for dy in -1..1 do for dx in -1..1 {
        const xx = x + dx, yy = y + dy, zz = z + dz;
        if 0 <= xx && xx < gx && 0 <= yy && yy < gy && 0 <= zz && zz < gz then
          value += (if dx == 0 && dy == 0 && dz == 0 then 26.0 else -1.0) * input[xx, yy, zz];
      }
      output[x, y, z] = value;
      const partition = rankOf(x, y, z, shape, grid);
      errors[x, y, z] = (value != referenceValue(x, y, z, shape, grid, caseIndex) || here.id != mapping[partition]):int;
    }
    if (+ reduce errors) != 0 then halt("Distributed result differs from global reference");
    const sum8 = (+ reduce output) * 8;
    const weighted = + reduce [(x, y, z) in D] ((x + gx * (y + gy * z) + 1) * (output[x, y, z] * 8):int);
    cases[caseIndex] = new CaseResult(caseIndex, sum8:int, weighted);
  }
  return cases;
}

proc run(const ref facts: MachineFacts, shape: 3*int) {
  for n in shape do if n < 1 then halt("Positive local dimensions required");
  const (domains, baseline, selected, mapping, traffic, examined, grid, bestCost) = derivePlan(facts, shape);
  const n = domains.size;
  if numLocales != n then halt("Launch one locale per configured domain (-nl " + n:string + ")");
  var original: [0..<n] int;
  for rank in 0..<n do original[rank] = rank;
  const before = executeAssignment(shape, grid, original), after = executeAssignment(shape, grid, mapping);
  for i in 0..<3 do if before[i] != after[i] then halt("Placement changed numerical output");
  var payload = 0;
  for s in 0..<n do for d in 0..<n do
    if baseline[s] != baseline[d] then payload += traffic[s, d];
  var result: Result;
  result.source_uri = facts.source_uri;
  result.local_shape = [shape[0], shape[1], shape[2]];
  result.baseline_cross_socket_bytes = payload;
  result.optimized_cross_socket_bytes = bestCost;
  result.total_halo_bytes = + reduce traffic;
  result.assignments_examined = examined;
  for rank in 0..<n {
    result.socket_assignment.pushBack(selected[rank]);
    result.partition_to_locale.pushBack(mapping[rank]);
    result.partition_to_domain.pushBack(domains[mapping[rank]].id);
  }
  result.numerical_cases = after;
  return result;
}

proc main() throws {
  if machine == "" then halt("Supply --machine=FACTS.json");
  var reader = openReader(machine, deserializer=new jsonDeserializer());
  const facts = reader.read(MachineFacts);
  reader.close();
  const result = run(facts, (nx, ny, nz));
  var writer = stdout.withSerializer(new jsonSerializer());
  writer.writeln(result);
  writer.flush();
}
