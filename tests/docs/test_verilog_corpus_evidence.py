"""Corpus documentation links resolve."""
from pathlib import Path
import re
import unittest
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[2]
EXAMPLES = ROOT / 'examples/verilog'


class VerilogCorpusEvidence(unittest.TestCase):
    def test_corpus_documentation_links_resolve(self):
        for source in (EXAMPLES / 'README.md',):
            self.assertTrue(source.is_file(), str(source))
            for link in re.findall(r'\[[^\]]+\]\(([^)]+)\)', source.read_text()):
                url = urlsplit(link)
                if not url.scheme and url.path:
                    self.assertTrue((source.parent / url.path).exists(), f'{source}: {link}')


if __name__ == '__main__':
    unittest.main()
