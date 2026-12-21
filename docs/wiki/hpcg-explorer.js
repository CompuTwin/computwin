// Pure domain operations are exported for independent exact-cost verification.
export function crossSocketBytes(shape, sockets) {
  let total = 0n;
  for (let sender = 0; sender < 8; ++sender) {
    for (let receiver = 0; receiver < 8; ++receiver) {
      if (sockets[sender] === sockets[receiver]) continue;
      let count = 1n;
      for (let axis = 0; axis < 3; ++axis) {
        count *= ((sender >> axis) & 1) === ((receiver >> axis) & 1) ? shape[axis] : 1n;
      }
      total += 8n * count;
    }
  }
  return total;
}

export function comparePlacements(model, shape) {
  if (shape.length !== 3 || shape.some(value => value <= 0n)) throw new Error('Enter three positive integer dimensions.');
  const socketIds = [...new Set(model.domains.map(domain => domain.socket))].sort();
  if (model.domains.length !== 8 || socketIds.length !== 2 || socketIds.some(socket => model.domains.filter(domain => domain.socket === socket).length !== 4)) {
    throw new Error('This explorer implements the documented eight-domain, two-socket case.');
  }
  const baseline = model.domains.map(domain => socketIds.indexOf(domain.socket));
  let selected, minimum, examined = 0;
  for (let mask = 0; mask < 256; ++mask) {
    const assignment = Array.from({length:8}, (_, rank) => (mask >> rank) & 1);
    if (assignment.reduce((sum, bit) => sum + bit, 0) !== 4) continue;
    const cost = crossSocketBytes(shape, assignment);
    ++examined;
    // Match the source controller's deterministic lexicographic tie-break.
    if (minimum === undefined || cost < minimum || (cost === minimum && assignment.join('') < selected.join(''))) {
      minimum = cost; selected = assignment;
    }
  }
  const available = socketIds.map(socket => model.domains.filter(domain => domain.socket === socket));
  const mapping = selected.map(socket => available[socket].shift());
  return {before:crossSocketBytes(shape, baseline), after:minimum, examined, mapping, selected};
}

async function main() {
  const status = document.getElementById('status');
  try {
    const response = await fetch('assets/numa-topology.json');
    if (!response.ok) throw new Error('Configured topology could not be loaded.');
    const model = await response.json();
    const form = document.getElementById('dimensions');
    function update(event) {
      event?.preventDefault();
      try {
        const shape = ['x','y','z'].map(name => {
          const text = form.elements[name].value.trim();
          if (!/^\d+$/.test(text)) throw new Error('Enter positive integer dimensions.');
          return BigInt(text);
        });
        const result = comparePlacements(model, shape);
        document.getElementById('before').textContent = result.before.toLocaleString()+' bytes';
        document.getElementById('after').textContent = result.after.toLocaleString()+' bytes';
        const percent = result.before ? (result.before-result.after)*10000n/result.before : 0n;
        document.getElementById('reduction').textContent = `${percent/100n}.${String(percent%100n).padStart(2,'0')}%`;
        document.getElementById('proof').textContent = `${result.examined} balanced assignments examined. Local rows per partition: ${(shape[0]*shape[1]*shape[2]).toLocaleString()}.`;
        const body = document.getElementById('mapping'); body.replaceChildren();
        result.mapping.forEach((domain, rank) => {
          const row = document.createElement('tr');
          for (const value of [String(rank), model.domains[rank].domain+' / '+model.domains[rank].socket, domain.domain+' / '+domain.socket]) {
            const cell = document.createElement('td'); cell.textContent = value; row.append(cell);
          }
          body.append(row);
        });
        status.textContent = 'Configured-model calculation; no target execution performed.';
      } catch (error) {
        status.textContent = error.message;
        for (const id of ['before','after','reduction']) document.getElementById(id).textContent = '—';
        document.getElementById('mapping').replaceChildren();
        document.getElementById('proof').textContent = '';
      }
    }
    form.addEventListener('submit', update);
    document.getElementById('source').textContent = 'Model source: '+model.source+'. OS node IDs, distances and placement remain unknown.';
    update();
  } catch (error) { status.textContent = error.message+' Preview with the documented local HTTP server.'; }
}

if (typeof document !== 'undefined') main();
