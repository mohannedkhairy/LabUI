import unittest
from pathlib import Path
from xml.etree import ElementTree

from fastapi import Request
from jfr.web import workspaces
from jfr.web.templating import make_templates


class ModuleIconTests(unittest.TestCase):
    def test_writing_shell_uses_the_shared_brand_navigation_and_citation_icons(self):
        request = Request({"type": "http", "path": "/write/demo", "query_string": b"", "headers": []})
        response = make_templates().TemplateResponse(request, "writing_workspace.html", {"project_id": "demo"})
        html = response.body.decode()
        for icon in ("flask-conical", "pen-line", "file-text", "compass", "send", "award", "quote",
                     "settings", "panel-left-close", "panel-left-open"):
            self.assertRegex(html, rf'<use href="/static/lucide\.svg(\?v=\w+)?#{icon}"')

    def test_shared_sprite_covers_all_modules_and_actions(self):
        sprite = Path(workspaces.__file__).parent / "static/lucide.svg"
        symbols = ElementTree.parse(sprite).findall("{http://www.w3.org/2000/svg}symbol")
        icons = workspaces.MODULE_ICONS
        self.assertEqual({symbol.attrib["id"] for symbol in symbols}, set(icons.values()))
        for space in workspaces.WORKSPACES.values():
            self.assertIn(space["name"], icons)
            self.assertEqual(icons[space["home"]], "home")
            for item in [*space["nav"], space["primary"], space["secondary"]]:
                self.assertIn(item["href"], icons)
