"""Theme plates: the picture that belongs to each appearance theme.

    python3 submission_strategy/jfr/web/plates.py [name …]     # rewrite static/plates/*.webp

Every plate is computed from a small model of a thing seen in a laboratory (a draining soap film,
nanobubbles under an atomic force microscope, tracked particles in a green laser…) with a fixed seed,
so the files can be made again. They are pictures for decoration, not data.

A developer tool: it needs numpy and Pillow, which the running app does not.
"""
import sys
from pathlib import Path

import numpy as np
from PIL import Image

OUT = Path(__file__).parent / "static" / "plates"
W, H = 1440, 810
Y, X = np.mgrid[0:H, 0:W].astype(float)


def noise(seed, size, stretch=1.0):
    """Smooth random field in −1…1 with features about `size` pixels across (periodic)."""
    rng = np.random.default_rng(seed)
    fy, fx = np.fft.fftfreq(H)[:, None], np.fft.fftfreq(W)[None, :]
    keep = np.exp(-((fx * stretch) ** 2 + fy ** 2) * (size * np.pi) ** 2 / 2)
    out = np.fft.ifft2(np.fft.fft2(rng.normal(size=(H, W))) * keep).real
    return np.clip(out / (2.6 * out.std()), -1, 1)


def fractal(seed, size, octaves=4, stretch=1.0):
    return sum(noise(seed + k, size / 2 ** k, stretch) / 2 ** k for k in range(octaves)) / 1.6


def warp(field, dx, dy):
    """Sample `field` at displaced positions (bilinear, edges held)."""
    x, y = np.clip(X + dx, 0, W - 1.001), np.clip(Y + dy, 0, H - 1.001)
    i, j = y.astype(int), x.astype(int)
    u, v = y - i, x - j
    return ((1 - u) * (1 - v) * field[i, j] + (1 - u) * v * field[i, j + 1]
            + u * (1 - v) * field[i + 1, j] + u * v * field[i + 1, j + 1])


def scale(t, *stops):
    """Colour scale: t in 0…1 through hex stops."""
    rgb = np.array([[int(s[k:k + 2], 16) for k in (1, 3, 5)] for s in stops], float)
    at = np.linspace(0, 1, len(stops))
    return np.stack([np.interp(t, at, rgb[:, c]) for c in range(3)], -1)


def srgb(linear):
    linear = np.clip(linear, 0, 1)
    return 255 * np.where(linear <= .0031308, 12.92 * linear, 1.055 * linear ** (1 / 2.4) - .055)


def film_colours(thickness, n=1.33):
    """Two-beam interference in a water film in air, white light, seen straight on (CIE 1931)."""
    lam = np.arange(390, 731, 5.0)
    g = lambda m, a, b: np.exp(-.5 * ((lam - m) * np.where(lam < m, a, b)) ** 2)       # noqa: E731
    xyz = np.stack([1.056 * g(599.8, .0264, .0323) + .362 * g(442, .0624, .0374) - .065 * g(501.1, .049, .0382),
                    .821 * g(568.8, .0213, .0247) + .286 * g(530.9, .0613, .0322),
                    1.217 * g(437, .0845, .0278) + .681 * g(459, .0385, .0725)])
    d = np.linspace(0, 1400, 1401)
    beam = np.sin(2 * np.pi * n * d[:, None] / lam) ** 2
    to_rgb = np.array([[3.2406, -1.5372, -.4986], [-.9689, 1.8758, .0415], [.0557, -.2040, 1.0570]])
    white = to_rgb @ xyz.sum(1)
    rgb = (beam @ xyz.T) @ to_rgb.T / white
    # Colours outside the screen's range are moved towards grey of the same brightness, not clipped.
    grey = (rgb @ [.2126, .7152, .0722])[:, None]
    chroma = rgb - grey
    room = np.where(chroma > 0, 1 - grey, grey) / np.maximum(np.abs(chroma), 1e-9)
    rgb = srgb((grey + chroma * np.minimum(.80, .92 * room.min(1, keepdims=True))) * .74)
    return np.stack([np.interp(thickness, d, rgb[:, c]) for c in range(3)], -1)


def film():
    """A vertical soap film draining: black film on top, thicker water below."""
    dx, dy = 420 * fractal(11, 420, 3), 330 * fractal(19, 340, 3)
    dx, dy = dx + 160 * warp(noise(31, 170), dx, dy), dy + 130 * warp(noise(37, 150), dx, dy)
    base = (Y / H) ** 1.15 * 720 + 70 + 210 * noise(3, 520)
    t = warp(base, dx, dy) + 60 * warp(noise(41, 120), dx, dy)
    return film_colours(np.clip(t, 25, 1390))


def caps(seed, count, smallest, largest, clear=1.15):
    """Non-overlapping circles, largest first: (x, y, radius)."""
    rng, out = np.random.default_rng(seed), []
    for r in sorted(smallest + (largest - smallest) * rng.random(count * 3) ** 3, reverse=True):
        for _ in range(40):
            x, y = rng.uniform(0, W), rng.uniform(0, H)
            if all((x - a) ** 2 + (y - b) ** 2 > (clear * (r + c)) ** 2 for a, b, c in out):
                out.append((x, y, r))
                break
        if len(out) >= count:
            break
    return out


def afm():
    """Surface nanobubbles on stepped graphite: flat spherical caps, shown as height."""
    steps = np.floor((X * .34 + Y * .94 + 60 * noise(2, 420)) / 215) * .085
    z = steps + .018 * noise(4, 5) + .03 * noise(8, 60)
    for x, y, r in caps(7, 95, 9, 74):
        q = ((X - x) ** 2 + (Y - y) ** 2) / r ** 2
        z = np.maximum(z, z + np.where(q < 1, (1 - q) * (.16 + r / 118), 0))
    z = z + .012 * np.repeat(np.random.default_rng(1).normal(size=(H, 1)), W, 1)
    gy, gx = np.gradient(z * 60)
    t = np.clip(.12 + z * .72 + .10 * (gx + gy), 0, 1)
    return scale(t, "#1c0904", "#5a2206", "#a2500c", "#dd9322", "#f8d77a", "#fffbe8")


def laser():
    """Particles tracked in a 532 nm sheet: points, defocused rings, short Brownian tracks."""
    rng = np.random.default_rng(12)
    sheet = np.exp(-((Y - H * .52 - .06 * (X - W / 2)) / 250) ** 2)
    light = .05 + .10 * sheet * (1 + .5 * noise(3, 160))
    for _ in range(170):
        x, y = rng.uniform(0, W), H * .52 + rng.normal() * 190
        b, s = rng.gamma(1.6, .30), rng.uniform(1.5, 3.4)
        x0, x1, y0, y1 = (int(np.clip(v, 0, m)) for v, m in
                          ((x - 60, W), (x + 60, W), (y - 60, H), (y + 60, H)))
        q = np.hypot(X[y0:y1, x0:x1] - x, Y[y0:y1, x0:x1] - y)
        ring = rng.uniform(9, 26) if rng.random() < .22 else 0
        light[y0:y1, x0:x1] += (b * .33 * np.exp(-((q - ring) / 2.4) ** 2) if ring
                                else b * (np.exp(-(q / s) ** 2) + .16 * np.exp(-q / 9)))
        if not ring and rng.random() < .5:
            path = np.cumsum(rng.normal(size=(26, 2)) * 3.4, 0)
            for (a, c), (d, e) in zip(path, path[1:]):
                for k in np.linspace(0, 1, 8):
                    i, j = int(y + c + k * (e - c)), int(x + a + k * (d - a))
                    if 0 <= i < H and 0 <= j < W:
                        light[i, j] = max(light[i, j], .55)
    light += .012 * rng.normal(size=(H, W))
    return scale(np.clip(light, 0, 1), "#03100c", "#053d28", "#08894f", "#2fe083", "#c4ffd9", "#ffffff")


def cryo():
    """A micrograph: vitreous ice, low contrast, dark particles with Fresnel fringes."""
    rng = np.random.default_rng(5)
    z = .60 + .10 * noise(3, 520) + .07 * noise(6, 3) + .05 * noise(9, 9)
    for x, y, r in caps(21, 70, 13, 46, 1.25):
        q = np.hypot(X - x, Y - y)
        z += -.24 * np.exp(-((q - r) / 3.0) ** 2) + .13 * np.exp(-((q - r - 6) / 3.4) ** 2)
        z += -.07 * (q < r)
    z += .02 * rng.normal(size=(H, W))
    return scale(np.clip(z, 0, 1), "#0d0f12", "#4b5158", "#8d949c", "#c9ced3", "#f4f6f7")


def litmus():
    """Litmus paper with a drop of base spreading through the fibres."""
    fibres = .5 * noise(3, 7, .12) + .5 * noise(8, 5, 6)
    q = np.hypot((X - W * .80) * .86, Y - H * .42) + 130 * fractal(4, 260, 4) + 24 * fibres
    t = 1 / (1 + np.exp((q - 330) / 42))
    front = np.exp(-((q - 372) / 20) ** 2)
    rgb = scale(np.clip(t, 0, 1), "#d8355a", "#c2407e", "#7f4bb0", "#3f55c4", "#2a48b8")
    return rgb * (1 + .11 * fibres[..., None]) * (1 - .22 * front[..., None])


def permanganate():
    """Permanganate crystals dissolving: plumes sinking through still water."""
    dx = 150 * fractal(9, 260, 4)
    c = np.zeros((H, W))
    for x, w, depth, k in ((.60, 60, .95, 1.2), (.74, 90, .80, 1.6), (.88, 55, 1.05, 1.1), (.44, 26, .55, .55), (.97, 80, .7, 1.1)):
        width = w * (.35 + 1.7 * (Y / H))
        c += k * np.exp(-((X + dx * (Y / H) ** .8 - x * W) / width) ** 2) * np.exp(-(Y / H / depth) ** 3)
    c += .5 * np.exp(-((H - Y) / 110) ** 2) * (1 + fractal(14, 200, 3))
    c *= 1 + .5 * fractal(23, 90, 3)
    return scale(1 - np.exp(-1.25 * np.clip(c, 0, None)), "#f1e3f4", "#d58fe0", "#a72fbd", "#6b0f86", "#33063f")


def copper():
    """Copper sulfate: crystal facets, each with its own tilt to the light."""
    rng = np.random.default_rng(8)
    n = 120
    px, py = rng.uniform(-60, W + 60, n), rng.uniform(-60, H + 60, n)
    near = np.full((2, H, W), 1e9)
    who = np.zeros((H, W), int)
    for k in range(n):
        d = np.abs(X - px[k]) * .8 + np.abs((Y - py[k]) * .62 + (X - px[k]) * .42) * 1.1
        closer = d < near[0]
        near[1] = np.where(closer, near[0], np.minimum(near[1], d))
        near[0] = np.where(closer, d, near[0])
        who[closer] = k
    ang = rng.uniform(0, 2 * np.pi, n)[who]
    tone = rng.uniform(.18, .72, n)[who] + ((X - px[who]) * np.cos(ang) + (Y - py[who]) * np.sin(ang)) / 520
    edge = np.exp(-(near[1] - near[0]) / 3.2)
    t = np.clip(tone + .30 * edge + .02 * noise(3, 4), 0, 1)
    return scale(t, "#04184a", "#0a3f9c", "#1470dc", "#57aef6", "#d6f0ff")


def chroma():
    """Ink on filter paper: rings carried outwards by the solvent."""
    fibres = .5 * noise(3, 6, .15) + .5 * noise(8, 5, 5)
    q = np.hypot(X - W * .77, Y - H * .50) * (1 + .13 * fractal(6, 240, 4)) + 9 * fibres
    rgb = np.ones((H, W, 3)) * np.array([247, 248, 246.]) * (1 + .022 * fibres[..., None])
    for r, w, colour, k in ((70, 46, "#1d2a55", .92), (165, 40, "#2358c8", .80), (246, 26, "#1aa3a0", .62),
                            (315, 34, "#e2b714", .60), (392, 22, "#e5633b", .55), (448, 12, "#b63a78", .42)):
        side = np.where(q < r, w * 1.5, w * .55)
        a = (k * np.exp(-((q - r) / side) ** 2))[..., None]
        rgb = rgb * (1 - a) + a * np.array([int(colour[i:i + 2], 16) for i in (1, 3, 5)]) * (rgb / 248)
    return rgb


PLATES = {f.__name__: f for f in (film, afm, laser, cryo, litmus, permanganate, copper, chroma)}

if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    for name in sys.argv[1:] or PLATES:
        image = Image.fromarray(np.clip(PLATES[name](), 0, 255).astype("uint8"))
        image.save(OUT / f"{name}.webp", quality=38 if name == "cryo" else 70, method=6)
        image.resize((320, 180), Image.LANCZOS).save(OUT / f"{name}-s.webp", quality=72, method=6)
        print(name, (OUT / f"{name}.webp").stat().st_size // 1024, "KB")
