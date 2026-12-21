// Capture model facts through the CLI target session.
import { parseArgs } from 'node:util';
import { resolve, join } from 'node:path';
import { mkdir, writeFile } from 'node:fs/promises';
import { captureDefinition, numaFacts } from '@memdev/core/capture';

const { values } = parseArgs({ options: {
  bundle: { type: 'string' }, machine: { type: 'string' }, root: { type: 'string' },
  owner: { type: 'string' }, scratch: { type: 'string' }, out: { type: 'string' },
  kind: { type: 'string', default: 'numa' }, 'numa-facts': { type: 'boolean', default: false },
  'include-components': { type: 'boolean', default: false },
}});
for (const name of ['bundle','machine','root','owner','out']) {
  if (!values[name]) throw new Error(`Missing --${name}`);
}
if (!['numa','rack','nvl','device'].includes(values.kind)) throw new Error('--kind must be numa, rack, nvl or device');
if (values['numa-facts'] && values.kind !== 'numa') throw new Error('--numa-facts needs --kind numa');
if (values['include-components'] && values.kind === 'numa') throw new Error('--include-components needs --kind rack, nvl or device');
const bundle=resolve(values.bundle), out=resolve(values.out);

const scratch = values.scratch && resolve(values.scratch);
if (scratch) await mkdir(scratch, {recursive:true, mode:0o700});
let capture;
try {
  capture=await captureDefinition({executable:join(bundle,'bin/computwin'),
    root:resolve(values.root),machine:resolve(values.machine),owner:values.owner,scratch,
    strategy:values.kind==='nvl'?'rack':values.kind,connections:['nvl','device'].includes(values.kind),includeComponents:values['include-components']});
  await writeFile(out+'.capture.json',JSON.stringify(capture,null,2)+'\n');
  await writeFile(out,JSON.stringify(values['numa-facts']?numaFacts(capture):capture,null,2)+'\n');
  console.log(JSON.stringify({status:'ok',out,transcript:out+'.capture.json',scope:capture.scope}));
} catch(error) {
  try {
    await writeFile(out+'.failure.json',JSON.stringify({status:'failed',error:{code:error.code,message:error.message},partial:error.capture??capture},null,2)+'\n');
  } catch (receiptError) {
    console.error(`Could not write failure receipt: ${receiptError.message}`);
  }
  throw error;
}
