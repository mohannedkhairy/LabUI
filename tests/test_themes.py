import re
import unittest
from html import unescape
from pathlib import Path

from fastapi import Request
from jfr.web import themes, workspaces
from jfr.web.templating import make_templates

STATIC = Path(themes.__file__).parent / "static"

# text token, surfaces it stands on, least contrast (WCAG 2 AA; 3 is for large marks)
PAIRS = [
    ("ink", ("ground", "surface", "raised", "sunken", "stock"), 7),
    ("ink-muted", ("ground", "surface", "raised", "sunken"), 4.5),
    ("ink-faint", ("ground", "raised"), 4.5),
    ("signal-ink", ("ground", "raised", "signal-wash"), 4.5),
    ("on-signal", ("signal",), 4.5),
    ("data", ("raised", "data-wash"), 4.5),
    ("live", ("raised", "live-wash"), 4.5),
    ("warn", ("raised",), 4.5),
    ("danger", ("raised",), 4.5),
    ("nav-ink", ("nav",), 7),
    ("nav-ink", ("nav-on",), 4.5),
    ("nav-muted", ("nav", "nav-on"), 4.5),
    ("nav-mark", ("nav",), 3),
]


class ThemeTests(unittest.TestCase):
    def test_every_theme_is_readable_in_light_and_dark(self):
        for key in themes.PALETTES:
            _, light, dark = themes._palette_tokens(key)
            for mode, sem in (("light", light), ("dark", dark)):
                for text, surfaces, least in PAIRS:
                    for surface in surfaces:
                        with self.subTest(theme=key, mode=mode, text=text, surface=surface):
                            self.assertGreaterEqual(round(themes.contrast(sem[text], sem[surface]), 2), least)

    def test_the_stylesheet_is_what_the_generator_writes(self):
        self.assertEqual((STATIC / "themes.css").read_text(encoding="utf-8"), themes.build_css(),
                         "run: python3 submission_strategy/jfr/web/themes.py")

    def test_every_plate_exists_in_both_sizes(self):
        for key, theme in themes.PALETTES.items():
            if theme["plate"]:
                for suffix in ("", "-s"):
                    self.assertTrue((STATIC / f"plates/{theme['plate']}{suffix}.webp").is_file(), key)

    def test_fonts_are_served_from_this_app_and_cover_every_font_set(self):
        css = (STATIC / "fonts.css").read_text(encoding="utf-8")
        self.assertNotRegex(css, r"https?://")
        for url in re.findall(r"url\(['\"]?([^)'\"]+)", css):
            self.assertTrue((STATIC / url).is_file(), url)
        bundled = set(re.findall(r"font-family:\s*['\"]([^'\"]+)", css))
        for key, font in themes.FONTS.items():
            for role in ("sans", "display", "mono"):
                first = font[role].split(",")[0].strip()
                if first.startswith("'"):                       # a quoted first name is one of ours
                    self.assertIn(first.strip("'"), bundled, f"{key} {role}")

    def test_no_page_takes_its_fonts_from_another_site(self):
        for page in (Path(themes.__file__).parent / "templates").glob("*.html"):
            self.assertNotIn("fonts.googleapis.com", page.read_text(encoding="utf-8"), page.name)

    def test_the_appearance_page_offers_every_theme_and_font_set(self):
        request = Request({"type": "http", "path": "/appearance", "query_string": b"", "headers": []})
        html = unescape(make_templates().TemplateResponse(request, "appearance.html", {}).body.decode())
        for item in [*themes.PALETTES.values(), *themes.FONTS.values()]:
            self.assertIn(item["label"], html)
        self.assertIn("/appearance", workspaces.MODULE_ICONS)


if __name__ == "__main__":
    unittest.main()
