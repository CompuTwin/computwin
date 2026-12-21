"""Shared explicit build/capture path for the C example and its independent checker."""
import json
import os
from pathlib import Path
import re
import stat
import uuid

from c_toolchain import Commands, FLAGS, ROOT, digest, file_digest, read_json, require, write_json

PRODUCER_INPUTS = (
    "native/memdev_observe/include/memdev_observe.h",
    "native/memdev_observe/src/layout.c",
    "native/memdev_observe/src/writer.c",
    "native/memdev_observe/src/writer.h",
    "native/memdev_observe/src/capture.c",
    "examples/workloads/c-layout/src/packet.h",
    "examples/workloads/c-layout/src/capture.c",
)
SANITIZER_FLAGS = ("-g", "-fno-omit-frame-pointer", "-fsanitize=address,undefined",
                   "-fno-sanitize-recover=all", "-DMEMDEV_REQUIRE_SANITIZERS=1")
SANITIZER_ENV = {"ASAN_OPTIONS": "halt_on_error=1:detect_leaks=0", "UBSAN_OPTIONS": "halt_on_error=1:print_stacktrace=1"}
PROJECT_PREFIX = "examples/workloads/c-layout/"


def capture_file(path, allowed_root, maximum=1048576):
    canonical = path.resolve(strict=True)
    require(canonical.is_relative_to(allowed_root), f"input leaves its allowed root: {path}")
    # Avoid blocking on a replaced FIFO and bound bytes even if a file grows.
    fd = os.open(canonical, os.O_RDONLY | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as stream:
        require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode), f"input is not regular: {path}")
        data = stream.read(maximum + 1)
    require(len(data) <= maximum, f"input exceeds {maximum} bytes: {path}")
    require(path.resolve(strict=True) == canonical, f"input alias changed: {path}")
    return data, {"uri": canonical.as_uri(), "sha256": digest(data), "bytes": len(data)}


class CaptureBuild:
    """One owned output directory, one compile and one explicit producer run.

    Only the named project inputs are captured. This is a demonstration build,
    not a general C dependency scanner or a hermetic SDK toolchain.
    """
    def __init__(self, compiler, output, *, project=None, variant="baseline",
                 optimization=None, sanitizers=False, check_inputs=()):
        require(variant in ("baseline", "reordered"), "invalid field order")
        optimization = optimization or ("1" if sanitizers else "2")
        require(optimization in ("0", "1", "2", "3", "s"), "invalid optimization level")
        self.compiler = Path(compiler).resolve(strict=True)
        self.output = Path(output).absolute()
        self.output.mkdir(parents=True, exist_ok=False)
        try:
            self._prepare(project, variant, optimization, sanitizers, check_inputs)
        except Exception as error:
            write_json(self.output / "failure.json", {"error": str(error), "status": "failed"})
            raise

    def _prepare(self, project, variant, optimization, sanitizers, check_inputs):
        self.project = (Path(project) if project is not None else ROOT / PROJECT_PREFIX).resolve(strict=True)
        require(self.project.is_dir(), "project must be a directory")
        self.variant, self.sanitizers = variant, sanitizers
        self.commands = Commands(self.output)
        self.captured = self.output / "inputs"
        self.inputs = {}
        for name in (*PRODUCER_INPUTS, *check_inputs):
            original = self.project / name[len(PROJECT_PREFIX):] if name.startswith(PROJECT_PREFIX) else ROOT / name
            allowed = self.project if name.startswith(PROJECT_PREFIX) else ROOT
            data, identity = capture_file(original, allowed)
            destination = self.captured / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.write_bytes(data)
            self.inputs[name] = identity
        write_json(self.output / "inputs.json", self.inputs)
        self.flags = [flag for flag in FLAGS if flag != "-O2"]
        self.flags += ["-O" + optimization, "-DMEMDEV_REORDERED=" + ("1" if variant == "reordered" else "0")]
        if sanitizers:
            self.flags.extend(SANITIZER_FLAGS)
        self.env = SANITIZER_ENV if sanitizers else None
        self.common = [self.compiler, *self.flags, "-I", self.captured / "native/memdev_observe/include",
                       "-I", self.captured / "examples/workloads/c-layout/src"]
        self.library = [self.captured / ("native/memdev_observe/src/" + name)
                        for name in ("layout.c", "writer.c", "capture.c")]
        self.producer = self.output / "capture-demo"
        self.build = None
        self.compilation_started = False
        self.ran = False

    def compile(self):
        require(not self.compilation_started, "build is single-use")
        self.compilation_started = True
        version, _, _ = self.commands.run("compiler-version", [self.compiler, "--version"], timeout=10)
        require("clang" in version.lower(), "the capture demonstration requires Clang")
        target, _, _ = self.commands.run("compiler-target", [self.compiler, "-print-target-triple"], timeout=10)
        resources, _, _ = self.commands.run("compiler-resources", [self.compiler, "-print-resource-dir"], timeout=10)
        target = target.strip()
        require(target and "\n" not in target and len(target) <= 256, "invalid target triple")
        compiler_hash = file_digest(self.compiler)
        self.commands.run("compile-producer", [*self.common, *self.library,
            self.captured / "examples/workloads/c-layout/src/capture.c", "-o", self.producer])
        identity, errors, _ = self.commands.run("compiled-compiler-identity", [self.producer, "--compiler-info"], timeout=10, env=self.env)
        identity = identity.strip()
        require(not errors and identity and identity in version, "compiled Clang identity differs from invoked compiler")
        require(file_digest(self.compiler) == compiler_hash, "compiler command changed during build")
        self.compiler_info = {"path": str(self.compiler), "sha256": compiler_hash, "version": version.rstrip(),
                              "compiled_identity": identity, "target_triple": target, "resource_directory": resources.strip()}
        self.build = {
            "version": 1, "variant": self.variant, "sanitizers": self.sanitizers, "compiler": self.compiler_info,
            "flags": self.flags, "inputs": {name: self.inputs[name] for name in PRODUCER_INPUTS},
            "environment": {name: os.environ[name] for name in ("SDKROOT", "MACOSX_DEPLOYMENT_TARGET", "CPATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "DEVELOPER_DIR") if name in os.environ},
            "binary_sha256": file_digest(self.producer),
        }
        self.fingerprint = digest(json.dumps(self.build, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode())
        write_json(self.output / "build.json", {"fingerprint": self.fingerprint, "inputs": self.build})
        self.verify()

    def verify(self):
        for name, item in self.inputs.items():
            require(file_digest(self.captured / name) == item["sha256"], f"captured input changed: {name}")
        if self.build is not None:
            require(file_digest(self.producer) == self.build["binary_sha256"], "producer binary changed")

    def capture(self, binding_id=None):
        require(self.build is not None and not self.ran, "capture requires one completed unused build")
        self.verify()
        self.ran = True
        raw, errors, execution = self.commands.run("capture", [self.producer, self.fingerprint], timeout=10, env=self.env)
        address = re.fullmatch(r"process_virtual=(0x(?:0|[1-9a-f][0-9a-f]{0,15}))\n", errors)
        require(address is not None, "capture did not emit exactly its independently reported process address")
        require(raw.endswith("\n") and raw.count("\n") == 3, "capture must emit one layout and two complete sample lines")
        payloads = [read_json(line) for line in raw.splitlines()]
        require(all(isinstance(item, dict) for item in payloads), "payloads must be JSON objects")
        require([item.get("kind") for item in payloads] == ["c_layout", "c_field_bytes", "c_field_bytes"],
                "unexpected demonstration payload sequence")
        require(payloads[0].get("build_fingerprint") == self.fingerprint, "layout lost build identity")
        require("process_address" not in payloads[1], "address must be opt-in")
        require(payloads[2].get("process_address") == {"space": "process_virtual", "hex": address.group(1)},
                "address differs from actual capture point")
        source = self.inputs["examples/workloads/c-layout/src/capture.c"]
        run_id = "c-capture-" + str(uuid.uuid4())
        subject = {"source_uri": source["uri"], "source_sha256": source["sha256"], "label": "Packet"}
        if binding_id is not None:
            subject["binding_id"] = binding_id
        records = [{
            "version": 1, "run_id": run_id, "sequence": str(index), "timestamp": execution["started_at"],
            "adapter": {"name": "memdev-c-capture", "version": "0.1.0"}, "subject": subject,
            "build": {"fingerprint": self.fingerprint, "compiler": self.compiler_info["compiled_identity"],
                      "target_triple": self.compiler_info["target_triple"]},
            "machine_fingerprint": None, "process": {"pid": execution["pid"]}, "runtime_binding": None,
            "payload": payload,
        } for index, payload in enumerate(payloads)]
        lines = [json.dumps(record, ensure_ascii=False, separators=(",", ":")).encode() for record in records]
        require(all(len(line) <= 262144 for line in lines), "observation envelope exceeds record cap")
        self.verify()
        return records, b"".join(line + b"\n" for line in lines), execution
