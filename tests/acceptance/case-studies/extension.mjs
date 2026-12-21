import {execFile} from 'node:child_process';
import {readFile,realpath} from 'node:fs/promises';
import {join,resolve} from 'node:path';
import {promisify} from 'node:util';

// Installed-host tests need the dependency closure, not a source directory that
// only resolves dependencies through the checkout's ancestor node_modules.
export async function prepareCaseStudyExtension(root, output, supplied) {
  let product;
  if(supplied) product=resolve(supplied);
  else {
    const delivery=join(output,'extension-delivery');
    await promisify(execFile)(process.execPath,[join(root,'scripts/package_extension.mjs'),delivery],{cwd:root});
    product=join(delivery,'extension');
  }
  const canonical=await realpath(product);
  const manifest=JSON.parse(await readFile(join(canonical,'package.json'),'utf8'));
  try {
    await promisify(execFile)(process.execPath,['--input-type=module','-e',`
      import {realpathSync} from 'node:fs';
      import {fileURLToPath} from 'node:url';
      import {sep} from 'node:path';
      for(const name of process.argv.slice(1)) {
        const target=realpathSync(fileURLToPath(import.meta.resolve(name)));
        if(!target.startsWith(realpathSync(process.cwd())+sep)) throw new Error(name+' resolves outside package');
      }
    `,...Object.keys(manifest.dependencies??{})],{cwd:canonical});
  } catch(error) {
    throw new Error('Case-study editor requires a self-contained extension; package it with scripts/package_extension.mjs and set MEMDEV_EXTENSION_PATH to its extension directory. '+error.message,{cause:error});
  }
  return product;
}
