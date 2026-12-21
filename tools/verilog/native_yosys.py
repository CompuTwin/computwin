"""Build the locked upstream native elaborator, without synthesis integrations."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import shlex
import subprocess
import tarfile
import urllib.request

HERE = Path(__file__).resolve().parent


def fetch_archive(entry, cache):
    archive = Path(cache) / (entry['sha256'] + '.tar.gz')
    archive.parent.mkdir(parents=True, exist_ok=True)
    if not archive.exists():
        temporary = archive.with_suffix('.download')
        try:
            with urllib.request.urlopen(entry['url'], timeout=120) as source, temporary.open('wb') as target:
                shutil.copyfileobj(source, target)
            if hashlib.sha256(temporary.read_bytes()).hexdigest() != entry['sha256']:
                raise ValueError('Yosys source archive checksum mismatch: ' + entry['path'])
            temporary.replace(archive)
        finally:
            temporary.unlink(missing_ok=True)
    if hashlib.sha256(archive.read_bytes()).hexdigest() != entry['sha256']:
        raise ValueError('Yosys source archive checksum mismatch: ' + entry['path'])
    return archive


def copy_dependency_notices(source, staged):
    """Preserve upstream notices from the exact source archives used to build."""
    notices = (
        # This standalone Boost archive omits LICENSE_1_0.txt; retain its
        # upstream entry header's copyright, license name and license URL.
        "boost_regex/include/boost/regex.hpp", "cxxopts/LICENSE",
        "fmt/LICENSE", "fmt/doc/LICENSE-exception", "symfpu/LICENSE",
        "symfpu/LICENSE-BSD", "symfpu/LICENSE-GPL3", "tomlplusplus/LICENSE",
    )
    for relative in notices:
        target = Path(staged) / "licenses/yosys-dependencies" / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(Path(source) / "libs" / relative, target)


def build_yosys(staged, work, cache=None):
    staged, work = Path(staged), Path(work)
    lock = json.loads((HERE / 'yosys-source.json').read_text())
    if lock.get('format') != 'computwin.yosys-source.v1':
        raise ValueError(f"unsupported Yosys source lock format: found {lock.get('format')}, accepted computwin.yosys-source.v1")
    source, build = work / 'yosys-source', work / 'yosys-build'
    for entry in lock['archives']:
        archive = fetch_archive(entry, cache or work / 'archives')
        destination = source if entry['path'] == 'yosys' else source / entry['path']
        destination.mkdir(parents=True, exist_ok=True)
        with tarfile.open(archive) as tar:
            members = tar.getmembers()
            prefix = members[0].name.split('/')[0] + '/'
            for member in members:
                if member.name == prefix[:-1]:
                    continue
                if not member.name.startswith(prefix):
                    raise ValueError('unexpected source archive layout')
                member.name = member.name[len(prefix):]
                tar.extract(member, destination, filter='data')
    # Upstream source archives omit tag-distance metadata. Supply the known
    # distance (zero at this locked release commit), preserving the upstream
    # compiler/build identity and all functional source bytes.
    version = source / 'cmake/YosysVersion.cmake'
    content = version.read_text()
    needle = 'set(git_distance "")'
    if content.count(needle) != 1:
        raise ValueError('upstream release metadata recipe changed')
    version.write_text(content.replace(needle, 'set(git_distance "0")'))
    env = dict(os.environ)
    env['SOURCE_DATE_EPOCH'] = str(lock['source_date_epoch'])
    env['ZERO_AR_DATE'] = '1'
    env['LC_ALL'] = 'C'
    compiler = shutil.which(env.get('CXX', 'g++' if platform.system() == 'Linux' else 'clang++'))
    if compiler is None:
        raise ValueError('native Yosys requires a C++20 compiler')
    flags = ' '.join(f'{option}={shlex.quote(str(work))}=/computwin-build'
                     for option in ('-ffile-prefix-map', '-fdebug-prefix-map'))
    args = ['cmake', '-S', str(source), '-B', str(build), '-G', 'Ninja',
            '-DCMAKE_BUILD_TYPE=Release', '-DBUILD_SHARED_LIBS=OFF',
            '-DYOSYS_USE_BUNDLED_LIBS=ON', '-DYOSYS_ENABLE_UNIT_TESTS=OFF',
            '-DYOSYS_COMPONENTS=' + ';'.join(lock['components']),
            '-DYOSYS_CHECKOUT_INFO=' + lock['commit'][:9],
            '-DCMAKE_DISABLE_FIND_PACKAGE_Git=TRUE',
            '-DCMAKE_CXX_COMPILER=' + compiler,
            '-DCMAKE_CXX_FLAGS=' + flags, '-DCMAKE_C_FLAGS=' + flags]
    for integration in ('ABC', 'SLANG', 'TCL', 'READLINE', 'EDITLINE', 'LIBFFI', 'ZLIB'):
        args.append('-DYOSYS_WITHOUT_' + integration + '=ON')
    subprocess.run(args, check=True, env=env)
    subprocess.run(['cmake', '--build', str(build), '--parallel', env.get('COMPUTWIN_BUILD_JOBS', '4')], check=True, env=env)
    (staged / 'bin').mkdir(exist_ok=True)
    shutil.copy2(build / 'yosys', staged / 'bin/yosys')
    # Shipping only the structural frontend does not require synthesis datadir.
    # Strip deterministic release binaries; Darwin strip also refreshes its signature.
    subprocess.run(['strip', str(staged / 'bin/yosys')], check=True, env=env)
    shutil.copy2(HERE / 'yosys-source.json', staged / 'yosys-source.json')
    (staged / 'licenses').mkdir(exist_ok=True)
    for name in ('COPYING',):
        shutil.copy2(source / name, staged / 'licenses' / ('Yosys-' + name))
    copy_dependency_notices(source, staged)
    return lock
