import { parseArgs } from 'node:util';
import { resolve } from 'node:path';
import { mkdir, writeFile } from 'node:fs/promises';
import { captureDefinition } from '@memdev/core/capture';
const names=['executable','root','machine','scratch','owner','out'];
const {values}=parseArgs({options:Object.fromEntries(names.map(name=>[name,{type:'string'}]))});
for(const name of names)if(!values[name])throw new Error(`Missing --${name}`);
for(const name of names.filter(name=>name!=='owner'))values[name]=resolve(values[name]);
await mkdir(values.scratch,{recursive:true,mode:0o700});
let capture;
try { capture=await captureDefinition({...values,strategy:'rack',connections:true,includeComponents:true}); }
catch(error){await writeFile(values.out+'.failure.json',JSON.stringify({status:'failed',error:{code:error.code,message:error.message},partial:error.capture},null,2)+'\n');throw error;}
await writeFile(values.out,JSON.stringify(capture,null,2)+'\n');
console.log(JSON.stringify({status:'ok',out:values.out,devices:capture.details.length,relations:capture.connections.length,fingerprint:capture.snapshot.fingerprint}));
