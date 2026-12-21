"""Keep the editor walkthrough on the engine-output client boundary."""
import html
import json
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


def snippets():
    page = (ROOT / 'docs/wiki/vscode-project.html').read_text()
    return {name: html.unescape(body) for name, body in
            re.findall(r'<pre id="([^"]+)"><code>(.*?)</code></pre>', page, re.S)}


class WikiSystemModelHandoff(unittest.TestCase):
    def test_install_guide_builds_native_output_before_capture(self):
        guide = (ROOT / 'docs/install.md').read_text()
        prepared = guide.split('## From a prepared local release bundle', 1)[1].split('## Optional language', 1)[0]
        self.assertIn('examples/designs/numa/design.v', prepared)
        self.assertIn('build/numa.graph/model.sqlite', prepared)
        self.assertIn('trust/model.sqlite.json', prepared)
        self.assertIn('--owner host', prepared)
        self.assertNotRegex(prepared, r'--machine[^\n]+\.(?:yaml|v)(?:\s|["`])')
        self.assertNotIn('examples/templates/', prepared)
        self.assertIn('build/numa-facts.json', prepared)

    def test_editor_and_capture_consume_built_models(self):
        blocks = snippets()
        profiles = json.loads(blocks['manifest'])['profiles']
        self.assertEqual({key: value['machine'] for key, value in profiles.items()}, {
            'numa': 'build/numa.graph/model.sqlite',
            'interleaved': 'build/numa-interleaved.graph/model.sqlite',
        })
        self.assertEqual({value['roles']['worker']['path'] for value in profiles.values()}, {'host'})
        self.assertNotIn('portable-stencil/machines/', blocks['setup'],
                         'derive facts from the models built in this walkthrough')
        self.assertIn('"$COMPUTWIN_CLI" build', blocks['build'])
        self.assertIn('"$COMPUTWIN_CLI" build', blocks['capture'])
        for name in ('capture-initial', 'capture'):
            self.assertIn('model.sqlite', blocks[name])
            self.assertNotRegex(blocks[name], r'--machine[^\n]+\.v["\s]')
        self.assertIn('trust/model.sqlite.json', (ROOT / 'docs/wiki/vscode-project.html').read_text())


if __name__ == '__main__':
    unittest.main()
