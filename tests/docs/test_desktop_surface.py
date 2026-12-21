"""Keep current onboarding and release lanes bound to the shipped native viewer."""

from pathlib import Path
import unittest


ROOT = Path(__file__).resolve().parents[2]


class DesktopSurfaceTests(unittest.TestCase):
    def test_retired_browser_entry_points_are_absent(self):
        for name in (
            "apps/fiddle/package.json",
            "viewer/package.json",
            "crates/fabric-fiddle-manifest/Cargo.toml",
            "crates/fabric-viewer/assets/viewer/index.html",
        ):
            with self.subTest(path=name):
                self.assertFalse((ROOT / name).exists(), f"retired app was restored: {name}")
        self.assertTrue((ROOT / "apps/desktop/project.godot").is_file())

    def test_preview_gate_runs_the_native_client(self):
        makefile = (ROOT / "Makefile").read_text()
        self.assertIn("test-preview: test-onboarding test-docs-evidence test-desktop", makefile)
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        self.assertIn("make test-preview", ci)
        self.assertIn("Godot runtime", ci)
        for path in (ROOT / ".github/workflows").glob("*.yml"):
            with self.subTest(workflow=path.name):
                text = path.read_text()
                for retired in ("--prefix viewer", "--prefix apps/fiddle", "viewer/package-lock.json"):
                    self.assertNotIn(retired, text)

    def test_active_guides_use_the_external_editor_and_native_viewer(self):
        for name in ("README.md", "docs/quickstart.md", "docs/agent-cli-guide.md",
                     "deploy/release/README.md", "deploy/desktop/README.md", "apps/desktop/README.md"):
            with self.subTest(guide=name):
                text = (ROOT / name).read_text()
                self.assertNotIn("--legacy-browser", text)
                self.assertNotIn("npm --prefix viewer", text)
                self.assertNotIn("../fiddle/README.md", text)
        guide = (ROOT / "apps/desktop/README.md").read_text()
        for step in ("text", "editor", "computwin validate", "Open design", "does not reread"):
            self.assertIn(step, guide)


if __name__ == "__main__":
    unittest.main()
