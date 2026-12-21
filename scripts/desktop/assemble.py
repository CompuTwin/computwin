#!/usr/bin/env python3
"""Build a relocatable Apple Silicon CompuTwin.app with Godot and the Rust engine."""

import argparse
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[2]
_spec = importlib.util.spec_from_file_location("release_assemble", ROOT / "scripts/release/assemble.py")
release = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(release)


def write_info_plist(path, version, minimum_macos="13.0"):
    info = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": "CompuTwin",
        "CFBundleIdentifier": "com.racktwin.desktop",
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": "CompuTwin",
        "CFBundleDisplayName": "CompuTwin",
        "CFBundleIconFile": "CompuTwin",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version.split("-", 1)[0].split("+", 1)[0],
        "CFBundleVersion": "1",
        "LSApplicationCategoryType": "public.app-category.developer-tools",
        "LSMinimumSystemVersion": minimum_macos,
        "NSHighResolutionCapable": True,
        "NSSupportsAutomaticGraphicsSwitching": True,
    }
    path.write_bytes(plistlib.dumps(info, sort_keys=True))


def deployment_floor(versions):
    parsed = []
    for version in versions:
        if not re.fullmatch(r"\d+(?:\.\d+){1,2}", version):
            raise ValueError(f"invalid macOS deployment version: {version}")
        parts = tuple(int(part) for part in version.split("."))
        parsed.append((parts + (0,) * (3 - len(parts)), version))
    return max(parsed)[1]


def minimum_macos_version(app, godot_app):
    upstream = plistlib.loads((godot_app / "Contents/Info.plist").read_bytes())
    versions = [upstream.get("LSMinimumSystemVersionByArchitecture", {}).get(
        "arm64", upstream.get("LSMinimumSystemVersion", "13.0"))]
    for _, image in release.inventory(app):
        if not release.is_macho(image):
            continue
        commands = release.command("/usr/bin/otool", "-arch", "arm64", "-l", image)
        found = re.findall(r"cmd LC_BUILD_VERSION\s+cmdsize \d+\s+platform \d+\s+minos (\S+)", commands)
        found += re.findall(r"cmd LC_VERSION_MIN_MACOSX\s+cmdsize \d+\s+version (\S+)", commands)
        if not found:
            raise ValueError(f"cannot determine macOS deployment requirement: {image}")
        versions.extend(found)
    return deployment_floor(versions)


def audit_runtime(runtime):
    if not release.is_macho(runtime):
        raise ValueError(f"Godot runtime must be an executable Mach-O image: {runtime}")
    if "arm64" not in release.command("/usr/bin/lipo", "-archs", runtime).split():
        raise ValueError("Godot runtime does not support arm64")
    # Restrict otool to the shipped architecture. Its default universal output
    # contains an extra architecture header, which is not a load dependency.
    dependencies = [line.strip().split(" (compatibility version", 1)[0]
                    for line in release.command("/usr/bin/otool", "-arch", "arm64", "-L", runtime).splitlines()
                    if line.startswith("\t")]
    unsupported = [dependency for dependency in dependencies
                   if not release.is_system(dependency)]
    if unsupported:
        raise ValueError(f"Godot runtime has unbundled dependencies: {unsupported}")


def verify_app_checksums(app, manifest):
    expected = {}
    for line in manifest.read_text().splitlines():
        digest, relative = line.split("  ", 1)
        if (not re.fullmatch("[0-9a-f]{64}", digest) or relative in expected
                or Path(relative).is_absolute() or ".." in Path(relative).parts):
            raise ValueError("invalid app checksum manifest")
        expected[relative] = digest
    actual = dict(release.inventory(app))
    if not expected or expected.keys() != actual.keys():
        raise ValueError("application file inventory differs from checksum manifest")
    for relative, path in actual.items():
        if release.sha256(path) != expected[relative]:
            raise ValueError(f"application checksum mismatch: {relative}")


def export_pack(godot, source, destination, log_path):
    project = source / "apps/desktop"
    if not (project / "project.godot").is_file():
        raise ValueError("native Godot project is missing: apps/desktop/project.godot")
    # Build imports in a private copy so assembling never dirties the source.
    with tempfile.TemporaryDirectory(prefix="computwin-desktop-export-") as temporary:
        staged = Path(temporary) / "project"
        shutil.copytree(project, staged, ignore=shutil.ignore_patterns(".godot", ".DS_Store"))
        shutil.copy2(source / "deploy/desktop/export_presets.cfg", staged / "export_presets.cfg")
        inputs = {relative: release.sha256(path) for relative, path in release.inventory(staged)}
        input_digest = hashlib.sha256(json.dumps(inputs, sort_keys=True).encode()).hexdigest()
        result = subprocess.run([
            str(godot), "--headless", "--path", str(staged), "--export-pack",
            "CompuTwin Desktop Pack", str(destination),
        ], text=True, capture_output=True, timeout=300)
        log = result.stdout + result.stderr
        log_path.write_text(log)
        if result.returncode or "SCRIPT ERROR:" in log or "ERROR:" in log:
            raise RuntimeError(f"Godot project export failed; see {log_path}")
    if not destination.is_file() or destination.stat().st_size < 4:
        raise ValueError("Godot did not produce an application pack")
    return {"sha256": input_digest, "files": inputs}


def export_icon(godot, source, destination, log_path):
    with tempfile.TemporaryDirectory(prefix="computwin-icon-") as temporary:
        iconset = Path(temporary) / "CompuTwin.iconset"
        iconset.mkdir()
        result = subprocess.run([
            str(godot), "--headless", "--script", str(source / "deploy/desktop/export_icon.gd"),
            "--", str(source / "apps/desktop/icon.svg"), str(iconset),
        ], text=True, capture_output=True, timeout=60)
        log = result.stdout + result.stderr
        log_path.write_text(log)
        if result.returncode or "ERROR:" in log or "COMPUTWIN_ICONSET_OK" not in log:
            raise RuntimeError(f"native application icon export failed; see {log_path}")
        subprocess.run(["/usr/bin/iconutil", "-c", "icns", "-o", str(destination), str(iconset)], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, default=ROOT)
    parser.add_argument("--binary", type=Path, required=True, help="current tested CompuTwin CLI")
    parser.add_argument("--godot-app", type=Path, required=True, help="verified official Godot.app")
    parser.add_argument("--godot-license", type=Path, required=True, help="matching Godot LICENSE.txt")
    parser.add_argument("--godot-copyright", type=Path, required=True, help="matching Godot COPYRIGHT.txt")
    parser.add_argument("--verilog-toolchain", type=Path, help="verified pinned native HDL installation; otherwise build it")
    parser.add_argument("--version", required=True)
    parser.add_argument("--build-profile", choices=("debug", "release"), default="release")
    parser.add_argument("--library-dir", action="append", type=Path, default=[])
    parser.add_argument("--runtime-license", action="append", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True, help="parent of new CompuTwin.app")
    args = parser.parse_args()
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        parser.error("this package builder currently supports Apple Silicon macOS")
    release.validate_version(args.version)
    source, binary = args.source.resolve(), args.binary.resolve()
    godot = (args.godot_app / "Contents/MacOS/Godot").resolve()
    release.require_source_files(source)
    audit_runtime(godot)
    if not release.is_macho(binary) or not os.access(binary, os.X_OK):
        raise ValueError("a built executable CompuTwin CLI is required")
    for license_path in [args.godot_license, args.godot_copyright, *args.runtime_license]:
        if not license_path.is_file() or not license_path.read_bytes().strip():
            raise ValueError(f"missing required redistribution notice: {license_path}")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    app = output / "CompuTwin.app"
    if app.exists():
        raise ValueError(f"refusing to overwrite existing application: {app}")
    app.mkdir()
    try:
        contents = app / "Contents"
        macos, resources = contents / "MacOS", contents / "Resources"
        macos.mkdir(parents=True)
        release.copy_product_files(source, binary, resources, args.runtime_license)
        libraries = release.package_libraries(binary, resources,
                                              [path.resolve() for path in args.library_dir])
        toolchain_metadata = release.package_verilog_toolchain(source, resources, args.verilog_toolchain)
        cli_images = release.audit_macho_dependencies(resources)
        runtime = macos / "CompuTwinRuntime"
        if len(release.command("/usr/bin/lipo", "-archs", godot).split()) > 1:
            subprocess.run(["/usr/bin/lipo", str(godot), "-thin", "arm64", "-output", str(runtime)], check=True)
        else:
            shutil.copy2(godot, runtime)
        runtime.chmod(0o755)
        for origin, name in ((args.godot_license, "Godot-LICENSE.txt"),
                             (args.godot_copyright, "Godot-COPYRIGHT.txt")):
            shutil.copy2(origin, resources / "licenses" / name)
        subprocess.run([
            "/usr/bin/cc", "-O2", "-Wall", "-Wextra", "-Werror", "-arch", "arm64",
            "-mmacosx-version-min=13.0",
            str(source / "deploy/desktop/launcher.c"), "-o", str(macos / "CompuTwin"),
        ], check=True)
        desktop_inputs = export_pack(godot, source, resources / "CompuTwin.pck", output / "godot-export.log")
        export_icon(godot, source, resources / "CompuTwin.icns", output / "godot-icon.log")
        minimum_macos = minimum_macos_version(app, args.godot_app.resolve())
        write_info_plist(contents / "Info.plist", args.version, minimum_macos)
        (contents / "PkgInfo").write_bytes(b"APPL????")
        metadata = {
            "schema_version": 1, "package_version": args.version,
            "platform": "aarch64-apple-darwin", "build_profile": args.build_profile,
            "minimum_macos_version": minimum_macos,
            "source_commit": release.command("git", "-C", source, "rev-parse", "HEAD"),
            "source_dirty": bool(release.command("git", "-C", source, "status", "--porcelain")),
            "source_snapshot_sha256": release.source_snapshot(source),
            "input_cli_sha256": release.sha256(binary),
            "cli_version": release.command(resources / "bin/computwin", "--version"),
            "godot_version": release.command(godot, "--headless", "--version"),
            "input_godot_sha256": release.sha256(godot), "libraries": libraries,
            "desktop_export_inputs": desktop_inputs,
            "packaged_pck_sha256": release.sha256(resources / "CompuTwin.pck"),
            "native_cli_images_audited": cli_images,
            "verilog_toolchain": toolchain_metadata,
            "qualification": "local development app; ad-hoc signed, not notarized",
        }
        (resources / "desktop-package.json").write_text(json.dumps(metadata, indent=2) + "\n")
        for image in (runtime, macos / "CompuTwin"):
            subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", str(image)], check=True)
        subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-", str(app)], check=True)
        subprocess.run(["/usr/bin/codesign", "--verify", "--deep", "--strict", str(app)], check=True)
        # Keep the inventory outside the signed bundle so checksum creation does
        # not invalidate the macOS resource seal.
        manifest = output / "CompuTwin.app.SHA256SUMS"
        manifest.write_text("".join(f"{release.sha256(path)}  {relative}\n"
                                    for relative, path in release.inventory(app)))
        verify_app_checksums(app, manifest)
    except BaseException:
        shutil.rmtree(app)
        raise
    print(json.dumps({"application": str(app), "metadata": metadata}, indent=2))


if __name__ == "__main__":
    main()
