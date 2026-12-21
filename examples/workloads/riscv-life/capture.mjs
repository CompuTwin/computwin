/** Capture hardware properties through the CLI target session. */
import { captureDefinition } from '../../../packages/core/capture.mjs';
import { mkdir, mkdtemp, realpath, rm } from 'node:fs/promises';
import { writeCapture } from './capture_writer.mjs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { parseArgs } from 'node:util';

const { values } = parseArgs({ options: {
  executable: {type:'string'}, root: {type:'string'},
  machine: {type:'string'}, owner: {type:'string'}, output: {type:'string'},
  'scratch-root': {type:'string'},
} });
for (const key of ['executable','root','machine','owner','output']) {
  if (!values[key]) throw new Error(`--${key} is required`);
}
const scratch = values['scratch-root']
  ? resolve(values['scratch-root'])
  : await mkdtemp(join(tmpdir(), 'computwin-life-'));
// Claim a fresh directory before entering cleanup: an existing caller-owned
// directory must never be removed, even when startup fails.
if (values['scratch-root']) await mkdir(scratch, {mode:0o700});
try {
  const capture = await captureDefinition({ ...values,
    executable: await realpath(values.executable),
    root: await realpath(values.root), machine: await realpath(values.machine),
    scratch: await realpath(scratch), strategy:'rack', includeComponents:true, connections:true,
    includeInternalPorts:true,
  });
  // Successful paging and release are enforced by captureDefinition. Retain
  // compact call receipts rather than duplicating every full detail response.
  capture.calls = capture.calls.map(({tool, request, response}) => ({tool,
    status: response?.status, snapshot: response?.snapshot ?? request.snapshot}));
  await writeCapture(values.output, capture);
  console.log(JSON.stringify({output:values.output, devices:capture.details.length,
    components:capture.components.length, connections:capture.connections.length}));
} finally {
  await rm(scratch, {recursive:true, force:true});
}
