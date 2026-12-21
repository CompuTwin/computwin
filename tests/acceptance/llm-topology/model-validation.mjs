// Offline validation: reuse explicit captures; no native server or cluster connection.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { promisify, parseArgs } from 'node:util';
import { mkdtemp, mkdir, readFile, writeFile } from 'node:fs/promises';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const { values } = parseArgs({ options: {
  'training-capture': { type: 'string' }, 'inference-capture': { type: 'string' },
} });
assert(values['training-capture'] && values['inference-capture'], 'Supply --training-capture and --inference-capture');
const root = fileURLToPath(new URL('../../../', import.meta.url));
const execute = promisify(execFile), python = process.env.MEMDEV_PYTHON_EXECUTABLE ?? 'python3';
const env = { ...process.env, PYTHONDONTWRITEBYTECODE: '1',
  GLOO_SOCKET_IFNAME: process.env.GLOO_SOCKET_IFNAME ?? (process.platform === 'darwin' ? 'lo0' : 'lo') };
const parent = join(root, 'build/milestones/M3.1/model-validation');
await mkdir(parent, { recursive: true });
const out = await mkdtemp(join(parent, 'run-'));
console.log('Model-validation evidence:', out);
async function run(name, args) {
  let result;
  try { result = await execute(python, args, { cwd: root, env }); }
  catch (error) { result = error; throw error; }
  finally {
    await writeFile(join(out, name + '.stdout.log'), result?.stdout ?? '');
    await writeFile(join(out, name + '.stderr.log'), result?.stderr ?? '');
  }
  return result.stdout;
}
function compatibleDegrees(model, domainSizes) {
  const largest = domainSizes.length ? Math.max(...domainSizes) : 0;
  const fields = ['heads', 'kv_heads', 'hidden', 'ffn', 'vocab'];
  const degrees = [];
  for (let size = 1; size <= Math.min(model.kv_heads, largest); size++) {
    if (fields.every(field => Number.isInteger(model[field]) && model[field] % size === 0)) degrees.push(size);
  }
  return degrees;
}
await run('contract-tests', ['-m', 'unittest', 'discover', '-s', 'tests/acceptance/llm-topology', '-v']);
const runs = [];
let shapeTraces = 0, numericalRuns = 0;
for (const mode of ['training', 'inference']) {
  const captured = resolve(values[mode + '-capture']);
  // Retain the exact input to this offline experiment, without changing its receipt.
  await writeFile(join(out, mode + '-topology.json'), await readFile(captured));
  const naturalText = await run(mode + '-natural-plan', ['-B', 'examples/llm-topology/planner.py', captured, '--mode', mode]);
  const natural = JSON.parse(naturalText);
  assert.equal(natural.status, 'planned', natural.reason);
  const degrees = compatibleDegrees(natural.model, natural.nvlink_domains_gpu_counts);
  assert.ok(degrees.length > 0, 'The captured domains admit no tensor-parallel degree');
  assert.equal(natural.mesh.tp, degrees.at(-1));
  for (const tp of degrees) {
    const name = mode + '-tp' + tp, planned = join(out, name + '-plan.json');
    const text = tp === natural.mesh.tp ? naturalText : await run(name + '-plan', ['-B', 'examples/llm-topology/planner.py', captured, '--mode', mode, '--tp', String(tp)]);
    await writeFile(planned, text);
    const plan = JSON.parse(text);
    const codeShapes = tp === natural.mesh.tp;
    const validated = JSON.parse(await run(name + '-validation', ['-B', 'examples/llm-topology/validate.py', captured,
      '--plan', planned, ...(codeShapes ? ['--code-shapes'] : [])]));
    assert.equal(validated.status, 'passed');
    if (codeShapes) { assert.equal(validated.code_shapes.status, 'passed'); shapeTraces += 1; }
    await writeFile(join(out, name + '-validation.json'), JSON.stringify(validated, null, 2) + '\n');
    let runtime = null;
    // The tiny reference decoder has two KV heads, so numerical checks stay at TP 1 and 2.
    // Four processes is the local CPU budget, shrunk when the plan has fewer ranks.
    const localBudget = 4;
    const groups = Math.floor(plan.rank_assignment.length / tp);
    const world = Math.min(localBudget - (localBudget % tp), groups * tp);
    if (tp <= 2 && world >= tp) {
      const stdout = await run(name + '-execution', ['-m', 'torch.distributed.run', '--standalone', '--nnodes=1',
        '--nproc-per-node=' + world, 'examples/llm-topology/run.py', mode, '--plan', planned, '--tp', String(tp)]);
      runtime = JSON.parse(stdout.slice(stdout.indexOf('{')));
      assert.equal(runtime.status, 'passed'); assert.equal(runtime.tp, tp); assert.equal(runtime.world_size, world);
      await writeFile(join(out, name + '-runtime.json'), JSON.stringify(runtime, null, 2) + '\n');
      numericalRuns += 1;
    }
    runs.push({ mode, tp, model_contract: validated.status, code_shapes: validated.code_shapes ?? null,
      numerical_reference: runtime?.verified ?? 'not run at this TP degree' });
  }
}
await writeFile(join(out, 'checkpoint.json'), JSON.stringify({ status: 'passed', runs,
  scope: 'Configured topology contracts, full-size unpartitioned decoder meta shapes at the capture-selected TP degree, small CPU TP=1/2 numerical execution',
  target_execution: 'not_performed', no_cluster_connection: true }, null, 2) + '\n');
console.log(`PASS: ${runs.length} configured plans, ${shapeTraces} full-size meta traces, ${numericalRuns} distributed CPU references`);
