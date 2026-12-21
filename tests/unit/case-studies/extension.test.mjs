import assert from 'node:assert/strict';
import {cp,mkdtemp,rm} from 'node:fs/promises';
import {execFile} from 'node:child_process';
import {promisify} from 'node:util';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import test from 'node:test';
import {prepareCaseStudyExtension} from '../../acceptance/case-studies/extension.mjs';

const root=fileURLToPath(new URL('../../../',import.meta.url));
test('default case-study extension carries runtime dependencies after isolated installation',async()=>{
  const output=await mkdtemp('/tmp/racktwin-case-study-package-');
  try {
    const product=await prepareCaseStudyExtension(root,output);
    const installed=join(output,'installed');await cp(product,installed,{recursive:true});
    const load=directory=>promisify(execFile)(process.execPath,['--input-type=module','-e',`
      import assert from 'node:assert/strict';
      import {realpathSync} from 'node:fs';
      import {fileURLToPath} from 'node:url';
      for(const name of ['@memdev/core','@memdev/contracts','@memdev/python-adapter']) {
        assert.ok(realpathSync(fileURLToPath(import.meta.resolve(name))).startsWith(realpathSync(process.cwd())+'/'));
        await import(name);
      }
    `],{cwd:directory});
    assert.equal(await prepareCaseStudyExtension(root,output,installed),installed);
    await load(installed);
    await rm(join(installed,'node_modules/@memdev/core'),{recursive:true});
    const broken=join(output,'broken');await cp(installed,broken,{recursive:true});
    await assert.rejects(prepareCaseStudyExtension(root,output,broken),/requires a self-contained extension/);
    await assert.rejects(load(broken),error=>error.stderr.includes('ERR_MODULE_NOT_FOUND'));
  } finally {await rm(output,{recursive:true,force:true});}
});

test('source-tree override fails early with the packaging prerequisite',async()=>{
  await assert.rejects(prepareCaseStudyExtension(root,'/tmp/unused-case-study-output',join(root,'packages/extension')),
    /requires a self-contained extension.*scripts\/package_extension.mjs/);
});
