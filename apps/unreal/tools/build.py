"""Build the standalone viewer module and import shared assets in a private staging directory."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from bodies import hardware_body

SOURCE = Path(__file__).resolve().parents[1]
ROOT = SOURCE.parents[1]
MODELS = ROOT / "apps/desktop/assets/models"
NAME = "CompuTwinViewer"
PLATFORM = {"darwin": "Mac", "linux": "Linux"}.get(sys.platform)


def cli() -> str:
    if path := os.environ.get("COMPUTWIN_BIN"):
        return path
    for profile in ("debug", "release"):
        candidate = ROOT / "target" / profile / "computwin"
        if candidate.is_file():
            return str(candidate)
    if path := shutil.which("computwin"):
        return path
    raise RuntimeError("Build the CLI with cargo build -p fabric-cli or set COMPUTWIN_BIN.")


def engine_root() -> Path:
    root = Path(os.environ.get("UE_ROOT", "/Users/Shared/Epic Games/UE_5.8")).expanduser()
    if root.name != "Engine":
        root /= "Engine"
    version = root / "Build/Build.version"
    if not PLATFORM or not version.is_file():
        raise RuntimeError("Set UE_ROOT to your Unreal Engine 5.8 installation on macOS or Linux.")
    info = json.loads(version.read_text())
    if (info["MajorVersion"], info["MinorVersion"]) != (5, 8):
        raise RuntimeError(f"Expected Unreal Engine 5.8 at {root}")
    return root.resolve()


def digest(paths) -> str:
    value = hashlib.sha256()
    for path in sorted(paths):
        value.update(str(path).encode())
        value.update(b"\0")
        value.update(path.read_bytes())
    return value.hexdigest()


def run_logged(args, log):
    print(f"CompuTwin · {log.stem}  ({log})", file=sys.stderr, flush=True)
    with log.open("w") as output:
        status = subprocess.run(args, stdout=output, stderr=subprocess.STDOUT).returncode
    if status:
        tail = "\n".join(log.read_text(errors="replace").splitlines()[-40:])
        raise RuntimeError(f"{tail}\nSee {log} for the complete log.")


def prepare():
    engine = engine_root()
    editor = engine / "Binaries" / PLATFORM / "UnrealEditor-Cmd"
    if not editor.is_file():
        raise RuntimeError(f"Missing Unreal Editor executable at {editor}")
    key = hashlib.sha256(f"{SOURCE}:{engine}:interiors".encode()).hexdigest()[:12]
    root = Path("/tmp").resolve() / f"computwin-ue-{os.getuid()}-{key}"
    root.mkdir(mode=0o700, exist_ok=True)
    if root.is_symlink() or root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o077:
        raise RuntimeError(f"Expected a private build directory at {root}")
    project = root / (NAME + ".uproject")
    with (root / "build.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        inputs = [SOURCE / project.name]
        for folder in ("Config", "Source"):
            inputs.extend(f for f in (SOURCE / folder).rglob("*") if f.is_file())
        engine_version = engine / "Build/Build.version"
        fingerprint = digest(inputs + [engine_version, Path(__file__)])
        stamp = root / "compiled"
        library = "libUnrealEditor-CompuTwinViewer." + ("dylib" if PLATFORM == "Mac" else "so")
        if (not stamp.exists() or stamp.read_text() != fingerprint
                or not (root / "Binaries" / PLATFORM / library).exists()):
            stamp.unlink(missing_ok=True)
            # Only these two directories in the private build tree mirror source.
            for folder in ("Config", "Source"):
                dest = root / folder
                if dest.exists():
                    for existing in dest.rglob("*"):
                        if existing.is_file() and not (SOURCE / existing.relative_to(root)).is_file():
                            existing.unlink()
            for src in inputs:
                dst = root / src.relative_to(SOURCE)
                dst.parent.mkdir(parents=True, exist_ok=True)
                if not dst.exists() or dst.read_bytes() != src.read_bytes():
                    shutil.copyfile(src, dst)
            (root / "Content").mkdir(exist_ok=True)
            script = engine / "Build/BatchFiles" / PLATFORM / "Build.sh"
            run_logged([script, NAME + "Editor", PLATFORM, "Development", f"-Project={project}",
                        "-NoHotReloadFromIDE", "-NoUnity", "-NoPCH", "-NoSharedPCH", "-NoUBA",
                        "-MaxParallelActions=2"], root / "compile.log")
            if not (root / "Binaries" / PLATFORM / library).is_file():
                raise RuntimeError(f"Viewer module missing after compilation. See {root / 'compile.log'}")
            stamp.write_text(fingerprint)
        importer = SOURCE / "tools/import_bodies.py"
        files = sorted(MODELS.glob("*.glb"))
        if not files:
            raise RuntimeError(f"No Blender models found under {MODELS}")
        stamp = root / "imported"
        fingerprint = digest(files + [engine_version, importer, SOURCE / "tools/bodies.py"])
        paths = root / "ImportedBodies.json"
        if (not stamp.exists() or stamp.read_text() != fingerprint or not paths.exists()
                or not (root / "Content/Bodies/BoardSurface.uasset").is_file()
                or not all((root / "Content/Bodies" / f.stem / f.stem / "StaticMeshes"
                            / (f.stem + ".uasset")).is_file() for f in files)):
            stamp.unlink(missing_ok=True)
            paths.unlink(missing_ok=True)
            staging = root / "SourceBodies"
            staging.mkdir(exist_ok=True)
            for old in staging.glob("*.glb"):
                old.unlink()
            for src in files:
                hardware_body(src, staging / src.name)
            run_logged([editor, project, "-run=pythonscript", f"-script={importer}",
                        "-nullrhi", "-nosound", "-unattended", "-nop4", "-noanalytics",
                        "-nosplash", "-NoShaderCompile", "-stdout", "-FullStdOutLogOutput"],
                       root / "import.log")
            expected = {f.stem: f"/Game/Bodies/{f.stem}/{f.stem}/StaticMeshes/{f.stem}.{f.stem}"
                        for f in files}
            if not paths.exists() or json.loads(paths.read_text()) != expected:
                raise RuntimeError(f"Unexpected Interchange asset paths. See {root / 'import.log'}")
            stamp.write_text(fingerprint)
    return editor, project


if __name__ == "__main__":
    print(prepare()[1])
