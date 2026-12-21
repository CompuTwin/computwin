#!/usr/bin/env python3
"""Serial source-hidden CLI/SDK hall qualification; never substitutes smaller profiles."""
import argparse
import _thread
from dataclasses import replace
import gc
import hashlib
import json
import os
from pathlib import Path
import platform
import random
import shutil
import signal
import subprocess
import sys
import threading
import time

import check
from discovery import validate_capture_receipts

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
require = check.require


def verify_hidden(proof, models):
    check.require_source_hidden_format(proof)
    require(proof.get('root_absent') is True and not Path(proof['owned_authoring_root']).exists(),
            'authoring root is still present')
    paths = proof.get('input_paths_absent', {})
    require(len(paths) >= 9 and all(value is True and not Path(path).exists() for path,value in paths.items()),
            'all nine authoring inputs must be physically absent')
    recorded = {entry['sha256'] for entry in proof.get('models', [])}
    require({'sha256:' + check.sha(path) for path in models} <= recorded,
            'source-hidden proof names different model bytes')
    require(len({check.sha(path) for path in models}) == 3, 'full, changed and actual cut models must differ')


def _without_evidence(value):
    if isinstance(value,dict):
        return {k:_without_evidence(v) for k,v in value.items() if k not in ('evidence','evidence_index','source_refs')}
    if isinstance(value,list): return [_without_evidence(v) for v in value]
    return value


def _cable_rows(capture):
    endpoint=lambda ref: ('fabric',ref['device_path'],'ports',ref['path'])
    cables={}
    for row in capture['connections']:
        if row['kind'] not in ('fabric_link','physical_cable'): continue
        key=row['kind'],row['id']
        if key in cables:
            require(cables[key]==row,'contradictory duplicate physical or logical cable ID')
            continue
        cables[key]=row
    for kind,cid in cables:
        if kind!='fabric_link': continue
        logical=cables[kind,cid]; physical=cables.get(('physical_cable',cid))
        require(physical is not None and {endpoint(logical['from']),endpoint(logical['to'])}==
                {endpoint(physical['connector_a']['port']),endpoint(physical['connector_b']['port'])},
                'physical and logical cable ID pair differs within capture')
    require(sum(k=='fabric_link' for k,_ in cables)*2==len(cables),'unpaired physical cable')
    return cables


def semantic_identity(row, cable_ids=False):
    value=_without_evidence(row)
    if cable_ids and row['kind'] in ('fabric_link','physical_cable'):
        cable_id = value.pop('id')
        if row['kind'] == 'fabric_link' and 'segment_cable_ids' in value:
            value['segment_cable_ids'] = [({'own_cable': True} if item == cable_id else item)
                                          for item in value['segment_cable_ids']]
        if row['kind'] == 'physical_cable':
            for side, suffix in (('connector_a', '/a'), ('connector_b', '/b')):
                connector = value.get(side, {})
                if connector.get('id') == cable_id + suffix:
                    connector['id'] = {'own_connector': suffix}
    return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(',',':')).encode()).digest()


def _detail_identity(row):
    value = _without_evidence(row)
    counts = value.get('related_counts')
    if isinstance(counts, dict): counts.pop('relations', None)
    return hashlib.sha256(json.dumps(value,sort_keys=True,separators=(',',':')).encode()).digest()


def _relation_counts(details):
    counts = {}
    for row in details:
        entity = row.get('entity', {})
        related = row.get('related_counts', {})
        if 'relations' not in related: continue
        owner = entity.get('path')
        count = related['relations']
        require(entity.get('kind') == 'device' and isinstance(owner, str) and owner not in counts
                and type(count) is int and count >= 0, 'invalid device relation counts')
        counts[owner] = count
    return counts


def summarize_baseline(capture):
    # Keep hashes of every fact, plus only the small physical cable inventory.
    # Do not retain a second multi-gigabyte component capture between cases.
    _cable_rows(capture)
    return {'source':capture['source'],
            'semantic':{name:{(_detail_identity(r) if name=='details' else semantic_identity(r,name=='connections'))
                               for r in capture.get(name,[])}
                        for name in ('details','components','connections')},
            'relation_counts':_relation_counts(capture.get('details',[])),
            'connections':[_without_evidence(r) for r in capture['connections']
                           if r['kind'] in ('fabric_link','physical_cable')]}


def derive_cut(before, after):
    """Exact semantic delta, allowing recorded source-generated cable ID renames."""
    require(before['source']['sha256'] != after['source']['sha256'], 'cut model identity did not change')
    compact=before if 'semantic' in before else summarize_baseline(before)
    for collection in ('details','components'):
        require(compact['semantic'][collection]=={(_detail_identity(r) if collection=='details' else semantic_identity(r))
                                                 for r in after.get(collection,[])},
                'cut changed specifications, components or physical ownership')
    old_cables={semantic_identity(r,True):r for r in before['connections'] if r['kind'] in ('fabric_link','physical_cable')}
    new_keys={semantic_identity(r,True) for r in after['connections']}
    old_keys=compact['semantic']['connections']
    require(not new_keys-old_keys,'cut capture added or changed transport relations')
    removed_keys=old_keys-new_keys
    require(len(removed_keys)==2 and removed_keys<=old_cables.keys(),
            'cut must remove exactly one physical and logical cable pair')
    removed=[old_cables[k] for k in removed_keys]
    require({r['kind'] for r in removed}=={'fabric_link','physical_cable'},
            'cut must remove exactly one physical and logical cable pair')
    _cable_rows(before); _cable_rows(after)
    logical=next(r for r in removed if r['kind']=='fabric_link')
    physical=next(r for r in removed if r['kind']=='physical_cable')
    require(logical['id']==physical['id'],'removed physical and logical cable IDs differ')
    counts = compact['relation_counts'].copy()
    if counts:
        for owner in (logical['from']['device_path'], logical['to']['device_path']):
            require(owner in counts and counts[owner] >= 2, 'missing cut endpoint relation count')
            counts[owner] -= 2
    require(counts == _relation_counts(after.get('details',[])), 'cut changed unrelated relation counts')
    endpoint=lambda ref: ('fabric',ref['device_path'],'ports',ref['path'])
    return [[endpoint(logical['from']),endpoint(logical['to'])]]


def cable_renames(before,after):
    def rows(capture):
        return {tuple(sorted((json.dumps(r['from'],sort_keys=True),json.dumps(r['to'],sort_keys=True)))):r['id']
                for r in capture['connections'] if r['kind']=='fabric_link'}
    old,new=rows(before),rows(after)
    return [{'before':old[pair],'after':new[pair],'endpoints':[json.loads(p) for p in pair]}
            for pair in sorted(old.keys()&new.keys()) if old[pair]!=new[pair]]


def halo_requirements(inventory, tiles, width, height):
    """Independent rectangular ownership calculation; no execution/transport helper."""
    owners = {}
    for tile in tiles:
        for y in range(tile.y,tile.y+tile.height):
            for x in range(tile.x,tile.x+tile.width):
                require((x,y) not in owners, 'overlapping qualification tiles')
                owners[x,y] = inventory.chips[tile.chip_index]
    require(len(owners)==width*height, 'incomplete qualification tiles')
    pairs=set(); row_count=0
    for tile in tiles:
        destination=inventory.chips[tile.chip_index]
        for y in range(tile.y-1,tile.y+tile.height+1):
            for x in range(tile.x-1,tile.x+tile.width+1):
                source=owners[x%width,y%height]
                pairs.add((source.ingress_port,destination.ingress_port))
                row_count += source.row != destination.row
    return pairs,row_count


def validate_hall_routes(record, inventory, tiles, width, height):
    """Check edges and tier sequences independently of production RoutePlanner."""
    pairs,count=halo_requirements(inventory,tiles,width,height)
    require(count>0 and record['cross_boundary_cells']['row']==count, 'wrong row-crossing halo count')
    edges={frozenset((e.a,e.b)) for e in inventory.edges}
    switches={s.owner:s.tier for s in inventory.switches}
    anchors={c.ingress_port:c for c in inventory.chips}
    board_leaves={}
    for edge in inventory.edges:
        for a,b in ((edge.a,edge.b),(edge.b,edge.a)):
            if a[0]=='fabric' and b[0]=='fabric' and switches.get(b[1])=='leaf' and a[1] not in switches:
                require(a[1] not in board_leaves or board_leaves[a[1]]==b[1], 'ambiguous board leaf')
                board_leaves[a[1]]=b[1]
    actual=set(); used=set()
    for raw in record['routes']:
        route=tuple(map(tuple,raw))
        require(route and all(frozenset((a,b)) in edges for a,b in zip(route,route[1:])), 'route uses an absent edge')
        require(route[0] in anchors and route[-1] in anchors, 'route lacks admitted chip anchors')
        actual.add((route[0],route[-1]))
        source,destination=anchors[route[0]],anchors[route[-1]]
        owners=[]
        for port in route:
            owner=port[1]
            require(owner in switches or owner in (source.owner,destination.owner), 'foreign compute transit bypass')
            if owner in switches and (not owners or owners[-1]!=owner): owners.append(owner)
        if source.owner==destination.owner:
            require(not owners,'same-board route traverses switches')
        else:
            first,last=board_leaves[source.owner],board_leaves[destination.owner]
            expected=['leaf'] if first==last else ['leaf','spine','leaf']
            require([switches[o] for o in owners]==expected and owners[0]==first and owners[-1]==last,
                    'route violates independent leaf/spine tier sequence')
        used.update(o for o in owners if switches[o]=='spine')
    require(actual==pairs,'recorded routes do not cover required halo endpoint pairs')
    return used


def artifact_bytes(root):
    total=0
    for base, directories, files in os.walk(root,followlinks=False):
        for name in directories+files:
            path=Path(base)/name
            require(not path.is_symlink(),'artifact tree contains a symlink')
        for name in files:
            try: total+=(Path(base)/name).stat().st_size
            except FileNotFoundError: pass  # Owned scratch may disappear between samples.
    return total


def process_tree_rss():
    """Portable ps snapshot; sum resident KiB of this qualifier and its descendants."""
    rows=subprocess.check_output(['ps','-axo','pid=,ppid=,rss='],text=True)
    processes={int(p):(int(parent),int(rss)*1024) for p,parent,rss in (line.split() for line in rows.splitlines())}
    selected={os.getpid()}
    while True:
        added={p for p,(parent,_) in processes.items() if parent in selected}-selected
        if not added: break
        selected.update(added)
    return sum(processes[p][1] for p in selected if p in processes)


class Budget:
    """Sampled enforcement, explicitly not an exact OS high-water measurement."""
    def __init__(self, root, rss_bytes=None, bytes_limit=None):
        self.root=root; self.rss_limit=rss_bytes; self.bytes_limit=bytes_limit
        self.samples=0; self.max_rss=0; self.max_bytes=0; self.failure=None
        self.stop=threading.Event(); self.thread=None; self.started=time.monotonic()
        self.groups=set(); self.lock=threading.Lock()
    def sample(self):
        rss=process_tree_rss(); size=artifact_bytes(self.root)
        self.samples+=1; self.max_rss=max(self.max_rss,rss); self.max_bytes=max(self.max_bytes,size)
        if ((self.rss_limit is not None and rss>self.rss_limit) or
            (self.bytes_limit is not None and size>self.bytes_limit)):
            self.failure=f'qualification resource bound exceeded: rss={rss} artifacts={size}'
            with self.lock:
                for pid in self.groups:
                    try: os.killpg(pid,signal.SIGKILL)
                    except ProcessLookupError: pass
        self.check()
    def check(self):
        if self.failure: raise ValueError(self.failure)
    def watch(self):
        while not self.stop.wait(.5):
            try: self.sample()
            except Exception as error:
                self.failure=str(error)
                with self.lock:
                    for pid in self.groups:
                        try: os.killpg(pid,signal.SIGKILL)
                        except ProcessLookupError: pass
                _thread.interrupt_main()
                return
    def __enter__(self):
        self.sample(); self.thread=threading.Thread(target=self.watch,daemon=True); self.thread.start(); return self
    def __exit__(self,*unused):
        self.stop.set(); self.thread.join(); self.sample()
    def receipt(self):
        return {'measurement':'sampled process-tree RSS and recursively summed regular-file bytes; not exact peak',
                'sampling_interval_seconds':.5,'samples':self.samples,'max_sampled_rss_bytes':self.max_rss,
                'max_sampled_artifact_bytes':self.max_bytes,'rss_bound_bytes':self.rss_limit,
                'artifact_bound_bytes':self.bytes_limit,'elapsed_seconds':time.monotonic()-self.started,
                'failure':self.failure}


def invoke(command, log, env, receipts, budget, pins, timeout, *, expected_reason=None):
    check.verify_artifacts(pins); budget.sample(); start=time.monotonic()
    with log.open('w') as stream:
        process=subprocess.Popen(list(map(str,command)),stdout=stream,stderr=subprocess.STDOUT,env=env,start_new_session=True)
        with budget.lock: budget.groups.add(process.pid)
        timed_out=False
        try:
            process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            timed_out=True
        finally:
            # Always reap descendants, including a detached leader's surviving group.
            try: os.killpg(process.pid,signal.SIGKILL)
            except ProcessLookupError: pass
            process.wait()
            with budget.lock: budget.groups.discard(process.pid)
            receipts.append({'command':list(map(str,command)),'exit_code':process.returncode,
                             'timed_out':timed_out,'elapsed_seconds':time.monotonic()-start,'log':str(log)})
    budget.sample(); check.verify_artifacts(pins)
    require(not timed_out,f'qualification timeout: {log}')
    if expected_reason:
        require(process.returncode!=0 and expected_reason in log.read_text(),f'negative control failed for unrelated reason: {log}')
    else: require(process.returncode==0,f'qualification command failed: {log}')


def grids(inventory,width,height):
    from placement import plan
    tiles=plan(inventory,width,height)
    require(len(tiles)==128*len(inventory.chips) and max(t.width*t.height for t in tiles)<=16,
            'qualification must use every core with at most 16 cells per core')
    require(len({t.width for t in tiles})>1 or len({t.height for t in tiles})>1,'qualification requires uneven tiles')
    glider=[[0]*width for _ in range(height)]
    points={(t.x-1,t.y-1) for t in tiles if t.hart==0}|{(width-2,height-2)}
    for x,y in points:
        for dx,dy in ((1,0),(2,1),(0,2),(1,2),(2,2)): glider[(y+dy)%height][(x+dx)%width]=1
    rng=random.Random(507)
    return tiles,[('gliders',glider),('seed-507',[[int(rng.random()<.3) for _ in range(width)] for _ in range(height)])]


def negative_controls(capture,inventory,firmware,grid,directory):
    """Controls are diagnostics; only fresh baseline/cut executions prove rerouting."""
    from discovery import discover_capture
    from firmware_images import load_images
    failures=check.fault_controls(inventory,firmware,grid,directory)
    for key,reason in [('corner','incomplete halo generation'),('stale','stale halo delivery'),('core_mapping','did not complete generation')]:
        require(reason in failures[key],f'{key} control failed for unrelated reason: {failures[key]}')
    broken=json.loads(json.dumps(capture))
    tiers={s.owner:s.tier for s in inventory.switches}
    def uplink(row):
        if row['kind']=='fabric_link': refs=[row['from'],row['to']]
        elif row['kind']=='physical_cable': refs=[row['connector_a']['port'],row['connector_b']['port']]
        else: return False
        return {tiers.get(r['device_path']) for r in refs}=={'leaf','spine'}
    broken['connections']=[r for r in broken['connections'] if not uplink(r)]
    try: discover_capture(broken)
    except ValueError as error:
        require('incomplete leaf-spine incidence' in str(error),'disconnected control failed for unrelated reason')
        failures['disconnected_uplinks']=str(error)
    else: raise ValueError('disconnected uplinks control escaped')
    bad=directory/'stale-firmware'; shutil.copytree(firmware,bad)
    image=bad/'core-000.bin'; blob=bytearray(image.read_bytes()); blob[0]^=1; image.write_bytes(blob)
    try: load_images(bad)
    except ValueError as error:
        require('hash' in str(error) or 'digest' in str(error),'stale firmware control failed for unrelated reason')
        failures['stale_firmware']=str(error)
    else: raise ValueError('stale firmware control escaped')
    return failures


def control_execution_inputs():
    """Resolve the negative-control toolchain now, before any long capture."""
    from build_firmware import _tool
    rust_lld=Path.home()/'.rustup/toolchains/stable-aarch64-apple-darwin/lib/rustlib/aarch64-apple-darwin/bin/rust-lld'
    selected={
        'COMPUTWIN_RISCV_CLANG':_tool('COMPUTWIN_RISCV_CLANG','clang',['/opt/homebrew/opt/llvm/bin/clang']),
        'COMPUTWIN_RISCV_LD':_tool('COMPUTWIN_RISCV_LD','ld.lld',[rust_lld]),
        'COMPUTWIN_RISCV_OBJCOPY':_tool('COMPUTWIN_RISCV_OBJCOPY','llvm-objcopy',['/opt/homebrew/opt/llvm/bin/llvm-objcopy'])}
    # Tool drivers such as ld.lld select their mode from argv[0]. Resolve the
    # parent directory, but retain the selected executable's final name.
    forced={key:str(Path(path).parent.resolve()/Path(path).name) for key,path in selected.items()}
    sources={'python_executable':Path(sys.executable).resolve(),
             **{'control_source/'+name:HERE/'firmware'/name for name in ('life.c','start.S','link.ld')},
             **{'toolchain/'+key:Path(path) for key,path in forced.items()}}
    return sources,forced


def capture_environment(output, inherited):
    """Place child temporary artifacts on the caller-selected output volume."""
    scratch = Path(output) / 'native-scratch'
    scratch.mkdir(mode=0o700, exist_ok=False)
    env = dict(inherited)
    env['TMPDIR'] = str(scratch.resolve())
    return env


def qualify(args):
    from discovery import discover_capture
    from firmware_images import load_images
    out=args.output.resolve(); out.mkdir(parents=True,exist_ok=False)
    hidden=json.loads(args.source_hidden_proof.read_text())
    requested=[args.full_model,args.changed_model,args.cut_model]
    check.require_source_hidden_format(hidden)
    sealed=[check.sealed_model_paths(path) for path in requested]
    models=[model for model,_ in sealed]
    verify_hidden(hidden,models)
    model_bytes={label:path.stat().st_size for label,path in zip(('full','changed','cut'),models)}
    print(json.dumps({'model_bytes':model_bytes}),flush=True)
    sources={p.name:p for p in HERE.iterdir()
             if p.is_file() and p.suffix in ('.py','.json','.js','.mjs','.cjs')}
    # Pin the actual CLI and the complete Python SDK used for capture.
    sdk = ROOT/'python/computwin_topology/src'
    require(sdk.is_dir(), f'missing Python SDK: {sdk}')
    for path in sdk.rglob('*.py'):
        sources['python_sdk/'+str(path.relative_to(sdk))] = path
    sources.update({'computwin': args.computwin, 'source_hidden_proof': args.source_hidden_proof})
    for label,(path,seal) in zip(('full','changed','cut'),sealed):
        sources[label+'_model']=path; sources[label+'_trust']=seal
    for path in args.firmware.rglob('*'):
        if path.is_file(): sources['firmware/'+str(path.relative_to(args.firmware))]=path
    control_sources,tool_env=control_execution_inputs(); sources.update(control_sources)
    pins=check.pin_artifacts(sources)
    # Verify the paths actually invoked, including any executable symlink, on
    # every command. Pinning only its resolved target misses retargeting.
    for key,path in tool_env.items():
        pins['toolchain/'+key]['path']=path
    python=Path(pins['python_executable']['path'])
    env=capture_environment(out, dict(os.environ,**tool_env,COMPUTWIN_YOSYS='/nonexistent/hidden-yosys',COMPUTWIN_TCLSH='/nonexistent/hidden-tclsh'))
    env['PYTHONPATH'] = str(sdk) + (os.pathsep + env['PYTHONPATH'] if env.get('PYTHONPATH') else '')
    budget=Budget(out, None if args.rss_gib is None else int(args.rss_gib*1024**3),
                  None if args.artifact_gib is None else int(args.artifact_gib*1024**3))
    receipts=[]; summaries={}; controls={}; spine_use=set(); baseline=None
    baseline_edges=set(); baseline_spines={}; changed_spine_pairs=set()
    evidence={'format':'computwin.riscv-hall-qualification.v1','result':'incomplete',
              'scope':'functional RV32I firmware and programmable host transport; no physical execution or timing claim',
              'authority':'diagnostic capture policy retained verbatim; sealing proves integrity, not checked source authority',
              'platform':platform.platform(),'python':sys.version,'timeout_seconds_per_case':args.timeout,'control_tool_environment':tool_env,
              'source_hidden_build_proof':hidden,'model_bytes':model_bytes,'artifacts_pinned_before_execution':pins,'commands':receipts,
              'cases':summaries,'fault_controls':controls}
    try:
        with budget:
            isolated=check.stage_runtime(out/'runtime')
            firmware=out/'firmware'; shutil.copytree(args.firmware,firmware)
            hashes=[__import__('hashlib').sha256(blob).hexdigest() for blob in load_images(firmware)]
            staged_pins=check.pin_artifacts({str(p.relative_to(out)):p for p in (out/'runtime').rglob('*') if p.is_file()})
            staged_pins.update(check.pin_artifacts({str(p.relative_to(out)):p for p in firmware.rglob('*') if p.is_file()}))
            pins.update(staged_pins)
            def command(argv,log,expected_reason=None):
                invoke(argv,log,env,receipts,budget,pins,args.timeout,expected_reason=expected_reason)
            def capture_model(source,directory,expected_reason=None):
                model=check.stage_model(source,directory/'model')
                capture_path=directory/'capture.json'
                command([python, HERE/'cli_capture.py', '--model', model, '--output', capture_path,
                         '--computwin', args.computwin.resolve()], directory/'capture.log', expected_reason)
                if expected_reason:
                    require(not capture_path.exists(), 'rejected model published a capture')
                    return None
                capture=json.loads(capture_path.read_text())
                validate_capture_receipts(capture)
                require(capture['source']['uri']==model.as_uri() and capture['source']['sha256']=='sha256:'+check.sha(model),
                        'capture did not resolve exact staged model bytes')
                return capture
            for label,source,expected,width,height in [('full',models[0],256,513,257),
                                                       ('changed',models[1],192,385,257),
                                                       ('cut',models[2],256,513,257)]:
                directory=out/label; capture=capture_model(source,directory)
                cuts=derive_cut(baseline,capture) if label=='cut' else []
                if cuts:
                    evidence['surviving_cable_id_renames']=cable_renames(baseline,capture)
                    require(frozenset(map(tuple,cuts[0])) in baseline_edges,'actual cut did not remove a baseline-executed edge')
                inventory=discover_capture(capture,declared_cuts=cuts)
                require(len(inventory.chips)==expected,'qualification profile chip population differs')
                rows={c.row for c in inventory.chips}; leaves=[s for s in inventory.switches if s.tier=='leaf']; spines=[s for s in inventory.switches if s.tier=='spine']
                require(len(rows)==(3 if label=='changed' else 4) and len(leaves)==2*len(rows) and len(spines)==2,
                        'qualification row/leaf/spine population differs')
                require(len({c.rack for c in inventory.chips})==8*len(rows) and len({c.tray for c in inventory.chips})==16*len(rows)
                        and len({(c.owner,c.board) for c in inventory.chips})==32*len(rows),'qualification rack/tray/board population differs')
                cut_path=directory/'declared-cuts.json'; cut_path.write_text(json.dumps(cuts))
                tiles,patterns=grids(inventory,width,height)
                for pattern,grid in patterns:
                    grid_path=directory/(pattern+'-grid.json'); grid_path.write_text(json.dumps(grid))
                    result_path=directory/(pattern+'-result.json')
                    argv=[python,isolated/'run.py','--capture',directory/'capture.json','--firmware',firmware,
                          '--grid',grid_path,'--generations','3','--declared-cuts',cut_path,'--output',result_path]
                    command(argv,directory/(pattern+'.log'))
                    result=json.loads(result_path.read_text())
                    summary=check.validate_result(result,inventory,capture,hashes,expected,3,grid,declared_cuts=cuts)
                    used=set()
                    for record in result['generations']:
                        used.update(validate_hall_routes(record,inventory,tiles,width,height))
                        tiers={s.owner:s.tier for s in inventory.switches}
                        for raw in record['routes']:
                            route=tuple(map(tuple,raw)); pair=(route[0],route[-1])
                            selected=frozenset(p[1] for p in route if tiers.get(p[1])=='spine')
                            if label=='full':
                                baseline_edges.update(frozenset((a,b)) for a,b in zip(route,route[1:]))
                                baseline_spines[pair]=selected
                            if label=='cut' and baseline_spines.get(pair)!=selected:
                                require(pair in baseline_spines,'cut execution introduced an unexpected endpoint pair')
                                changed_spine_pairs.add(pair)
                    require(used,'qualification executed no spine routes'); spine_use.update(used)
                    summary.update({'used_spines':sorted(used),'declared_cuts':cuts,'result_sha256':check.sha(result_path),
                                    'profile':'3,2,2,2,2,2' if label=='changed' else '4,2,2,2,2,2'})
                    summaries[label+'/'+pattern]=summary
                    if label=='changed' and pattern=='gliders':
                        replay=directory/'replay.json'; command([*argv[:-1],replay],directory/'replay.log')
                        require(json.loads(replay.read_text())==result,'deterministic replay differs')
                        # Run controls under the same subprocess timeout and tree budgets.
                        control_out=directory/'controls.json'
                        command([python,isolated/'check_hall.py','controls','--capture',directory/'capture.json',
                                 '--firmware',firmware,'--grid',grid_path,'--output',control_out],directory/'controls.log')
                        controls.update(json.loads(control_out.read_text()))
                    del result
                if label=='full':
                    baseline=summarize_baseline(capture)
                del inventory,capture,tiles,patterns; gc.collect()
            require(len(spine_use)==2 and changed_spine_pairs,'actual baseline/cut executions did not exercise both spines with rerouting')
            evidence['rerouted_endpoint_pairs']=len(changed_spine_pairs)
            # Model corruption is tested by the real CLI loader, never capture mutation.
            stale=check.stage_stale_model(models[1],models[0],out/'stale-model')
            # Stage already-tampered bytes with the original trust companion.
            capture_model(stale,out/'stale-model-control',args.stale_model_reason)
            controls['stale_model']=args.stale_model_reason
            mutant=out/'wrong-rule-source'; mutant.mkdir(); shutil.copyfile(HERE/'build_firmware.py',mutant/'build_firmware.py')
            shutil.copytree(HERE/'firmware',mutant/'firmware'); kernel=mutant/'firmware/life.c'; text=kernel.read_text()
            require('sum == 3u' in text,'wrong-rule control kernel anchor changed'); kernel.write_text(text.replace('sum == 3u','sum == 4u'))
            pins.update(check.pin_artifacts({str(p.relative_to(out)):p for p in mutant.rglob('*') if p.is_file()}))
            command([python,mutant/'build_firmware.py','--output',out/'wrong-rule-firmware'],out/'wrong-rule-build.log')
            pins.update(check.pin_artifacts({str(p.relative_to(out)):p for p in (out/'wrong-rule-firmware').rglob('*') if p.is_file()}))
            bad_output=out/'wrong-rule-result.json'
            command([python,isolated/'run.py','--capture',out/'changed/capture.json','--firmware',out/'wrong-rule-firmware',
                     '--grid',out/'changed/gliders-grid.json','--generations','1','--output',bad_output],out/'wrong-rule.log','Life mismatch')
            require(not bad_output.exists(),'wrong-rule control published a partial result'); controls['wrong_rule']='Life mismatch'
            check.verify_artifacts(pins); verify_hidden(hidden,models); evidence['result']='pass'
        evidence['resources']=budget.receipt()
        (out/'evidence.json').write_text(json.dumps(evidence,indent=2)+'\n')
    except BaseException as error:
        evidence.update({'result':'incomplete','error':str(error),'resources':budget.receipt()})
        (out/'incomplete.json').write_text(json.dumps(evidence,indent=2)+'\n')
        raise
    print(json.dumps({'result':'pass','evidence':str(out/'evidence.json')}))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    # Internal controls run separately to bound the firmware simulation and reclaim RAM.
    if len(sys.argv)>1 and sys.argv[1]=='controls':
        parser.add_argument('mode')
        for option in ('capture','firmware','grid','output'): parser.add_argument('--'+option,type=Path,required=True)
        args=parser.parse_args()
        from discovery import discover_capture
        capture=json.loads(args.capture.read_text()); inventory=discover_capture(capture)
        result=negative_controls(capture,inventory,args.firmware,json.loads(args.grid.read_text()),args.output.parent)
        args.output.write_text(json.dumps(result,indent=2)+'\n'); return
    for option in ('full-model','changed-model','cut-model','source-hidden-proof','firmware','computwin','output'):
        parser.add_argument('--'+option,type=Path,required=True)
    parser.add_argument('--timeout',type=float,default=None)
    parser.add_argument('--rss-gib',type=float,default=None)
    parser.add_argument('--artifact-gib',type=float,default=None)
    parser.add_argument('--stale-model-reason',default='integrity',help='required real loader diagnostic for tampered sealed bytes')
    args=parser.parse_args()
    require(all(value is None or 0 < value < float('inf') for value in
                (args.timeout,args.rss_gib,args.artifact_gib)), 'resource bounds must be positive and finite')
    qualify(args)

if __name__=='__main__': main()
