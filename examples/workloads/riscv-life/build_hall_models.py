#!/usr/bin/env python3
"""Build isolated full/changed/actual-cut hall models, remove only owned HDL inputs."""
import argparse
import json
import os
from pathlib import Path
import shutil
import sys

import check
from check_hall import Budget, invoke

HERE=Path(__file__).resolve().parent
ROOT=HERE.parents[2]
ANCHOR='rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(uplinks[(r*LEAVES+l)*SPINES+s]),.b(spine_ports[s*16+r*LEAVES+l]));'
PARAMETERS=('ROWS','LEAVES','SPINES','TRAYS','BOARDS','CHIPS')


def cut_source(source):
    check.require(source.count(ANCHOR)==1,'cut cable source anchor must be unique')
    return source.replace(ANCHOR,'if(!(r==0&&l==0&&s==0)) begin:qualified_cut\n                    '+ANCHOR+'\n                end')


def copy_inputs(destination, parameters, cut=False):
    design=ROOT/'examples/designs/riscv-hall/design.json'
    manifest=json.loads(design.read_text())
    relatives=['design.json',*manifest['sources'],*manifest['specifications'],*manifest['constraints']]
    inputs={}
    for relative in relatives:
        source=(design.parent/relative).resolve()
        target=destination/source.relative_to(ROOT)
        target.parent.mkdir(parents=True,exist_ok=True); shutil.copyfile(source,target)
        inputs[str(target)]={'repository_path':str(source.relative_to(ROOT)),'sha256':check.sha(target)}
    check.require(len(inputs)==9,'hall manifest must have exactly nine authoring inputs')
    staged=destination/design.relative_to(ROOT)
    manifest['parameters']=dict(zip(PARAMETERS,parameters))
    staged.write_text(json.dumps(manifest,indent=2)+'\n')
    if cut:
        topology=destination/'libraries/topologies/riscv_hall.v'
        topology.write_text(cut_source(topology.read_text()))
    for path in inputs: inputs[path]['sha256']=check.sha(path)
    return staged.with_name('design.v'),inputs


def build(args):
    # Validate the requested temporary namespace before resolving an explicitly
    # chosen scratch-volume alias. Exclusive creation still establishes ownership.
    requested=Path(os.path.abspath(args.output))
    check.require(any(parent in requested.parents for parent in (Path('/tmp'),Path('/private/tmp'))),
                  'generated models must be requested under /tmp')
    output=requested.resolve()
    output.mkdir(parents=True,exist_ok=False)
    owned=output/'owned-authoring'; owned.mkdir()
    pins=check.pin_artifacts({'cli':args.cli,**{p.name:p for p in HERE.glob('*.py')}})
    receipts=[]; inputs={}; models=[]
    budget=Budget(output, None if args.rss_gib is None else int(args.rss_gib*1024**3),
                  None if args.artifact_gib is None else int(args.artifact_gib*1024**3))
    try:
        with budget:
            for label,parameters,cut in [('full',(4,2,2,2,2,2),False),('changed',(3,2,2,2,2,2),False),('cut',(4,2,2,2,2,2),True)]:
                design,copied=copy_inputs(owned/label,parameters,cut); inputs.update(copied)
                model_dir=output/label
                invoke([args.cli,'build',design,'-o',model_dir],output/(label+'-build.log'),dict(os.environ),receipts,budget,pins,args.timeout)
                model,seal=check.sealed_model_paths(model_dir)
                models.append({'label':label,'path':str(model),'sha256':'sha256:'+check.sha(model),'parameters':dict(zip(PARAMETERS,parameters)),
                               'trust_sha256':check.sha(seal)})
            # Ownership is established by exclusive output creation above. Never
            # remove repository authoring or paths named by external input data.
            shutil.rmtree(owned)
            env=dict(os.environ,COMPUTWIN_YOSYS='/nonexistent/hidden-yosys',COMPUTWIN_TCLSH='/nonexistent/hidden-tclsh')
            for model in models:
                invoke([args.cli,'inspect',model['path']],output/(model['label']+'-hidden-inspect.log'),env,receipts,budget,pins,args.timeout)
            proof={'format':check.SOURCE_HIDDEN_FORMAT,'owned_authoring_root':str(owned),'root_absent':not owned.exists(),
                   'input_paths_absent':{p:not Path(p).exists() for p in inputs},'authored_inputs':inputs,'models':models,
                   'artifacts_pinned_before_execution':pins,'commands':receipts}
        proof['resources']=budget.receipt()
        (output/'source-hidden-proof.json').write_text(json.dumps(proof,indent=2)+'\n')
    except BaseException as error:
        (output/'incomplete.json').write_text(json.dumps({'result':'incomplete','error':str(error),'commands':receipts,'resources':budget.receipt()},indent=2)+'\n')
        raise
    print(json.dumps({'source_hidden_proof':str(output/'source-hidden-proof.json')}))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli',type=Path,required=True)
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--timeout',type=float,default=None)
    parser.add_argument('--rss-gib',type=float,default=None)
    parser.add_argument('--artifact-gib',type=float,default=None)
    args=parser.parse_args()
    check.require(all(value is None or 0 < value < float('inf') for value in
                      (args.timeout,args.rss_gib,args.artifact_gib)), 'resource bounds must be positive and finite')
    build(args)

if __name__=='__main__': main()
