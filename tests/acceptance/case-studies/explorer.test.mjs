import assert from 'node:assert/strict';
import {execFile} from 'node:child_process';
import {readFile} from 'node:fs/promises';
import {promisify} from 'node:util';
import test from 'node:test';
import {comparePlacements} from '../../../docs/wiki/hpcg-explorer.js';

test('interactive exact costs and tie-breaking match the actual source controller',async()=>{
  const model=JSON.parse(await readFile(new URL('../../../docs/wiki/assets/numa-topology.json',import.meta.url),'utf8'));
  const shapes=[[64n,8n,8n],[8n,8n,64n],[1n,1n,1n],[65n,7n,9n],[10n**30n,8n,8n]];
  for(let i=1n;i<=40n;i++)shapes.push([i*17n,i%11n+1n,i%7n+1n]);
  const script=`
import json,sys
from pathlib import Path
sys.path.insert(0,str(Path('examples/hpcg-placement').resolve()))
from placement import optimize
capture=json.loads(Path('examples/case_studies/fixtures/numa.json').read_text())
results=[]
for shape in json.loads(sys.argv[1]):
 p=optimize(capture,[int(n) for n in shape])
 results.append({'before':str(p['baseline']['cross_socket_bytes']),'after':str(p['optimized']['cross_socket_bytes']),'selected':p['optimized']['socket_assignment']})
print(json.dumps(results))
`;
  const {stdout}=await promisify(execFile)('python3',['-B','-c',script,JSON.stringify(shapes.map(shape=>shape.map(String)))]);
  const expected=JSON.parse(stdout);
  for(let i=0;i<shapes.length;i++){
    const result=comparePlacements(model,shapes[i]);
    assert.equal(result.before.toString(),expected[i].before);
    assert.equal(result.after.toString(),expected[i].after);
    assert.deepEqual(result.selected,expected[i].selected);
    assert.equal(result.examined,70);
  }
});
