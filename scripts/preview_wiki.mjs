// Preview the standalone wiki with HTTP byte ranges for MP4 chapter seeking.
import {parseArgs} from 'node:util';
import {startWikiServer} from './wiki_browser.mjs';

const {values}=parseArgs({options:{port:{type:'string',default:'8000'},root:{type:'string',default:'docs/wiki'}}});
const {server,base}=await startWikiServer(values.root,Number(values.port));
console.log('CompuTwin wiki:',base);
console.log('Stop this local preview with Ctrl-C.');
const close=()=>{server.closeAllConnections();server.close();};
process.once('SIGINT',close);process.once('SIGTERM',close);
