"""Bundle the original semantic theme CSS, without importing/running the app."""
import argparse
import json
from webui_inventory import ROOT, WEB, source_module


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--font-licenses", action="store_true", help="Copy bundled Fontsource licenses from installed dependencies")
    args = ap.parse_args()
    themes = source_module("desktop_appearance_source", WEB / "themes.py")
    manifest = themes.manifest()
    for key, font in manifest["fonts"].items():
        font.pop("href", None)  # Native build must never fetch a font CDN.
        font["mono"] = themes.FONTS[key]["mono"]
    files = {
        ROOT / "frontend/src/reference/themes.css": themes.build_css(),
        ROOT / "frontend/src/reference/appearance.json": json.dumps(manifest, indent=2, ensure_ascii=False) + "\n",
    }
    if args.font_licenses:
        packages = json.loads((ROOT / "frontend/package.json").read_text())["dependencies"]
        for package in packages:
            if package.startswith("@fontsource/"):
                license_file = ROOT / "frontend/node_modules" / package / "LICENSE"
                files[ROOT / "frontend/public/font-licenses" / (package.split("/")[1] + ".txt")] = license_file.read_text()
    for target, content in files.items():
        if args.check:
            if target.read_text(encoding="utf-8") != content:
                raise SystemExit("Desktop appearance assets drifted; run tests-parity/sync_appearance.py")
        else:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(content, encoding="utf-8")


if __name__ == "__main__":
    main()
