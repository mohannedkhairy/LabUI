"""
LabUI appearance themes — colours and font sets, compiled to static/themes.css.

    python3 submission_strategy/jfr/web/themes.py        # rewrite static/themes.css

Every colour in the app resolves to a CSS variable, in two layers:

  * Semantic tokens used by the components and page stylesheets: --ground,
    --surface, --raised, --sunken, --ink, --ink-muted, --line, --signal (the
    accent) with --on-signal (text on it), --data (secondary), --live, … and
    --nav, --nav-ink, … for the navigation. One set for light mode, one for dark.
  * Tailwind ramps (`bg-brand-600`, `text-ink-400`, `dark:bg-ink-900`…) read
    --c-<name>-<step> as "R G B" channels, so utilities follow the theme and
    keep alpha modifiers (`bg-brand-500/20`). Ramps do not change with dark
    mode; templates pick a different step under `dark:` as Tailwind intends.

A theme also sets the corner radius and names its plate, the picture made by plates.py. It is chosen
with `<html data-palette="…">` and a font set with `<html data-font="…">`; _appearance.html sets
both before first paint. Colours are made in OKLCH, and text colours are moved lighter or darker until
they reach their contrast ratio on the surfaces they are used on (WCAG 2; tests/test_themes.py).

The desktop app keeps its own copy of the earlier themes in frontend/src/reference.

Stdlib only.
"""
from __future__ import annotations

import math
from pathlib import Path

OUT = Path(__file__).parent / "static" / "themes.css"
STEPS = [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950]


# ── Colour math (sRGB ↔ OKLab/OKLCH) ──────────────────────────────────────────

def _srgb_to_lin(c: float) -> float:
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def _lin_to_srgb(c: float) -> float:
    return 12.92 * c if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def hex_to_oklch(h: str) -> tuple[float, float, float]:
    h = h.lstrip("#")
    r, g, b = (_srgb_to_lin(int(h[i:i + 2], 16) / 255) for i in (0, 2, 4))
    l_ = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b) ** (1 / 3)
    m_ = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b) ** (1 / 3)
    s_ = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b) ** (1 / 3)
    L = 0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_
    a = 1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_
    bb = 0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_
    return L, math.hypot(a, bb), math.degrees(math.atan2(bb, a)) % 360


def _oklch_to_rgb(L: float, C: float, H: float) -> tuple[float, float, float]:
    a, b = C * math.cos(math.radians(H)), C * math.sin(math.radians(H))
    l_ = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m_ = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s_ = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3
    r = 4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_
    g = -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_
    bl = -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_
    return r, g, bl


def oklch(L: float, C: float, H: float) -> str:
    """OKLCH → #rrggbb, reducing chroma until the colour fits in sRGB."""
    L = min(max(L, 0.0), 1.0)
    for _ in range(40):
        r, g, b = _oklch_to_rgb(L, C, H)
        if all(-1e-4 <= v <= 1 + 1e-4 for v in (r, g, b)):
            break
        C *= 0.92
    r, g, b = (min(max(_lin_to_srgb(min(max(v, 0), 1)), 0), 1) for v in _oklch_to_rgb(L, C, H))
    return "#{:02x}{:02x}{:02x}".format(*(round(v * 255) for v in (r, g, b)))


def channels(hexc: str) -> str:
    h = hexc.lstrip("#")
    return " ".join(str(int(h[i:i + 2], 16)) for i in (0, 2, 4))


def rgba(hexc: str, alpha: float) -> str:
    return f"rgba({channels(hexc).replace(' ', ',')},{alpha})"


def luminance(hexc: str) -> float:
    h = hexc.lstrip("#")
    r, g, b = (_srgb_to_lin(int(h[i:i + 2], 16) / 255) for i in (0, 2, 4))
    return .2126 * r + .7152 * g + .0722 * b


def contrast(a: str, b: str) -> float:
    x, y = sorted((luminance(a), luminance(b)), reverse=True)
    return (x + .05) / (y + .05)


def readable(L: float, C: float, H: float, ratio: float, *grounds: str) -> str:
    """The colour nearest to L that reaches `ratio` on every one of `grounds`."""
    step = -.005 if luminance(grounds[0]) > .18 else .005
    while 0 < L < 1 and min(contrast(oklch(L, C, H), g) for g in grounds) < ratio:
        L += step
    return oklch(L, C, H)


# Lightness per ramp step, light → dark; chroma tapers at both ends.
_RAMP_L = {50: .975, 100: .945, 200: .89, 300: .815, 400: .725, 500: .64,
           600: .555, 700: .475, 800: .395, 900: .325, 950: .235}
_RAMP_C = {50: .22, 100: .38, 200: .62, 300: .85, 400: 1.0, 500: 1.0,
           600: .95, 700: .85, 800: .72, 900: .58, 950: .45}


def ramp(base_hex: str, chroma: float | None = None) -> dict[int, str]:
    _, C, H = hex_to_oklch(base_hex)
    C = C if chroma is None else chroma
    return {s: oklch(_RAMP_L[s], C * _RAMP_C[s], H) for s in STEPS}


def neutral_ramp(hue: float, chroma: float) -> dict[int, str]:
    Ls = {50: .982, 100: .955, 200: .905, 300: .82, 400: .68, 500: .54,
          600: .43, 700: .35, 800: .265, 900: .205, 950: .155}
    return {s: oklch(Ls[s], chroma * (1.6 if 300 <= s <= 700 else 1.0), hue) for s in STEPS}


# ── Themes ────────────────────────────────────────────────────────────────────
# Each theme is taken from something seen in the laboratory. nav = the colour of the navigation
# (None: the same paper as the page); mark = the marker beside the open page; signal = the accent;
# data = the secondary colour; neutral = (hue, chroma) of the greys; ground = lightness of the page;
# corners = radius of cards and of controls, in px.

PALETTES: dict[str, dict] = {
    "film":         {"label": "Soap film",       "blurb": "Interference colours on deep petrol", "plate": "film",
                     "nav": "#0a2a32", "mark": "#f4cf4e", "signal": "#b8226f", "data": "#0b7780", "live": "#5f8a12",
                     "neutral": (205, .007), "ground": .948, "corners": (14, 9)},
    "afm":          {"label": "Nanobubbles",     "blurb": "The gold height scale of an AFM", "plate": "afm",
                     "nav": "#2b1006", "mark": "#f3ac34", "signal": "#a04a04", "data": "#566a10", "live": "#7a8a12",
                     "neutral": (68, .010), "ground": .942, "corners": (5, 4)},
    "laser":        {"label": "Green laser",     "blurb": "Tracked particles at 532 nm", "plate": "laser",
                     "nav": "#03190f", "mark": "#33e58a", "signal": "#08743f", "data": "#3457b4", "live": "#4c9a1a",
                     "neutral": (160, .006), "ground": .950, "corners": (9, 6)},
    "cryo":         {"label": "Micrograph",      "blurb": "Black, white and square", "plate": "cryo",
                     "nav": "#14171a", "mark": "#ffffff", "signal": "#1c2025", "data": "#41637a", "live": "#6f8a2a",
                     "neutral": (250, .003), "ground": .945, "corners": (0, 0)},
    "litmus":       {"label": "Litmus",          "blurb": "Acid red against alkaline blue", "plate": "litmus",
                     "nav": "#8a1a3a", "mark": "#a9c1ff", "signal": "#2746b8", "data": "#b02550", "live": "#6d8b14",
                     "neutral": (355, .008), "ground": .950, "corners": (20, 14)},
    "permanganate": {"label": "Permanganate",    "blurb": "Violet sinking through water", "plate": "permanganate",
                     "nav": "#380a47", "mark": "#ef9ff7", "signal": "#8a1da4", "data": "#0d766a", "live": "#6d8b14",
                     "neutral": (315, .008), "ground": .948, "corners": (12, 8)},
    "copper":       {"label": "Copper sulfate",  "blurb": "Crystal blue, sharp facets", "plate": "copper",
                     "nav": "#08348a", "mark": "#a5dcff", "signal": "#0b5bcb", "data": "#0b776d", "live": "#5f8a12",
                     "neutral": (248, .010), "ground": .948, "corners": (7, 5)},
    "chroma":       {"label": "Filter paper",    "blurb": "White, quiet, ink in rings", "plate": "chroma",
                     "nav": None, "mark": "#2358c8", "signal": "#0b7371", "data": "#a8336d", "live": "#6d8b14",
                     "neutral": (200, .002), "ground": .972, "corners": (10, 8)},
    "bench":        {"label": "Bench",           "blurb": "The earlier look: warm paper, vermillion", "plate": None,
                     "nav": None, "mark": "#de4b2c", "signal": "#de4b2c", "data": "#0e7c6e", "live": "#8fa31e",
                     "neutral": (75, .012), "ground": .935, "corners": (10, 6)},
}
DEFAULT_PALETTE = "film"

# Bench keeps its hand-tuned values, with darker text on buttons and labels.
_BENCH_RAMPS = {
    "ink":   ["#faf7f1", "#f1ebe1", "#e3dacb", "#c8bca8", "#9a9184", "#6e675d",
              "#4e4941", "#3a352e", "#262320", "#1a1815", "#100f0d"],
    "brand": ["#fdf0ec", "#fbddd4", "#f7bcab", "#f1937a", "#e96a48", "#de4b2c",
              "#c33a1e", "#9e2d17", "#7a2413", "#5c1c10", "#35100a"],
    "data":  ["#e6f5f2", "#c3e8e2", "#8fd4c9", "#55bcae", "#26a094", "#0e7c6e",
              "#0a6459", "#095047", "#0a3f39", "#08322e", "#041e1b"],
    "live":  ["#f7fae4", "#edf3c3", "#dde78d", "#c8d84f", "#b0c42c", "#8fa31e",
              "#6f8017", "#556214", "#434d15", "#394115", "#1d2306"],
}
_BENCH_LIGHT = {
    "ground": "#efeae1", "surface": "#fbf8f3", "raised": "#ffffff", "sunken": "#f4efe6",
    "stock": "#f4e7cd", "stock-line": "#ddcaa4", "ink": "#171512", "ink-muted": "#635c52",
    "ink-faint": "#6d665b", "line": "#e6dece", "line-firm": "#d3c8b6", "signal": "#c9401f",
    "signal-ink": "#9e2d17", "signal-wash": "#fdf0ec", "data": "#0e7c6e", "data-wash": "#e6f5f2",
    "live": "#8fa31e", "live-wash": "#f7fae4", "warn": "#b8791b", "danger": "#c0392b",
    "grid": "rgba(23,21,18,0.055)",
}
_BENCH_DARK = {
    "ground": "#0c0b0a", "surface": "#141210", "raised": "#1c1a16", "sunken": "#171512",
    "stock": "#241f17", "stock-line": "#453b28", "ink": "#f2ece2", "ink-muted": "#a79e90",
    "ink-faint": "#8f8678", "line": "#2b2721", "line-firm": "#3c362d", "signal": "#ff6a45",
    "signal-ink": "#ff8f73", "signal-wash": "#2a1611", "data": "#2fbfac", "data-wash": "#0c2723",
    "live": "#c6db3a", "live-wash": "#232709", "warn": "#e3a53d", "danger": "#e8695c",
    "grid": "rgba(242,236,226,0.05)",
}


def _navigation(p: dict, sem: dict, dark: bool) -> dict:
    if not p["nav"]:
        return {"nav": sem["surface"], "nav-ink": sem["ink"], "nav-muted": sem["ink-muted"],
                "nav-line": sem["line"], "nav-on": sem["raised"], "nav-mark": sem["signal"],
                "nav-ok": sem["data"], "on-mark": sem["on-signal"]}
    L, C, H = hex_to_oklch(p["nav"])
    if dark:
        L, C = min(L, .235), C * .72
    nav, on = oklch(L, C, H), oklch(L + .085, C * 1.05, H)
    return {"nav": nav, "nav-ink": oklch(.975, min(C, .02), H),
            "nav-muted": readable(.80, min(C, .05), H, 4.6, nav, on),
            "nav-line": oklch(L + .075, C * .9, H), "nav-on": on, "nav-mark": p["mark"],
            "nav-ok": readable(.80, .12, 165, 4.6, nav, on), "on-mark": oklch(.17, min(C, .05), H)}


def _palette_tokens(key: str) -> tuple[dict, dict, dict]:
    """→ (ramps, light semantic tokens, dark semantic tokens)."""
    p = PALETTES[key]
    if key == "bench":
        ramps, light, dark = _BENCH_RAMPS, dict(_BENCH_LIGHT), dict(_BENCH_DARK)
    else:
        nh, nc = p["neutral"]
        (sL, sC, sH), (dL, dC, dH), (lL, lC, lH) = (hex_to_oklch(p[k]) for k in ("signal", "data", "live"))
        n = lambda L, c=nc: oklch(L, c, nh)                       # noqa: E731
        ramps = {"ink": neutral_ramp(nh, nc), "brand": ramp(p["signal"]), "data": ramp(p["data"]),
                 "live": ramp(p["live"])}
        g = p["ground"]
        light = {
            "ground": n(g), "surface": n(g + .016), "raised": "#ffffff", "sunken": n(g + .004),
            "stock": oklch(.945, min(sC, .1) * .35, sH), "stock-line": oklch(.86, min(sC, .1) * .5, sH),
            "ink": n(.22, nc * 2), "ink-muted": readable(.47, nc * 2, nh, 5.6, n(g)),
            "ink-faint": readable(.55, nc * 2, nh, 4.5, n(g)),
            "line": n(g - .048), "line-firm": n(g - .125),
            "signal": p["signal"], "signal-wash": oklch(.955, sC * .22, sH),
            "data-wash": oklch(.955, dC * .25, dH), "live-wash": oklch(.96, lC * .25, lH),
        }
        light["signal-ink"] = readable(sL, sC, sH, 5, light["ground"], light["signal-wash"])
        light["data"] = readable(dL, dC, dH, 4.6, light["ground"], light["data-wash"])
        light["live"] = readable(lL, lC, lH, 4.5, light["ground"], light["live-wash"])
        # A near-black accent cannot simply be lightened into a dark-mode accent; it becomes white.
        dark_sig = "#f1f3f5" if sL < .35 and sC < .03 else oklch(max(sL, .72), sC, sH)
        dark = {
            "ground": n(.188, nc * 1.6), "surface": n(.215, nc * 1.6), "raised": n(.248, nc * 1.7),
            "sunken": n(.220, nc * 1.6),
            "stock": oklch(.27, min(sC, .1) * .4, sH), "stock-line": oklch(.36, min(sC, .1) * .5, sH),
            "ink": n(.955), "line": n(.315, nc * 1.6), "line-firm": n(.405, nc * 1.6),
            "signal": dark_sig, "signal-wash": oklch(.29, sC * .40, sH),
            "data-wash": oklch(.28, dC * .40, dH), "live-wash": oklch(.28, lC * .35, lH),
        }
        dark["ink-muted"] = readable(.76, nc * 1.6, nh, 6, dark["raised"])
        dark["ink-faint"] = readable(.66, nc * 1.6, nh, 4.5, dark["raised"])
        dark["signal-ink"] = readable(.78, sC * .85, sH, 5, dark["raised"], dark["signal-wash"])
        dark["data"] = readable(.76, dC, dH, 4.6, dark["raised"], dark["data-wash"])
        dark["live"] = readable(.82, lC, lH, 4.6, dark["raised"], dark["live-wash"])
    for sem, is_dark in ((light, False), (dark, True)):
        lit = contrast("#ffffff", sem["signal"]) >= 4.5
        sem["on-signal"] = "#ffffff" if lit else oklch(.17, min(hex_to_oklch(sem["signal"])[1], .05),
                                                       hex_to_oklch(sem["signal"])[2])
        # Pressed and hovered accent: away from its own text, so the label stays readable.
        L, C, H = hex_to_oklch(sem["signal"])
        sem["signal-deep"] = oklch(L - .07 if lit else L + .06, C, H)
        for name, L, C, H in (("warn", .55 if not is_dark else .80, .12, 72), ("danger", .53 if not is_dark else .74, .19 if not is_dark else .14, 25)):
            sem[name] = readable(L, C, H, 4.8, sem["raised"] if is_dark else sem["ground"])
        sem["ok"] = sem["data"]
        sem["live"] = readable(*hex_to_oklch(sem["live"]), 4.5, sem["live-wash"], sem["raised" if is_dark else "ground"])
        sem["grid"] = rgba(sem["ink"], .05)
        sem.update(_navigation(p, sem, is_dark))
        sem["shade"] = "rgba(0,0,0,.55)" if is_dark else rgba(oklch(.25, .03, p["neutral"][0]), .20)
    return ramps, light, dark


# ── Font sets ─────────────────────────────────────────────────────────────────
# The files are in static/fonts and their @font-face rules in static/fonts.css (see static/fonts/README.md).
# A browser downloads only the files a page uses. `width` is the font-stretch of headings,
# `weight` their weight, `tight` their letter spacing.

FONTS: dict[str, dict] = {
    "workbench": {
        "label": "Workbench", "blurb": "Bricolage Grotesque with Hanken Grotesk",
        "sans": "'Hanken Grotesk', system-ui, sans-serif", "display": "'Bricolage Grotesque', system-ui, sans-serif",
        "mono": "'Spline Sans Mono', ui-monospace, monospace", "weight": 650, "tight": "-.022em"},
    "instrument": {
        "label": "Instrument", "blurb": "Archivo, wide in headings, with Martian Mono",
        "sans": "'Archivo', system-ui, sans-serif", "display": "'Archivo', system-ui, sans-serif",
        "mono": "'Martian Mono', ui-monospace, monospace", "weight": 640, "width": "122%", "tight": "-.02em"},
    "journal": {
        "label": "Journal", "blurb": "Source Serif, Sans and Code; full Greek",
        "sans": "'Source Sans 3', system-ui, sans-serif", "display": "'Source Serif 4', Georgia, serif",
        "mono": "'Source Code Pro', ui-monospace, monospace", "weight": 600, "tight": "-.015em"},
    "reading": {
        "label": "Reading room", "blurb": "Newsreader with Figtree",
        "sans": "'Figtree', system-ui, sans-serif", "display": "'Newsreader', Georgia, serif",
        "mono": "'Source Code Pro', ui-monospace, monospace", "weight": 500, "tight": "-.02em"},
    "plex": {
        "label": "Plex", "blurb": "IBM Plex Sans and Mono; Greek included",
        "sans": "'IBM Plex Sans', system-ui, sans-serif", "display": "'IBM Plex Sans', system-ui, sans-serif",
        "mono": "'IBM Plex Mono', ui-monospace, monospace", "weight": 600, "tight": "-.02em"},
    "readable": {
        "label": "Readable", "blurb": "Atkinson Hyperlegible, made for low vision",
        "sans": "'Atkinson Hyperlegible Next', system-ui, sans-serif",
        "display": "'Atkinson Hyperlegible Next', system-ui, sans-serif",
        "mono": "'Atkinson Hyperlegible Mono', ui-monospace, monospace", "weight": 700, "tight": "-.01em"},
    "editorial": {
        "label": "Editorial", "blurb": "The earlier set: Fraunces with Public Sans",
        "sans": "'Public Sans', system-ui, sans-serif", "display": "'Fraunces', Georgia, serif",
        "mono": "'JetBrains Mono', ui-monospace, monospace", "weight": 500, "tight": "-.015em"},
    "system": {
        "label": "System", "blurb": "The fonts of this device; nothing to download",
        "sans": "system-ui, -apple-system, 'Segoe UI', sans-serif", "display": "system-ui, -apple-system, 'Segoe UI', sans-serif",
        "mono": "ui-monospace, 'SF Mono', Menlo, Consolas, monospace", "weight": 650, "tight": "-.02em"},
}
DEFAULT_FONT = "workbench"


# ── CSS emission ──────────────────────────────────────────────────────────────

def _decls(ramps: dict, sem: dict | None) -> str:
    out = []
    for name, r in ramps.items():
        vals = r if isinstance(r, list) else [r[s] for s in STEPS]
        out += [f"--c-{name}-{s}:{channels(v)}" for s, v in zip(STEPS, vals)]
    if sem:
        out += [f"--{k}:{v}" for k, v in sem.items()]
    return ";".join(out)


def _shape(p: dict) -> str:
    card, control = p["corners"]
    plate = f'url("/static/plates/{p["plate"]}.webp")' if p["plate"] else "none"
    return f";--radius:{card}px;--radius-sm:{control}px;--plate:{plate}"


def _font_decls(f: dict) -> str:
    return (f'--font-sans:{f["sans"]};--font-display:{f["display"]};--font-mono:{f["mono"]};'
            f'--display-weight:{f["weight"]};--display-width:{f.get("width", "100%")};--display-tight:{f["tight"]}')


def build_css() -> str:
    parts = ["/* Generated by submission_strategy/jfr/web/themes.py — do not edit by hand. */"]
    for key, p in PALETTES.items():
        ramps, light, dark = _palette_tokens(key)
        # html[data-palette] (0,1,1) beats html.dark (0,1,1) by source order;
        # html.dark[data-palette] (0,2,1) beats both.
        first = key == DEFAULT_PALETTE
        parts.append(f'{":root" if first else f"""html[data-palette="{key}"]"""}{{{_decls(ramps, light)}{_shape(p)}}}')
        parts.append(f'{"html.dark" if first else f"""html.dark[data-palette="{key}"]"""}{{{_decls({}, dark)}}}')
    for key, f in FONTS.items():
        parts.append(f'{":root" if key == DEFAULT_FONT else f"""html[data-font="{key}"]"""}{{{_font_decls(f)}}}')
    return "\n".join(parts) + "\n"


def manifest() -> dict:
    """What the appearance page and the scripts need: names, sample colours, font families."""
    keep = ("ground", "raised", "line", "ink", "ink-faint", "signal", "on-signal", "data", "nav", "nav-ink", "nav-muted", "nav-on", "nav-mark")
    pals = {}
    for key, p in PALETTES.items():
        _, light, dark = _palette_tokens(key)
        pals[key] = {"label": p["label"], "blurb": p["blurb"], "plate": p["plate"], "corners": p["corners"],
                     "light": {k: light[k] for k in keep}, "dark": {k: dark[k] for k in keep}}
    return {"palettes": pals, "fonts": {k: dict(f) for k, f in FONTS.items()},
            "defaults": {"palette": DEFAULT_PALETTE, "font": DEFAULT_FONT}}


if __name__ == "__main__":
    css = build_css()
    OUT.write_text(css, encoding="utf-8")
    print(f"{OUT} — {len(PALETTES)} themes, {len(FONTS)} font sets, {len(css):,} bytes")
