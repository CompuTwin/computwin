"""Assemble a local, runnable release candidate without publishing or installing globally."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile

ROOT = Path(__file__).resolve().parents[1]


def command(argv, out, name, cwd=ROOT):
    result = subprocess.run(list(map(str,argv)),cwd=cwd,capture_output=True,text=True)
    (out/(name+'.stdout.log')).write_text(result.stdout)
    (out/(name+'.stderr.log')).write_text(result.stderr)
    (out/(name+'.command.json')).write_text(json.dumps({'argv':list(map(str,argv)),
        'cwd':str(cwd),'exit_code':result.returncode},indent=2)+'\n')
    result.check_returncode()
    return result.stdout


def assemble(args):
    # Select source inputs before creating the delivery. An output directory may
    # live inside the checkout; its freshly built artifacts are not source files.
    paths=subprocess.check_output(['git','ls-files','--cached','--others','--exclude-standard','-z'],cwd=ROOT).decode().split('\0')
    source_commit=subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    source_status=subprocess.check_output(['git','status','--short'],cwd=ROOT,text=True)
    version=json.loads((ROOT/'package.json').read_text())['version']
    producer_manifest=json.loads((args.cli_bundle.resolve()/'metadata.json').read_text())
    if producer_manifest.get('schema_version') != 1:
        raise ValueError(f"unsupported CLI bundle format: found {producer_manifest.get('schema_version')}, accepted 1")
    if not (args.cli_bundle.resolve()/'share/computwin').is_dir():
        raise ValueError('unsupported CLI bundle layout')
    out=args.out.resolve(); out.mkdir(parents=True,exist_ok=False)
    logs=out/'preparation'; logs.mkdir()
    wheels=out/'wheels'; wheels.mkdir()
    for package in ('computwin_topology','memdev_hints'):
        command([sys.executable,'-m','pip','wheel','--no-deps','--no-build-isolation','--wheel-dir',wheels,
                 ROOT/'python'/package],logs,'wheel-'+package)
    command(['node',ROOT/'scripts/package_extension.mjs',out/'extension-delivery'],logs,'extension')
    shutil.move(out/'extension-delivery/extension',out/'extension')
    shutil.copytree(args.cli_bundle.resolve(),out/'producer',symlinks=True)
    shutil.copytree(ROOT/'examples',out/'examples',
                    ignore=shutil.ignore_patterns('__pycache__'))
    for directory in ('libraries', 'specifications'):
        shutil.copytree(ROOT/directory,out/directory,
                        ignore=shutil.ignore_patterns('__pycache__'))
    (out/'scripts').mkdir()
    for name in ('verify_portable_stencil.py', 'verify_toolkit.py',
                 'generate_shuffle_parts.py', 'generate_binary_shuffle_part.py'):
        shutil.copyfile(ROOT/'scripts'/name,out/'scripts'/name)
    shutil.copytree(ROOT/'docs',out/'docs')
    shutil.copytree(ROOT/'contracts',out/'contracts')
    cli=(ROOT/'scripts/capture_machine.mjs').read_text().replace("'@memdev/core/capture'",
        "'./extension/node_modules/@memdev/core/capture.mjs'")
    (out/'capture_machine.mjs').write_text(cli)
    for name in ('LICENSE','LICENSE-MIT','LICENSE-APACHE','THIRD_PARTY.md','CONTRIBUTING.md','ARCHITECTURE.md'):
        shutil.copyfile(ROOT/name,out/name)
    (out/'README.md').write_text(
        '# CompuTwin development toolkit\n\n'
        'Use `producer/bin/computwin` with projects in `producer/share/computwin`. '
        'The [installation and example guide](docs/install.md) also records historical '
        'release paths; this toolkit uses the paths above. It covers the supplied wheels, '
        'native capture, C/MPI example and optional Chapel/Julia and VS Code tools.\n\n'
        'The manifest records the combined source and supplied native binary provenance. '
        'Source-development commands use `sources/computwin.tar.gz`.\n')
    sources=out/'sources'; sources.mkdir()
    included=[]
    with tarfile.open(sources/'computwin.tar.gz','w:gz') as archive:
        for name in sorted(set(filter(None,paths))):
            source=ROOT/name
            if source.is_file():
                archive.add(source,arcname='computwin/'+name,recursive=False)
                included.append(name)
    manifest={'format':'computwin.development-toolkit.v1','status':'prepared','license':'MIT OR Apache-2.0','publication':'not_performed',
              'toolkit_version':version, 'native_platform':producer_manifest.get('platform'),
              'source_commit':source_commit,
              'source_status':source_status,
              'source_files':included,
              'producer_source_commit':producer_manifest.get('source_commit'),
              'producer_provenance':'producer/metadata.json (retained from the supplied CLI bundle)',
              'qualification':'Use the tracked verification summary and fresh relocation checks; packaging is not a new native build.'}
    (out/'manifest.json').write_text(json.dumps(manifest,indent=2)+'\n')
    print(json.dumps({'status':'prepared','directory':str(out),'source_files':len(included)}))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli-bundle',required=True,type=Path,help='Explicit official CLI bundle with its native HDL runtime and metadata')
    parser.add_argument('--out',required=True,type=Path)
    assemble(parser.parse_args())


if __name__ == '__main__':
    main()
