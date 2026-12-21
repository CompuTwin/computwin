/** Read-only replay of runner output; no Life computation occurs in this viewer. */
const RECORDING_FORMAT = 'computwin.riscv-life-run.v1';

function admitRecordingStructure(value) {
  if(!Array.isArray(value.chips)||!value.chips.length||!Array.isArray(value.tiles)||!value.tiles.length) throw new Error('Missing recorded placement');
  const switchOwners=new Set();
  if(!Array.isArray(value.switches)) throw new Error('Missing recorded switches');
  for(const sw of value.switches){
    if(!['leaf','spine'].includes(sw.tier)||!['owner','row','hall','rack'].every(k=>typeof sw[k]==='string'&&sw[k].length>0)||switchOwners.has(sw.owner)) throw new Error('Invalid or duplicate recorded switch');
    switchOwners.add(sw.owner);
  }
  const initial=value.initial_grid, height=initial?.length, width=initial?.[0]?.length;
  const gridOK=g=>Array.isArray(g)&&g.length===height&&g.every(r=>Array.isArray(r)&&r.length===width&&r.every(c=>c===0||c===1));
  if(!height||!width||!gridOK(initial)||!Array.isArray(value.generations)||!value.generations.length) throw new Error('Missing or malformed grid recording');
  value.generations.forEach((g,i)=>{if(g.generation!==i+1||g.correctness!=='exact'||!gridOK(g.grid)) throw new Error('Recording lacks consecutive exact generation results');});
  const cells=new Uint8Array(width*height), identities=new Set();
  for(const t of value.tiles){
    const chip=value.chips[t.chip_index];
    if(!chip||!chip.cores?.some(c=>c.hart===t.hart)||identities.has(t.identity)||![t.x,t.y,t.width,t.height].every(Number.isInteger)||t.x<0||t.y<0||t.width<1||t.height<1||t.x+t.width>width||t.y+t.height>height) throw new Error('Invalid tile ownership');
    identities.add(t.identity);
    for(let y=t.y;y<t.y+t.height;y++)for(let x=t.x;x<t.x+t.width;x++){if(cells[y*width+x]++)throw new Error('Overlapping tile ownership');}
  }
  if(cells.some(c=>c!==1)) throw new Error('Incomplete tile ownership');
  return value;
}

export function admitRecording(value) {
  if(value?.format !== RECORDING_FORMAT) throw new Error(`unsupported recording format: found ${value?.format}, accepted ${RECORDING_FORMAT}`);
  return admitRecordingStructure(value);
}

if(typeof document!=='undefined') {
  const $=id=>document.getElementById(id), canvas=$('grid'), ctx=canvas.getContext('2d');
  let run, frame=0, selected=0, timer;
  function stop(){clearInterval(timer);timer=undefined;}
  function draw(){
    if(!run)return;
    const grid=frame?run.generations[frame-1].grid:run.initial_grid,w=grid[0].length,h=grid.length;
    const scale=Math.max(1,Math.floor(960/w));canvas.width=w*scale;canvas.height=h*scale;
    ctx.fillStyle='#eaf2f7';ctx.fillRect(0,0,canvas.width,canvas.height);
    for(let y=0;y<h;y++)for(let x=0;x<w;x++)if(grid[y][x]){ctx.fillStyle='#136ab0';ctx.fillRect(x*scale,y*scale,scale,scale);}
    if($('borders').checked){ctx.strokeStyle='#6a9aaf';ctx.lineWidth=.6;for(const t of run.tiles)ctx.strokeRect(t.x*scale,t.y*scale,t.width*scale,t.height*scale);}
    const tile=run.tiles[selected],chip=run.chips[tile.chip_index],core=chip.cores.find(c=>c.hart===tile.hart);
    ctx.strokeStyle='#a74a13';ctx.lineWidth=3;ctx.strokeRect(tile.x*scale+1,tile.y*scale+1,tile.width*scale-2,tile.height*scale-2);
    $('generation').value=frame;$('scrub').value=frame;$('tile').value=selected;
    $('status').textContent=frame?`Generation ${frame}: runner reports exact equality with the independent oracle`:'Initial grid; no generation computed yet';
    $('ownership').replaceChildren();
    for(const [name,value] of Object.entries({Core:core.component,Hart:tile.hart,Chip:chip.component,Board:chip.board,Computer:chip.owner,Tray:chip.tray,Rack:chip.rack,...(chip.row?{Row:chip.row}:{}),...(chip.hall?{Hall:chip.hall}:{}),Datacenter:chip.datacenter,Cells:`${tile.width} × ${tile.height} at (${tile.x}, ${tile.y})`})){
      const dt=document.createElement('dt'),dd=document.createElement('dd');dt.textContent=name;dd.textContent=value;$('ownership').append(dt,dd);
    }
    const paths=frame?run.generations[frame-1].routes:[];
    $('routes').textContent=paths.filter(path=>path.some(p=>JSON.stringify(p)===JSON.stringify(chip.ingress_port))).map(path=>path.map(p=>{const sw=run.switches.find(sw=>sw.owner===p[1]);return `${sw?`${sw.tier.toUpperCase()} · ${sw.row} · `:''}${p.join(' / ')}`;}).join('\n  → ')).join('\n\n')||'No transferred generation selected.';
    $('step').disabled=frame===run.generations.length;
  }
  function step(){if(run&&frame<run.generations.length){frame++;draw();}else stop();}
  $('file').addEventListener('change',async event=>{
    stop();$('error').textContent='';
    try {
      const candidate=admitRecording(JSON.parse(await event.target.files[0].text()));run=candidate;frame=0;selected=0;
      $('tile').replaceChildren(...run.tiles.map((t,i)=>{const o=document.createElement('option');o.value=i;o.textContent=`Chip ${t.chip_index+1}, hart ${t.hart}`;return o;}));
      for(const id of ['reset','step','play','stop','scrub','tile'])$(id).disabled=false;
      $('scrub').max=run.generations.length;
      $('summary').textContent=`${new Set(run.chips.map(c=>c.row).filter(Boolean)).size||'No modeled'} compute rows · ${run.chips.length} chips · ${run.tiles.length} core tiles · ${run.initial_grid[0].length} × ${run.initial_grid.length} cells · toroidal boundary`;
      $('identity').textContent=JSON.stringify({source:run.source,snapshot:run.snapshot,backend:run.backend_version,profile:run.execution_profile_sha256},null,2);draw();
    } catch(error){$('error').textContent=error.message;}
  });
  $('reset').onclick=()=>{stop();frame=0;draw();};$('step').onclick=()=>{stop();step();};
  $('play').onclick=()=>{stop();if(run&&frame===run.generations.length)frame=0;draw();timer=setInterval(step,500);};$('stop').onclick=stop;
  $('scrub').oninput=()=>{stop();frame=Number($('scrub').value);draw();};$('tile').onchange=()=>{selected=Number($('tile').value);draw();};$('borders').onchange=draw;
  canvas.onclick=event=>{if(!run)return;const rect=canvas.getBoundingClientRect(),x=(event.clientX-rect.left)/rect.width*run.initial_grid[0].length,y=(event.clientY-rect.top)/rect.height*run.initial_grid.length;const index=run.tiles.findIndex(t=>x>=t.x&&x<t.x+t.width&&y>=t.y&&y<t.y+t.height);if(index>=0){selected=index;draw();}};
}
