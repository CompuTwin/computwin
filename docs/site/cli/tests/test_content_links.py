"""Link-policy regressions for the self-contained CLI documentation site."""

from pathlib import Path
import re
import unittest
from urllib.parse import unquote, urlsplit


SITE_ROOT = Path(__file__).resolve().parents[1]
CONTENT_ROOT = (SITE_ROOT / "docs").resolve()
INLINE_LINK = re.compile(r"(?<!!)\[[^\]]+\]\(([^)\s]+)")


class ContentLinkTests(unittest.TestCase):
    def test_relative_links_do_not_escape_content_root(self) -> None:
        escaped: list[str] = []

        for document in sorted(CONTENT_ROOT.rglob("*.md")):
            for match in INLINE_LINK.finditer(document.read_text(encoding="utf-8")):
                destination = urlsplit(match.group(1))
                if destination.scheme or destination.netloc or not destination.path:
                    continue

                target = (document.parent / unquote(destination.path)).resolve()
                if not target.is_relative_to(CONTENT_ROOT):
                    escaped.append(
                        f"{document.relative_to(CONTENT_ROOT)}:"
                        f"{document.read_text(encoding='utf-8')[:match.start()].count(chr(10)) + 1}"
                        f" -> {match.group(1)}"
                    )

        self.assertEqual(
            escaped,
            [],
            "relative documentation links must stay inside docs/site/cli/docs:\n"
            + "\n".join(escaped),
        )


if __name__ == "__main__":
    unittest.main()
