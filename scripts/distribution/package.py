"""Build the macOS CLI bundle and the standalone examples from the same checkout."""
import gzip
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import zipfile

TARGET = "aarch64-apple-darwin"
DESIGNS = (
    "gb200-16rack", "minimal-leaf-spine", "numa", "numa-interleaved",
    "nvl72-two-racks", "rack-to-chip",
    "rack-to-chip-illustrative-gpu", "riscv-datacenter", "site-to-die",
    "vera-rubin-nvl72", "xiao-uart-cluster",
)
PROJECT_NOTICES = ("LICENSE", "LICENSE-APACHE", "LICENSE-MIT", "THIRD_PARTY.md")
# Some crates omit the workspace license files from their published crate.
# Only use the audited copies for the exact versions below.
SUPPLEMENTAL = {
    "alloc-stdlib-0.2.2": "alloc-stdlib",
    "allocative_derive-0.3.3": "allocative",
    "async-compression-0.4.41": "async-compression",
    "compression-codecs-0.4.37": "async-compression",
    "compression-core-0.4.31": "async-compression",
    "flatbuffers-25.12.19": "flatbuffers",
    "jsonschema-regex-0.58.5": "jsonschema",
    "jsonschema-value-0.58.5": "jsonschema",
    "roaring-0.10.12": "roaring",
    "uuid-simd-0.8.0": "simd",
    "vsimd-0.8.0": "simd",
}


def output(*args):
    return subprocess.check_output(args, text=True).strip()


def check(condition, message):
    if not condition:
        raise ValueError(message)


def sha256(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def examples(dest):
    def include(file):
        relative = file.resolve(strict=True).relative_to(Path.cwd())
        target = dest / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(file, target)

    for folder in ("libraries", "specifications", "examples/quickstart"):
        shutil.copytree(folder, dest / folder, symlinks=True)
    for design in DESIGNS:
        root = Path("examples/designs") / design
        manifest = root / "design.json"
        include(manifest)
        data = json.loads(manifest.read_text())
        for section in ("sources", "constraints", "specifications"):
            for name in data.get(section, []):
                include(root / name)
        for table in data.get("vendor_pin_tables", []):
            include(root / table["path"])
        if (root / "README.md").is_file():
            include(root / "README.md")
    include(Path("examples/llm-topology/model-405b.json"))
    include(Path("examples/case_studies/gpu_memory_model.json"))


def rust_notices(dest):
    metadata = json.loads(output("cargo", "metadata", "--locked", "--format-version=1",
                                 "--filter-platform", TARGET))
    tree = output("cargo", "tree", "--locked", "--target", TARGET, "--edges", "normal",
                  "--prefix", "none", "-p", "fabric-cli")
    linked = {tuple(row.split()[:2]) for row in tree.splitlines()}
    index = []
    for package in metadata["packages"]:
        name, version = package["name"], package["version"]
        if (name, "v" + version) not in linked or not package["source"]:
            continue
        root = Path(package["manifest_path"]).parent
        key = f"{name}-{version}"
        where = dest / "rust" / key
        where.mkdir(parents=True)
        for item in root.iterdir():
            if re.match(r"^(licen[cs]e|copying|copyright|notice|third.party|patents)", item.name, re.I):
                if item.is_dir():
                    shutil.copytree(item, where / item.name)
                else:
                    shutil.copyfile(item, where / item.name)
        if not any(where.iterdir()) and key in SUPPLEMENTAL:
            extra = Path(__file__).parent / "notices" / SUPPLEMENTAL[key]
            shutil.copytree(extra, where, dirs_exist_ok=True)
        check(any(where.iterdir()), f"Missing license text for {key}")
        index.append(f"{key}   {package['license']}   https://crates.io/crates/{name}/{version}")
        if name == "zstd-sys":
            shutil.copyfile(root / "zstd/LICENSE", dest / "native/zstd-LICENSE")
    check((dest / "native/zstd-LICENSE").is_file(), "Missing zstd notice")
    (dest / "rust/INDEX.txt").write_text("\n".join(sorted(index)) + "\n")


def notices(dest, version):
    native = dest / "native"
    native.mkdir(parents=True)
    for name in PROJECT_NOTICES:
        shutil.copyfile(name, dest / name)
    rust_notices(dest)
    for name in ("yosys-source.json", "tcl-source.json"):
        shutil.copyfile(Path("tools/verilog") / name, native / name)
    archives = json.loads((native / "yosys-source.json").read_text())["archives"]
    archives.append(dict(json.loads((native / "tcl-source.json").read_text()), path="tcl"))
    for item in archives:
        digest = item["sha256"]
        archive = Path(os.environ["COMPUTWIN_NATIVE_CACHE_DIR"]) / "archives" / (digest + ".tar.gz")
        check(sha256(archive) == digest, f"Wrong native source archive for {item['path']}")
        folder = native / Path(item["path"]).name
        with tarfile.open(archive) as source:
            for entry in source:
                path = Path(*Path(entry.name).parts[1:])
                if entry.isfile() and re.fullmatch(
                        r"(copying|licen[cs]e|copyright|notice|patents)([-. _].*)?", path.name, re.I):
                    check(not path.is_absolute() and ".." not in path.parts, entry.name)
                    (folder / path).parent.mkdir(parents=True, exist_ok=True)
                    (folder / path).write_bytes(source.extractfile(entry).read())
        # The pinned regex source references the Boost license without shipping its text.
        if item["path"] == "libs/boost_regex" and not folder.exists():
            check(item["commit"] == "2b3ac0834f31086c6e3c0e0ceb8516e427d5c39d", "Review regex notices")
            shutil.copytree(Path(__file__).parent / "notices/boost_regex", folder)
        check(folder.is_dir(), f"Missing native notices for {item['path']}")
    (dest / "README.txt").write_text(f"""CompuTwin {version} for macOS arm64
https://github.com/CompuTwin/computwin/tree/v{version}

The Rust package inventory and notices are in rust/. Native notices include
the embedded Yosys and Tcl sources, their components and zstd. SymFPU is
used under its BSD option. SQLite is in the public domain. The project notice
also describes optional examples and tools available from source.
This archive includes the CLI, selected designs and the Python example runner.
""")


def prepare_cli(binary, dest, version):
    dest.parent.mkdir()
    shutil.copyfile(binary, dest)
    dest.chmod(0o755)
    output("strip", "-S", "-x", dest)
    output("codesign", "--force", "--sign", "-", "--identifier", "org.computwin.cli", dest)
    output("codesign", "--verify", "--strict", dest)
    check(output(dest, "--version") == f"computwin {version}", "Wrong CLI version")
    check(output("lipo", "-archs", dest) == "arm64", "Wrong CPU architecture")
    check("minos 14.0" in output("otool", "-l", dest), "Wrong macOS deployment target")
    for dep in output("otool", "-L", dest).splitlines()[1:]:
        check(dep.strip().startswith(("/System/Library/", "/usr/lib/")), f"Unexpected dependency {dep}")
    data = dest.read_bytes()
    for path in (b"/Users/", b"/opt/homebrew/", b"/work/tcl-nocf-", os.fsencode(Path.cwd())):
        check(path not in data, f"Nonportable build path {path!r}")


def package(version, binary, out):
    stamp = int(os.environ["SOURCE_DATE_EPOCH"])
    check(re.fullmatch(r"\d+\.\d+\.\d+(-preview\.\d+)?", version, re.ASCII), "Invalid version")
    out.mkdir(exist_ok=False)
    with tempfile.TemporaryDirectory() as temp:
        bundle = Path(temp) / f"computwin-{version}-{TARGET}"
        bundle.mkdir()
        prepare_cli(binary, bundle / "bin/computwin", version)
        shared = bundle / "share/computwin"
        examples(shared)
        notices(bundle / "licenses", version)
        for path in bundle.rglob("*"):
            check(not path.is_symlink() and path.name not in {".git", ".DS_Store", "__pycache__"}
                  and path.suffix not in {".pyc", ".pyz"}, f"Unexpected bundle entry {path}")

        def normalize(info):
            info.mtime = stamp
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.pax_headers = {}
            info.mode = 0o755 if info.isdir() or info.name.endswith("/bin/computwin") else 0o644
            return info

        archive = out / (bundle.name + ".tar.gz")
        with gzip.GzipFile(str(archive), "wb", mtime=stamp, compresslevel=6) as stream:
            with tarfile.open(fileobj=stream, mode="w", format=tarfile.PAX_FORMAT) as tar:
                tar.add(bundle, arcname=bundle.name, filter=normalize)
        samples = out / f"computwin-examples-{version}.zip"
        with zipfile.ZipFile(samples, "w") as z:
            def add(name, file):
                info = zipfile.ZipInfo("computwin-examples/" + name, time.gmtime(stamp)[:6])
                info.external_attr = 0o100644 << 16
                z.writestr(info, file.read_bytes(), compress_type=zipfile.ZIP_DEFLATED)

            for file in sorted(shared.rglob("*")):
                if file.is_file():
                    add(str(file.relative_to(shared)), file)
            for name in PROJECT_NOTICES:
                add(name, Path(name))
            add("README.md", Path("examples/quickstart/README.md"))
        for file in (archive, samples):
            file.with_name(file.name + ".sha256").write_text(f"{sha256(file)}  {file.name}\n")


if __name__ == "__main__":
    package(sys.argv[1], Path(sys.argv[2]), Path(sys.argv[3]))
