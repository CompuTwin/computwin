"""RT-ARCH-125: the library module index is complete and generated from sources.

Family documentation is enforced per family (one `.v` file): every module has a
source comment, the family states its supported dimensions, and it has a
checked-in example that elaborates. Families not yet documented are listed in
`PENDING`, a ratchet: a listed family that becomes complete must be removed.
"""
import importlib.util
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("library_index", HERE / "library_index.py")
library_index = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(library_index)


def declared_modules(libraries: Path) -> list[str]:
    """Independent count: `module NAME` outside `//` and `/* */` comments."""
    names = []
    for directory in library_index.DIRECTORIES:
        for path in sorted((libraries / directory).glob("*.v")):
            text = re.sub(r"/\*.*?\*/", "", path.read_text(), flags=re.S)
            text = re.sub(r"//[^\n]*", "", text)
            names += re.findall(r"(?<![A-Za-z0-9_$])module\s+([A-Za-z_][A-Za-z0-9_$]*)", text)
    return names


YOSYS = os.environ.get("YOSYS", "yosys")
# Native Yosys can read temporary files. Respect the gate's external build
# directory when configured; otherwise use the system temporary directory.
SCRATCH = (
    Path(os.environ["CARGO_TARGET_DIR"]) / "rt125-library-index"
    if os.environ.get("CARGO_TARGET_DIR") else None
)

# Families whose comments, dimension prose or example are still to be written,
# in batches. Never add to this list; remove a family once it is complete.
# `devices/designer_shuffle_parts.v` is generator output pinned by
# examples/designs/designer-shuffle/generation.lock.json; its comments must come
# from scripts/generate_shuffle_parts.py, never from a hand edit.
PENDING = {
    "devices/designer_shuffle_parts.v",
}


def families() -> list[tuple[str, str]]:
    return [
        (directory, path.name)
        for directory in library_index.DIRECTORIES
        for path in sorted((library_index.LIBRARIES / directory).glob("*.v"))
    ]


def family_gaps(directory: str, name: str) -> list[str]:
    """What a family still lacks; empty when it is fully documented."""
    gaps = []
    found = library_index.modules(library_index.LIBRARIES / directory / name)
    uncommented = [m["name"] for m in found if not m["comment"]]
    if uncommented:
        gaps.append(f"modules without a source comment: {uncommented}")
    documented = library_index.example(directory, name)
    if documented is None:
        gaps.append("no example")
        return gaps
    if documented["family"] != f"{directory}/{name}":
        gaps.append(f"example names family {documented['family']!r}")
    if len(documented["dimensions"]) < 40:
        gaps.append("supported-dimension prose missing or too short")
    expected_top = f"rt_example_{directory}_{name[:-2]}"
    if documented["top"] != expected_top:
        gaps.append(f"example top module must be {expected_top}")
    body = re.sub(r"//[^\n]*", "", documented["text"])
    if not any(re.search(rf"(?<![A-Za-z0-9_$]){re.escape(m['name'])}\s*(#|[A-Za-z_\\])", body) for m in found):
        gaps.append("example instantiates no module of the family")
    return gaps


class FamilyDocumentation(unittest.TestCase):
    def test_pending_lists_only_real_families(self):
        known = {f"{d}/{n}" for d, n in families()}
        self.assertLessEqual(PENDING, known, PENDING - known)

    def test_documented_families_are_complete(self):
        for directory, name in families():
            family = f"{directory}/{name}"
            if family in PENDING:
                continue
            with self.subTest(family=family):
                self.assertEqual(family_gaps(directory, name), [])

    def test_pending_families_are_still_incomplete(self):
        for family in sorted(PENDING):
            directory, name = family.split("/")
            with self.subTest(family=family):
                self.assertNotEqual(
                    family_gaps(directory, name), [],
                    f"{family} is complete; remove it from PENDING",
                )

    def test_every_example_belongs_to_a_family(self):
        known = {f"{d}/{n}" for d, n in families()}
        root = library_index.LIBRARIES / library_index.EXAMPLES
        for path in sorted(root.glob("*/*.v")):
            family = f"{path.parent.name}/{path.name}"
            self.assertIn(family, known, f"orphan example {path}")
        self.assertLessEqual(
            {p.name for p in root.iterdir()}, set(library_index.DIRECTORIES)
        )

    def test_examples_elaborate_against_the_libraries(self):
        if shutil.which(YOSYS) is None:
            self.fail(f"Yosys executable {YOSYS!r} not found; set YOSYS")
        sources = [
            str(path)
            for directory in library_index.DIRECTORIES
            for path in sorted((library_index.LIBRARIES / directory).glob("*.v"))
        ]
        includes = " ".join(
            f"-I {library_index.LIBRARIES / d}" for d in library_index.DIRECTORIES
        )
        checked = set()
        for directory, name in families():
            documented = library_index.example(directory, name)
            if documented is None:
                continue
            path = library_index.example_path(directory, name)
            with self.subTest(example=str(path)):
                result = subprocess.run(
                    [YOSYS, "-Q", "-T", "-p",
                     f"read_verilog -defer {includes} {' '.join(sources)} {path}; "
                     f"hierarchy -check -top {documented['top']}"],
                    capture_output=True, text=True, timeout=300, cwd=library_index.ROOT,
                )
                self.assertEqual(result.returncode, 0, result.stdout[-2000:] + result.stderr[-2000:])
                self.assertNotIn("ERROR", result.stdout + result.stderr)
                checked.add(f"{directory}/{name}")
        documented = {f"{d}/{n}" for d, n in families()} - PENDING
        self.assertLessEqual(documented, checked, documented - checked)

    INVALID = [
        ("topologies", "structured_leaf_spine.v", ".VARIANT(0)", ".VARIANT(-1)",
         "rt_error_structured_leaf_spine_variant"),
        ("topologies", "clos.v", ".K(4)", ".K(3)", "rt_error_invalid_clos_dimensions_or_length"),
        ("topologies", "nvidia_nvl72_logical.v", ".PRODUCT(300)", ".PRODUCT(250)",
         "rt_error_nvl72_product_must_be_200_or_300"),
        ("topologies", "opg256_full_fabric.v", ".RACKS(3)", ".RACKS(9)",
         "rt_error_opg256_racks_must_be_one_to_eight"),
        ("devices", "onboarding.v", ".ROWS(1)", ".ROWS(3)",
         "rt_error_onboarding_rows_must_be_one_or_two"),
        ("devices", "nvidia_gb300_factory.v", ".DOWN(72)", ".DOWN(96)",
         "rt_error_gb300_factory_spine_rack_population"),
        ("devices", "cm2_source.v", ".DIMENSIONS(4)", ".DIMENSIONS(13)",
         "rt_error_cm2_dimensions_outside_authored_router"),
        ("devices", "onboarding_ai.v", ".GPU_BUDGET(256)", ".GPU_BUDGET(576)",
         "rt_error_ai_required_racks_exceed_eight_slot_facility"),
        ("topologies", "nvidia_gb200_clos.v", ".LEAVES(8),", ".LEAVES(7),",
         "rt_error_gb200_dimensions_exceed_authored_leaf_capacity"),
        ("devices", "showcase_grid.v", ".D2(12)", ".D2(10)",
         "rt_error_fugaku_population_must_fill_whole_racks_or_one_half_rack"),
        ("topologies", "showcase_dragonfly.v", ".GROUPS(3)", ".GROUPS(1)",
         "rt_error_showcase_dragonfly_global_dimensions"),
        ("topologies", "lane_diversity_fanout.v", ".PRODUCT(1)", ".PRODUCT(2)",
         "rt_error_fanout_product_must_be_0_or_1"),
        ("devices", "a100_scaling.v", ".RACKS(8)", ".RACKS(20)",
         "rt_error_a100_scaling_population_outside_hall"),
    ]

    def test_an_invalid_dimension_fails_the_compile_check(self):
        if shutil.which(YOSYS) is None:
            self.fail(f"Yosys executable {YOSYS!r} not found; set YOSYS")
        sources = " ".join(
            str(path)
            for directory in library_index.DIRECTORIES
            for path in sorted((library_index.LIBRARIES / directory).glob("*.v"))
        )
        for directory, name, valid, invalid, guard in self.INVALID:
            with self.subTest(family=f"{directory}/{name}", value=invalid):
                example = library_index.example_path(directory, name).read_text()
                broken = example.replace(valid, invalid)
                self.assertNotEqual(broken, example)
                if SCRATCH is not None:
                    SCRATCH.mkdir(parents=True, exist_ok=True)
                with tempfile.TemporaryDirectory(dir=SCRATCH) as temporary:
                    path = Path(temporary) / name
                    path.write_text(broken)
                    result = subprocess.run(
                        [YOSYS, "-Q", "-T", "-p",
                         f"read_verilog -defer {sources} {path}; "
                         f"hierarchy -check -top rt_example_{directory}_{name[:-2]}"],
                        capture_output=True, text=True, timeout=300, cwd=library_index.ROOT,
                    )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(guard, result.stdout + result.stderr)

class ScratchIsolation(unittest.TestCase):
    def exercise_writer(self, configured_target, force_repository_scratch=False):
        # Import the real test in a disposable repository so the old writer can
        # fail this regression without dirtying the checkout running the test.
        with tempfile.TemporaryDirectory() as temporary:
            base = Path(temporary)
            root = base / "repo"
            tests = root / "tests" / "verilog"
            tests.mkdir(parents=True)
            for name in ("test_library_index.py", "library_index.py"):
                shutil.copyfile(HERE / name, tests / name)
            example = root / "libraries/examples/topologies/clos.v"
            example.parent.mkdir(parents=True)
            example.write_text("module example; rt_clos #(.K(4)) fabric(); endmodule\n")
            target = base / "build"
            env = dict(os.environ)
            env.pop("CARGO_TARGET_DIR", None)
            if configured_target:
                env["CARGO_TARGET_DIR"] = str(target)
            spec = importlib.util.spec_from_file_location("scratch_probe", tests / "test_library_index.py")
            probe = importlib.util.module_from_spec(spec)
            with mock.patch.dict(os.environ, env, clear=True):
                spec.loader.exec_module(probe)
            if force_repository_scratch:
                probe.SCRATCH = root / "target" / "rt125-library-index"
            before = {p.relative_to(root): p.read_bytes() if p.is_file() else None
                      for p in root.rglob("*")}
            observed = []

            def elaborate(command, **kwargs):
                path = Path(command[-1].split(";", 1)[0].split()[-1])
                self.assertIn(".K(3)", path.read_text())
                observed.append(path)
                return subprocess.CompletedProcess(command, 1, "", "rt_error_invalid_clos_dimensions_or_length")

            case = probe.FamilyDocumentation("test_an_invalid_dimension_fails_the_compile_check")
            case.INVALID = [entry for entry in case.INVALID if entry[1] == "clos.v"]
            with mock.patch.object(probe.shutil, "which", return_value="yosys"), mock.patch.object(probe.subprocess, "run", side_effect=elaborate):
                case.test_an_invalid_dimension_fails_the_compile_check()
            after = {p.relative_to(root): p.read_bytes() if p.is_file() else None
                     for p in root.rglob("*")}
            self.assertEqual(len(observed), 1)
            self.assertFalse(observed[0].exists(), "temporary Verilog must be removed")
            return before == after, observed[0].is_relative_to(target)

    def test_invalid_dimension_writer_keeps_repository_unchanged(self):
        for configured in (False, True):
            with self.subTest(cargo_target_dir=configured):
                unchanged, under_target = self.exercise_writer(configured)
                self.assertTrue(unchanged, "invalid-dimension check wrote into repository")
                self.assertEqual(under_target, configured)

    def test_repository_writer_negative_control_is_detected(self):
        unchanged, _ = self.exercise_writer(True, force_repository_scratch=True)
        self.assertFalse(unchanged, "repository-write probe missed a deliberately broken writer")


class LibraryIndex(unittest.TestCase):
    def test_committed_index_matches_a_fresh_generation(self):
        self.assertTrue(library_index.INDEX.is_file(), "run library_index.py --write")
        self.assertEqual(
            library_index.INDEX.read_text(),
            library_index.render(),
            "libraries/INDEX.md is stale; run python3 tests/verilog/library_index.py --write",
        )

    def test_every_declared_module_is_listed_exactly_once(self):
        declared = declared_modules(library_index.LIBRARIES)
        self.assertGreater(len(declared), 800)
        listed = re.findall(r"^\| `([^`]+)` \|", library_index.INDEX.read_text(), flags=re.M)
        self.assertEqual(sorted(listed), sorted(declared))
        self.assertEqual(len(listed), len(set(listed)), "a module is listed twice")
        self.assertIn(f"lists all {len(declared)} modules", library_index.INDEX.read_text())

    def test_readme_links_the_index(self):
        self.assertIn("](INDEX.md)", (library_index.LIBRARIES / "README.md").read_text())

    def test_new_module_makes_the_committed_index_stale(self):
        with tempfile.TemporaryDirectory() as temporary:
            copy = Path(temporary) / "libraries"
            shutil.copytree(library_index.LIBRARIES, copy)
            with (copy / "topologies" / "leaf_spine.v").open("a") as handle:
                handle.write("\n// Probe module.\nmodule rt_probe_unindexed #(parameter N=1)(inout wire [N-1:0] p);\nendmodule\n")
            original = library_index.LIBRARIES
            try:
                library_index.LIBRARIES = copy
                fresh = library_index.render()
            finally:
                library_index.LIBRARIES = original
            self.assertIn("| `rt_probe_unindexed` | composition | `N=1` | `inout [N-1:0] p` | Probe module. |", fresh)
            self.assertNotEqual(fresh, library_index.INDEX.read_text())


if __name__ == "__main__":
    unittest.main()
