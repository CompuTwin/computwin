"""Keep current public docs and runnable wiki examples on the facts/client boundary."""
from html.parser import HTMLParser
from pathlib import Path
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from urllib.parse import urlsplit, unquote

ROOT = Path(__file__).resolve().parents[2]

class Page(HTMLParser):
    def __init__(self, path):
        super().__init__(); self.ids=set(); self.links=[]; self.blocks={}; self.pre=None; self.code=None
        self.feed(path.read_text())
    def handle_starttag(self, tag, attrs):
        a=dict(attrs)
        if 'id' in a:self.ids.add(a['id'])
        for key in ('src','href'):
            if key in a:self.links.append(a[key])
        if tag=='pre':self.pre=a.get('id')
        if tag=='code':
            self.code=a.get('data-check',self.pre)
            if self.code:self.blocks[self.code]=''
    def handle_endtag(self, tag):
        if tag=='pre':self.pre=None
        if tag=='code':self.code=None
    def handle_data(self, data):
        if self.code:self.blocks[self.code]+=data

class MachineBoundaryDocs(unittest.TestCase):
    def test_wiki_has_no_removed_public_workload_commands_or_imports(self):
        for path in (ROOT/'docs/wiki').glob('*.html'):
            with self.subTest(page=path.name):
                text=path.read_text()
                self.assertNotRegex(text,r'computwin-topology (?:run|plan|infer|launch)\b')
                self.assertNotRegex(text,r'from computwin_topology import [^\n<]*(?:plan_stencil|execute_stencil|plan_llm|launch_commands)')
                self.assertNotIn('one unit per compute device',text)
                self.assertNotIn('otherwise uses one placement unit',text)

    def test_downloaded_stencil_client_matches_sources_and_runs_without_checkout(self):
        from scripts.render_stencil_demo import render
        asset=ROOT/'docs/wiki/assets/stencil-demo.py'
        self.assertEqual(asset.read_text(),render())
        with tempfile.TemporaryDirectory() as tmp:
            driver=Path(tmp)/'stencil-demo.py'
            shutil.copyfile(asset,driver)
            env={**os.environ,'PYTHONPATH':str(ROOT/'python/computwin_topology/src')}
            result=subprocess.run([sys.executable,str(driver),
                str(ROOT/'docs/wiki/assets/numa-facts.json'),'--shape','4','2','2'],
                cwd=tmp,env=env,text=True,capture_output=True,timeout=30)
        self.assertEqual(result.returncode,0,result.stdout+result.stderr)
        self.assertTrue(json.loads(result.stdout)['all_outputs_equal'])

    def test_wiki_fact_views_are_numa_facts_v1_and_another_version_is_rejected(self):
        source = str(ROOT / 'python/computwin_topology/src')
        if source not in sys.path:
            sys.path.insert(0, source)
        from computwin_topology import capture_from_facts
        assets = ROOT / 'docs/wiki/assets'
        for name in ('numa-facts', 'numa-interleaved-facts'):
            facts = json.loads((assets / (name + '.json')).read_text())
            self.assertEqual(facts['format'], 'computwin-numa-facts-v1')
            self.assertFalse(facts['runtime_observed'])
            self.assertTrue(capture_from_facts(facts))
            with self.assertRaisesRegex(
                    ValueError,
                    'unsupported NUMA facts format: found computwin-numa-facts-v2, '
                    'accepted computwin-numa-facts-v1'):
                capture_from_facts({**facts, 'format': 'computwin-numa-facts-v2'})

    def test_wiki_local_links_and_fragments_exist(self):
        pages={p:Page(p) for p in (ROOT/'docs/wiki').glob('*.html')}
        for path,page in pages.items():
            for link in page.links:
                url=urlsplit(link)
                if url.scheme or url.netloc:continue
                target=path.parent/unquote(url.path) if url.path else path
                with self.subTest(page=path.name,link=link):
                    self.assertTrue(target.exists())
                    if url.fragment and target in pages:self.assertIn(unquote(url.fragment),pages[target].ids)

if __name__=='__main__':unittest.main()
