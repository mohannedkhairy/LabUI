import json
import re
import unittest

from webui_inventory import DEFAULT, ROOT, inventory
from webui_inventory import WEB, source_module


class WebUIReferenceTests(unittest.TestCase):
    def test_source_fixture_is_current(self):
        self.assertEqual(DEFAULT.read_text(), json.dumps(inventory(), indent=2, ensure_ascii=False) + "\n")

    def test_header_uses_original_bench_tokens(self):
        css = (ROOT / "frontend/src/index.css").read_text()
        bodies = re.findall(r"\.bench-header\s*\{([^}]*)\}", css)
        self.assertEqual(len(bodies), 1)
        mappings = {"surface": "surface", "ink": "ink", "muted": "ink-muted",
                    "line": "line", "signal": "signal"}
        for nav, source in mappings.items():
            self.assertIn(f"--nav-{nav}: var(--{source});", bodies[0])
        original = source_module("themes_for_test", WEB / "themes.py")
        self.assertEqual((ROOT / "frontend/src/reference/themes.css").read_text(), original.build_css())
        self.assertIn('@custom-variant dark (&:where(.dark, .dark *));', css)


if __name__ == "__main__":
    unittest.main()
