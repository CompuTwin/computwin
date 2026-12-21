"""Compare real Python, Chapel and Julia implementations from the same facts."""
import argparse
from copy import deepcopy
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from time import perf_counter

ROOT = Path(__file__).resolve().parents[1]
EXAMPLE = ROOT / 'examples/portable-stencil'


def run(argv, directory, stem, env):
    start = perf_counter()
    command = {'argv': list(map(str, argv)), 'exit_code': None}
    try:
        result = subprocess.run(command['argv'], cwd=directory, env=env, capture_output=True, text=True)
    except OSError as error:
        command.update(error=repr(error), seconds=perf_counter()-start)
        (directory / (stem+'.command.json')).write_text(json.dumps(command, indent=2)+'\n')
        (directory / (stem+'.stdout.log')).write_text('')
        (directory / (stem+'.stderr.log')).write_text(str(error)+'\n')
        raise
    (directory / (stem+'.stdout.log')).write_text(result.stdout)
    (directory / (stem+'.stderr.log')).write_text(result.stderr)
    (directory / (stem+'.command.json')).write_text(json.dumps({'argv':list(map(str,argv)),
        'exit_code':result.returncode,'seconds':perf_counter()-start},indent=2)+'\n')
    return result


def summarize(language, value):
    if language == 'python':
        plan, result = value['plan'], value['result']
        result['socket_assignment'] = plan['optimized']['socket_assignment']
        result['partition_to_domain'] = [p['configured_domain'] for p in plan['optimized']['placement']]
        result['assignments_examined'] = plan['proof']['assignments_examined']
    else:
        result = value
    if result['status'] != 'passed' or result['all_outputs_equal'] is not True:
        raise ValueError('The implementation did not pass its numerical comparison')
    cases = [(case.get('case', case.get('caseIndex')), case['sum_eighths'], case['weighted_sum_eighths'])
             for case in result['numerical_cases']]
    if any(type(case[0]) is not int for case in cases) or sorted(case[0] for case in cases) != [0, 1, 2]:
        raise ValueError('Expected numerical cases 0, 1 and 2 exactly once')
    return {**{key:result[key] for key in ['baseline_cross_socket_bytes','optimized_cross_socket_bytes',
             'total_halo_bytes','socket_assignment','partition_to_domain','assignments_examined']},
            'numerical_cases': sorted(cases)}


def locale_count(facts):
    """Launch one Chapel locale per resolved domain."""
    domains = json.loads(Path(facts).read_text()).get('domains')
    if isinstance(domains, list) and domains:
        return str(len(domains))
    return '1'


def execute(args):
    parent = args.output.resolve(); parent.mkdir(parents=True,exist_ok=True)
    directory = Path(tempfile.mkdtemp(prefix='run-',dir=parent))
    env = {**os.environ,'GASNET_SPAWNFN':'L','CHPL_RT_NUM_THREADS_PER_LOCALE':'1'}
    report = {'status':'in_progress','created_utc':datetime.now(timezone.utc).isoformat(),
              'scope':'Local processes/locales and configured costs; physical NUMA placement not performed',
              'cases':[], 'failures':[]}
    shapes = [('elongated-x','numa',(64,8,8)), ('model-change','numa-interleaved',(64,8,8)),
              ('elongated-y','numa',(8,64,8)), ('cube','numa',(4,4,4)), ('minimum','numa',(1,1,1))]
    commands = {
        'python':lambda facts,s:[args.python,ROOT/'examples/workloads/run.py','run',facts,'--shape',*map(str,s)],
        'julia':lambda facts,s:[args.julia,'--startup-file=no','--project='+str(EXAMPLE/'julia'),EXAMPLE/'julia/main.jl',facts,*map(str,s)],
        'chapel':lambda facts,s:[args.chapel,'-nl',locale_count(facts),'--machine='+str(facts),'--nx='+str(s[0]),'--ny='+str(s[1]),'--nz='+str(s[2])],
    }
    for name,machine,shape in shapes:
        summaries = {}
        for language,command in commands.items():
            try:
                result = run(command(EXAMPLE/'machines'/(machine+'.json'),shape),directory,name+'-'+language,env)
                if result.returncode:
                    raise RuntimeError('process exit '+str(result.returncode))
                summaries[language] = summarize(language,json.loads(result.stdout))
            except Exception as error:
                report['failures'].append({'case':name,'language':language,'error':str(error)})
        equal = len(summaries)==3 and summaries['python']==summaries['julia']==summaries['chapel']
        if not equal:
            report['failures'].append({'case':name,'error':'Language outcomes differ or execution failed'})
        report['cases'].append({'case':name,'status':'passed' if equal else 'failed','results':summaries})
        (directory/'checkpoint.json').write_text(json.dumps(report,indent=2)+'\n')
        print(name, 'passed' if equal else 'failed', flush=True)
    if not report['failures']:
        original, changed = [c['results']['python'] for c in report['cases'][:2]]
        checks = [
            (original['partition_to_domain'] != changed['partition_to_domain'], 'Model variation did not change placement'),
            (original['numerical_cases'] == changed['numerical_cases'], 'Model variation changed numerical results'),
            (original['baseline_cross_socket_bytes'] == 37440 and original['optimized_cross_socket_bytes'] == 5184,
             'Elongated-grid costs do not match the reference'),
            (changed['baseline_cross_socket_bytes'] == changed['optimized_cross_socket_bytes'],
             'Already-optimal control claims a cost change'),
        ]
        for passed, message in checks:
            if not passed:
                report['failures'].append({'case':'model-variation', 'error':message})
    original = json.loads((EXAMPLE/'machines/numa.json').read_text())
    invalid = {name: deepcopy(original) for name in ('missing-membership', 'duplicate-component',
               'observed-as-configured', 'cpu-string', 'empty-identity', 'other-format-version')}
    invalid['missing-membership']['domains'][0]['cpus'] = []
    invalid['duplicate-component']['domains'][1]['cpus'][0] = original['domains'][0]['cpus'][0]
    invalid['observed-as-configured']['runtime_observed'] = True
    invalid['cpu-string']['domains'][0]['cpus'] = 'CPU'
    invalid['empty-identity']['domains'][0]['id'] = ''
    invalid['other-format-version']['format'] = 'computwin-numa-facts-v2'
    report['negative_cases'] = []
    for name, broken in invalid.items():
        bad_file = directory/(name+'.json'); bad_file.write_text(json.dumps(broken))
        for language, command in commands.items():
            check = {'case': name, 'language': language, 'status': 'failed'}
            try:
                outcome = run(command(bad_file,(1,1,1)),directory,name+'-'+language,env)
                check['exit_code'] = outcome.returncode
                if outcome.returncode == 0:
                    raise ValueError('Invalid configured membership reported success')
                check['status'] = 'passed'
            except Exception as error:
                report['failures'].append({'case':name,'language':language,'error':str(error)})
            report['negative_cases'].append(check)
    report['status'] = 'failed' if report['failures'] else 'passed'
    (directory/'checkpoint.json').write_text(json.dumps(report,indent=2)+'\n')
    print(json.dumps({'status':report['status'],'evidence':str(directory)}))
    return 1 if report['failures'] else 0


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--python',default=sys.executable)
    parser.add_argument('--julia',required=True,type=Path)
    parser.add_argument('--chapel',required=True,type=Path,help='Compiled example executable')
    parser.add_argument('--output',type=Path,default=ROOT/'build/experiments/portable-stencil')
    args=parser.parse_args()
    args.julia=args.julia.resolve(); args.chapel=args.chapel.resolve()
    return execute(args)


if __name__ == '__main__':
    raise SystemExit(main())
