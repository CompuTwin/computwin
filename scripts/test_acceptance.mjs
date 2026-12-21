// Explicit milestone entry point for actual editor workflows.
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';
const [suite, ...extra] = process.argv.slice(2);
if (!['workspace', 'llm-topology', 'python-intent'].includes(suite) || extra.length) throw new Error('Choose acceptance suite: workspace, llm-topology or python-intent');
const runner = fileURLToPath(new URL(`../tests/acceptance/${suite}/run.mjs`, import.meta.url));
const child = spawn(process.execPath, [runner], { stdio: 'inherit', env: { ...process.env, MEMDEV_M2_UI_PROBE: '1' } });
const code = await new Promise((done, reject) => { child.once('error', reject); child.once('close', done); });
process.exit(code ?? 1);
