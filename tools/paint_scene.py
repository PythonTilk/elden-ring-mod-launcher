"""Paints the launcher's background: a lake valley at dusk.

Writes two pictures that belong together. `scene-dusk.jpg` is the valley
without the ring's light. `scene-light.jpg` holds only that light, and the
launcher adds it on top once everything is ready.

Run with: python3 tools/paint_scene.py  (needs numpy and Pillow)
"""

from pathlib import Path

import numpy as np
from PIL import Image

W, H = 1920, 1200
# Where the launcher draws the ring. Keep in step with FOCUS in src/scene.rs.
FX, FY = 0.36, 0.36
HORIZON = 0.70
rng = np.random.default_rng(7)

y, x = np.mgrid[0:H, 0:W].astype(np.float32)
u, v = x / W, y / H
aspect = W / H


def noise1(freq, octaves, seed, n=W):
    """Smooth 1D noise in about -1..1."""
    r = np.random.default_rng(seed)
    out, amp = np.zeros(n), 1.0
    t = np.linspace(0, 1, n)
    for _ in range(octaves):
        points = r.uniform(-1, 1, int(freq) + 3)
        pos = t * freq
        i = pos.astype(int)
        f = pos - i
        f = f * f * (3 - 2 * f)
        out += amp * (points[i] * (1 - f) + points[i + 1] * f)
        amp *= 0.5
        freq *= 2.1
    return out / 1.9


def noise2(fx, fy, octaves, seed):
    """Smooth 2D noise in about 0..1, stretched to look like drifting mist."""
    r = np.random.default_rng(seed)
    out, amp, total = np.zeros((H, W), np.float32), 1.0, 0.0
    for _ in range(octaves):
        gx, gy = int(fx) + 3, int(fy) + 3
        grid = r.uniform(0, 1, (gy, gx)).astype(np.float32)
        px, py = u * fx, v * fy
        ix, iy = px.astype(int), py.astype(int)
        tx, ty = px - ix, py - iy
        tx, ty = tx * tx * (3 - 2 * tx), ty * ty * (3 - 2 * ty)
        top = grid[iy, ix] * (1 - tx) + grid[iy, ix + 1] * tx
        low = grid[iy + 1, ix] * (1 - tx) + grid[iy + 1, ix + 1] * tx
        out += amp * (top * (1 - ty) + low * ty)
        total += amp
        amp *= 0.5
        fx, fy = fx * 2.1, fy * 2.1
    return out / total


def color(hex_code):
    return np.array([int(hex_code[i : i + 2], 16) / 255 for i in (0, 2, 4)], np.float32)


def mix(a, b, t):
    return a * (1 - t[..., None]) + b * t[..., None]


def smooth(edge0, edge1, value):
    t = np.clip((value - edge0) / (edge1 - edge0), 0, 1)
    return t * t * (3 - 2 * t)


GOLD = color("F3C86E")
AMBER = color("C9853A")
dist = np.hypot((u - FX) * aspect, v - FY)

# Sky: ink above, a cold teal glow towards the horizon.
dusk = mix(color("08131C"), color("2C5560"), smooth(0.0, HORIZON, v) ** 1.3)
clouds = noise2(2.2, 9, 6, 1)
band = smooth(0.42, 0.78, clouds) * smooth(0.02, 0.35, v)
dusk = mix(dusk, color("3D6A72"), band * 0.34)
stars = rng.random((H, W)) > 0.99965
dusk += (stars * rng.uniform(0.2, 0.75, (H, W)) * (1 - smooth(0.1, 0.42, v)))[..., None]

# Light in the air: a wide halo, broken up by the clouds, and faint rays.
angle = np.arctan2(v - FY, (u - FX) * aspect)
ray_noise = np.interp(angle, np.linspace(-np.pi, np.pi, W), noise1(34, 2, 5))
rays = np.clip(0.62 + 0.55 * ray_noise, 0, 1.4)
halo = np.exp(-dist * 3.6) * 0.72 + np.exp(-((dist / 0.17) ** 2)) * 0.16
# The rays start outside the ring, so they do not meet in one point.
halo += np.exp(-dist * 1.9) * 0.30 * (0.55 + (rays - 0.55) * smooth(0.14, 0.42, dist))
halo *= 0.70 + 0.62 * band
light = halo[..., None] * (GOLD * 0.62 + AMBER * 0.38)

# Ridges, from far and misty to near and dark.
ridges = [
    # base height, roughness, detail, colour, share of light that comes through
    (0.545, 0.085, 5, "2F5862", 0.62),
    (0.600, 0.075, 6, "234753", 0.36),
    (0.648, 0.055, 8, "183641", 0.17),
]
for index, (base, rough, detail, tone, through) in enumerate(ridges):
    height = base - rough * (0.35 + noise1(detail, 7, 20 + index))
    # A pass below the ring lets its light reach the lake.
    height += 0.045 * np.exp(-(((np.arange(W) / W - FX) / 0.10) ** 2))
    inside = smooth(-0.0009, 0.0009, v - height[None, :])
    depth = np.clip((v - height[None, :]) / (HORIZON - height[None, :] + 1e-3), 0, 1)
    mist = smooth(0.15, 1.0, depth) * (0.55 + 0.5 * noise2(3, 10, 4, 40 + index))
    body = mix(np.broadcast_to(color(tone), dusk.shape), color("4C7C82"), mist * 0.55)
    dusk = mix(dusk, body, inside)
    # Smoothed, or every small bump would cast its own streak of light.
    window = np.hanning(121)
    padded = np.pad(np.gradient(height), 60, mode="edge")
    slope = np.convolve(padded, window / window.sum(), mode="valid") * W / aspect
    towards = np.sign(np.arange(W) / W - FX)
    facing = np.clip(0.45 + slope * towards * 0.9, 0, 1)[None, :]
    rim = np.exp(-np.clip(v - height[None, :], 0, 1) * 150) * facing
    near = np.exp(-np.abs(u - FX) * 3.4)
    lit = (rim * 0.62 + mist * 0.40) * near
    body_light = lit[..., None] * (GOLD * 0.7 + AMBER * 0.3) * (0.55 + through)
    light = light * (1 - inside[..., None] * (1 - through * 0.55)) + body_light * inside[..., None]

# The lake mirrors everything above it, with ripples that grow towards us.
row = int(HORIZON * H)
down = (np.arange(row, H) - row) / (H - row)
ripple = noise2(5, 150, 3, 77)[row:]
shift = ((ripple - 0.5) * 90 * down[:, None] ** 0.8).astype(int)
source = np.clip(row - 1 - (down * (H - row) * 1.55).astype(int), 0, row - 1)
cols = np.clip(np.arange(W)[None, :] + shift, 0, W - 1)
mirror = lambda image: image[source[:, None], cols]
fade = (1 - smooth(0.0, 1.0, down))[:, None, None]
dusk[row:] = mirror(dusk) * (0.62 * fade + 0.14) + color("0A1820") * (0.55 - 0.25 * fade)
spread = 0.035 + 0.11 * down[:, None]
path = np.exp(-(((u[row:] - FX) / spread) ** 2)) * smooth(0.46, 0.80, ripple)
glitter = path * (0.85 - 0.6 * down[:, None])
light[row:] = mirror(light) * (0.42 * fade + 0.05) + glitter[..., None] * GOLD * 0.55

# Mist on the waterline ties the shore and the lake together.
shore = np.exp(-(((v - HORIZON) / 0.022) ** 2)) * (0.5 + 0.7 * noise2(4, 14, 4, 90))
dusk = mix(dusk, color("55868A"), np.clip(shore * 0.42, 0, 1))
light += (shore * 0.34 * np.exp(-np.abs(u - FX) * 3.0))[..., None] * GOLD

# Fine grain hides banding in the dark gradients.
grain = rng.normal(0, 0.006, (H, W, 1)).astype(np.float32)
assets = Path(__file__).parent.parent / "assets"
for name, image in [("scene-dusk", dusk + grain), ("scene-light", light + grain * 0.5)]:
    pixels = (np.clip(image, 0, 1) * 255 + 0.5).astype(np.uint8)
    Image.fromarray(pixels).save(assets / f"{name}.jpg", quality=86, optimize=True)
