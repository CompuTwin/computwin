import {mkdir,copyFile,readdir} from 'node:fs/promises';
const source=new URL('../packages/extension/viewer-src/',import.meta.url);
const output=new URL('../packages/extension/build/viewer/',import.meta.url);
await mkdir(output,{recursive:true});
for(const name of await readdir(source))await copyFile(new URL(name,source),new URL(name,output));
