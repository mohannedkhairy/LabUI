"""Regenerate the shared, offline sprite from an unpacked lucide-static npm package.

    npm pack lucide-static@1.94.0 --ignore-scripts
    tar -xzf lucide-static-1.94.0.tgz
    python tools/lucide_sprite.py package
"""
import json
import sys
from pathlib import Path
from xml.etree import ElementTree as ET

STATIC = Path(__file__).resolve().parents[1] / "submission_strategy/jfr/web/static"
SVG = "http://www.w3.org/2000/svg"


def generate(package):
    names = json.loads((STATIC / "module-icons.json").read_text(encoding="utf-8"))
    license_text = (package / "LICENSE").read_text(encoding="utf-8")
    ET.register_namespace("", SVG)
    sprite = ET.Element(f"{{{SVG}}}svg")
    ET.SubElement(sprite, "metadata").text = license_text
    for name in sorted(set(names.values())):
        icon = ET.parse(package / "icons" / f"{name}.svg").getroot()
        symbol = ET.SubElement(sprite, "symbol", id=name, viewBox=icon.attrib["viewBox"])
        symbol.extend(icon)
        if name == names["LabUI"]:
            icon.set("stroke", "#de4b2c")
            icon.set("stroke-width", "2.25")
            ET.SubElement(icon, "metadata").text = license_text
            (STATIC / "labui.svg").write_text(ET.tostring(icon, encoding="unicode") + "\n", encoding="utf-8")
    ET.indent(sprite)
    (STATIC / "lucide.svg").write_text(ET.tostring(sprite, encoding="unicode") + "\n", encoding="utf-8")


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
