import numpy as np
from PIL import Image, ImageDraw, ImageFilter

W, H = 1800, 1125
Y, X = np.mgrid[0:H, 0:W].astype(np.float32)
u = X / (W - 1)
v = Y / (H - 1)

def lerp(a, b, t):
    t = np.clip(t, 0, 1)[..., None]
    return np.asarray(a, dtype=np.float32) * (1 - t) + np.asarray(b, dtype=np.float32) * t

# ---------- Sky ----------
sky = np.zeros((H, W, 3), dtype=np.float32)
stops = [
    (0.00, (5, 14, 38)),
    (0.26, (11, 42, 94)),
    (0.46, (18, 106, 150)),
    (0.58, (94, 178, 186)),
    (0.655, (255, 173, 112)),
]
for i in range(len(stops) - 1):
    t0, c0 = stops[i]
    t1, c1 = stops[i + 1]
    m = (v >= t0) & (v <= t1)
    k = (v - t0) / (t1 - t0)
    col = lerp(c0, c1, k)
    sky[m] = col[m]

# Sun glow
sun_cx, sun_cy = 0.73, 0.585
d = np.sqrt(((u - sun_cx) * 1.5) ** 2 + ((v - sun_cy) * 2.2) ** 2)
glow = np.exp(-(d * 5.2) ** 2)
sky = sky * (1 - glow[..., None] * 0.72) + np.array([255, 190, 120], dtype=np.float32) * glow[..., None] * 0.72
sun = np.clip(1.0 - np.sqrt(((u - sun_cx) * W / H * 1.0) ** 2 + ((v - sun_cy) * 1.0) ** 2) / 0.055, 0, 1) ** 0.55
sky = sky * (1 - sun[..., None] * 0.95) + np.array([255, 238, 196], dtype=np.float32) * sun[..., None] * 0.95

# Aurora bands
for amp, freq, phase, y0, wdt, color in [
    (0.055, 2.2, 0.4, 0.20, 0.030, (52, 235, 165)),
    (0.075, 1.6, 2.1, 0.31, 0.026, (40, 208, 232)),
    (0.045, 2.9, 4.0, 0.39, 0.022, (142, 105, 255)),
]:
    yc = y0 + amp * np.sin(freq * np.pi * u + phase) + 0.022 * np.sin(7.0 * u + phase * 2.0)
    band = np.exp(-((v - yc) / wdt) ** 2)
    band *= 0.55 + 0.45 * np.sin(4.5 * np.pi * u + phase) ** 2
    band *= np.clip((0.62 - v) * 3.0, 0, 1)
    sky = sky * (1 - band[..., None] * 0.55) + np.array(color, dtype=np.float32) * band[..., None] * 0.55

# ---------- Mountains ----------
def ridge(base, amp, freq, phase, sharp=1.0):
    r = base + amp * (np.sin(freq * np.pi * u + phase) * 0.6 + np.sin(freq * 2.37 * np.pi * u + phase * 1.7) * 0.28 + np.sin(freq * 5.1 * np.pi * u + phase * 0.6) * 0.12)
    return r

mountain_specs = [
    (0.61, 0.035, 2.1, 0.4, (23, 36, 78)),
    (0.655, 0.030, 3.2, 2.2, (18, 30, 66)),
    (0.70, 0.022, 4.4, 4.1, (12, 24, 52)),
]
for base, amp, freq, phase, color in mountain_specs:
    r = ridge(base, amp, freq, phase)
    mask = np.clip((v - r) * 420.0, 0, 1)
    shade = 0.82 + 0.18 * np.sin(17.0 * u + phase)
    col = np.array(color, dtype=np.float32)[None, None, :] * shade[..., None]
    sky = sky * (1 - mask[..., None]) + col * mask[..., None]

# ---------- Lake ----------
water_line = 0.70
water = np.zeros_like(sky)
depth = np.clip((v - water_line) / (1.0 - water_line), 0, 1)
water = lerp((22, 68, 104), (5, 18, 42), depth)
# Sun reflection
col_x = sun_cx + 0.02 * np.sin(depth * 42.0)
refl = np.exp(-((u - col_x) / (0.035 + 0.10 * depth)) ** 2)
refl *= np.exp(-depth * 3.2) * (0.65 + 0.35 * np.sin(depth * 160.0) ** 2)
water = water + np.array([255, 165, 90], dtype=np.float32) * refl[..., None] * 0.85
# Wave lines
wave = 0.5 + 0.5 * np.sin((u * 30 + depth * 65 + np.sin(depth * 30) * 0.8) * np.pi)
wave2 = 0.5 + 0.5 * np.sin((u * 19 - depth * 48) * np.pi + 1.3)
water = water + (wave * wave2)[..., None] * np.array([35, 80, 110], dtype=np.float32) * (0.35 + depth[..., None] * 0.3)
mask_water = np.clip((v - water_line) * 500.0, 0, 1)
sky = sky * (1 - mask_water[..., None]) + water * mask_water[..., None]

# ---------- Color chart at the bottom ----------
panel_y0 = H - 288
panel = np.zeros((H - panel_y0, W, 3), dtype=np.float32)
py = np.linspace(0, 1, H - panel_y0)[:, None]
panel[:] = lerp((14, 18, 28), (8, 10, 16), np.broadcast_to(py, (H - panel_y0, W)))[..., :3]

# Hue spectrum
h = np.linspace(0, 1, W)[None, :]
def hsv_simple(hh, s=0.9, vv=0.95):
    hh = (hh % 1.0) * 6.0
    i = np.floor(hh).astype(int) % 6
    f = hh - np.floor(hh)
    p = np.zeros_like(hh); q = vv * (1 - s * f); t = vv * (1 - s * (1 - f))
    r = np.choose(i, [vv, q, p, p, t, vv])
    g = np.choose(i, [t, vv, vv, q, p, p])
    b = np.choose(i, [p, p, t, vv, vv, q])
    return np.stack([r, g, b], axis=-1)

spec = hsv_simple(h)
spec_img = np.broadcast_to(spec[:, :, :] if spec.ndim == 3 else spec, (1, W, 3))

img = np.clip(sky, 0, 255)
img = img.astype(np.uint8)
pil = Image.fromarray(img, 'RGB')
base = np.array(pil).astype(np.float32)

panel_h = H - panel_y0
# Draw panel contents softly with numpy
# 1) Hue spectrum
y1, y2 = panel_y0 + 28, panel_y0 + 76
base[y1:y2, 60:W-60] = (spec * 255.0)[0][60:W-60]
# 2) Blue gradient cyan -> blue -> violet
y1, y2 = panel_y0 + 96, panel_y0 + 144
t = np.linspace(0, 1, W - 120)[None, :, None]
c0 = np.array([0, 210, 235], dtype=np.float32) / 255.0
c1 = np.array([18, 76, 220], dtype=np.float32) / 255.0
c2 = np.array([150, 58, 230], dtype=np.float32) / 255.0
mid = np.clip(t * 2, 0, 1); hi = np.clip(t * 2 - 1, 0, 1)
blue = c0 * (1 - mid) + c1 * mid
blue = blue * (1 - hi) + c2 * hi
base[y1:y2, 60:W-60] = blue * 255.0
# 3) Gray wedge
y1, y2 = panel_y0 + 164, panel_y0 + 212
grey = np.linspace(0, 255, W - 120)[None, :, None] * np.ones((1, 1, 3))
base[y1:y2, 60:W-60] = grey
# 4) Skin tones + primary colors as blocks
swatches = [
    (247, 204, 175), (224, 172, 139), (188, 128, 96), (122, 78, 58),
    (235, 60, 60), (240, 150, 40), (240, 218, 60), (60, 190, 92),
    (40, 190, 215), (55, 100, 240), (160, 74, 224), (25, 26, 32),
]
sx0, sw, gap, sy1, sy2 = 60, 118, 14, panel_y0 + 222, panel_y0 + 268
for i, col in enumerate(swatches):
    x0 = sx0 + i * (sw + gap)
    base[sy1:sy2, x0:x0+sw] = col

out = Image.fromarray(np.clip(base, 0, 255).astype(np.uint8), 'RGB')
out.save('assets/sample.png', optimize=True)
print('saved assets/sample.png', out.size)
