#!/usr/bin/env python3
"""Build the shared Godot scene for a VS Code webview, without global installs."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def run(arguments):
    result = subprocess.run(arguments, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    print(result.stdout, end="", flush=True)
    if result.returncode or "ERROR:" in result.stdout:
        raise RuntimeError("Godot export/import failed; see output above")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--godot", type=Path, required=True)
    parser.add_argument("--template", type=Path, required=True,
                        help="Official web_nothreads_release.zip matching the Godot version")
    parser.add_argument("--output", type=Path, default=ROOT / "packages/extension/build/viewer")
    args = parser.parse_args()
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="computwin-web-export-") as scratch:
        project = Path(scratch) / "project"
        shutil.copytree(ROOT / "apps/desktop", project,
                        ignore=shutil.ignore_patterns(".godot", "export_presets.cfg", "tests"))
        settings = project / "project.godot"
        text = settings.read_text().replace('"Forward Plus"', '"GL Compatibility"')
        text = text.replace('renderer/rendering_method="forward_plus"',
                            'renderer/rendering_method="gl_compatibility"')
        # Canvas follows available editor dimensions, including narrow columns.
        text = text.replace('window/size/min_width=1100', 'window/size/min_width=320')
        text = text.replace('window/size/min_height=700', 'window/size/min_height=240')
        settings.write_text(text)
        (project / "export_presets.cfg").write_text(f'''
[preset.0]
name="VS Code"
platform="Web"
runnable=true
export_filter="all_resources"
include_filter=""
exclude_filter="tests/*,README.md,ACCEPTANCE.md"
export_path=""
[preset.0.options]
custom_template/release="{args.template.resolve().as_posix()}"
variant/extensions_support=false
variant/thread_support=false
vram_texture_compression/for_desktop=true
vram_texture_compression/for_mobile=false
html/canvas_resize_policy=2
progressive_web_app/enabled=false
''')
        runtime = str(args.godot.resolve())
        run([runtime, "--headless", "--path", str(project), "--editor", "--import", "--quit"])
        run([runtime, "--headless", "--path", str(project), "--export-release", "VS Code",
             str(output / "viewer.html")])
    for source in (ROOT / "packages/extension/viewer-src").iterdir():
        shutil.copyfile(source, output / source.name)
    print(f"PASS embedded renderer exported to {output}")


if __name__ == "__main__":
    main()
