# Vẽ các ảnh nền của trang khởi động. Ảnh do mã này tự sinh, không dùng ảnh của ai khác.
#   python3 tools-src/make-backgrounds.py      (cần numpy, opencv-python)
import numpy as np, cv2, os
W, H = 2560, 1440
OUT = os.path.join(os.path.dirname(__file__), "..", "assets", "nen")
X = np.arange(W, dtype=np.float32)
Y = np.arange(H, dtype=np.float32)[:, None]
hexc = lambda s: np.array([int(s[i:i + 2], 16) for i in (5, 3, 1)], np.float32)  # BGR


def noise1(rng, scale, octaves=5, fall=.5):
    out, amp = np.zeros(W, np.float32), 1.0
    for _ in range(octaves):
        n = int(W / scale) + 4
        p = rng.random(n).astype(np.float32) * 2 - 1
        t = X / scale
        i = t.astype(int)
        f = t - i
        f = f * f * (3 - 2 * f)
        out += amp * (p[i] * (1 - f) + p[i + 1] * f)
        amp *= fall
        scale = max(scale / 2, 2)
    return out


def noise2(rng, scale, octaves=4):
    out, amp = np.zeros((H, W), np.float32), 1.0
    for _ in range(octaves):
        a = rng.random((int(H / scale) + 3, int(W / scale) + 3)).astype(np.float32) * 2 - 1
        out += amp * cv2.resize(a, (W, H), interpolation=cv2.INTER_CUBIC)
        amp *= .5
        scale = max(scale / 2, 2)
    return out


def sky(stops):
    ys = np.array([s[0] for s in stops]) * H
    cs = np.stack([hexc(s[1]) for s in stops])
    col = np.stack([np.interp(Y[:, 0], ys, cs[:, c]) for c in range(3)], 1).astype(np.float32)
    return np.repeat(col[:, None], W, 1)


def glow(img, x, y, r, color, k):
    d = np.hypot(X[None] - x, Y - y) / r
    a = (np.exp(-d * d * 2.2) * .55 + .45 / (1 + d * d * 9)) * k
    img += (hexc(color) - img) * a[..., None]


def disc(img, x, y, r, color, soft=1.5, k=1.):
    a = np.clip((r - np.hypot(X[None] - x, Y - y)) / soft + .5, 0, 1) * k
    img += (hexc(color) - img) * a[..., None]


def layer(img, ridge, top, bottom, depth, tex=None, mist=None, mistk=0.):
    """Tô phần dưới đường sống núi, đậm ở đỉnh và nhạt dần vào sương ở chân."""
    a = np.clip(Y - ridge[None] + .5, 0, 1)
    # đo độ sâu từ đường sống núi đã làm trơn, nếu không mỗi răng cưa sẽ kéo thành một sọc dọc
    t = np.clip((Y - cv2.GaussianBlur(ridge[None], (0, 0), 42)) / depth, 0, 1)
    c = hexc(top) * (1 - t[..., None]) + hexc(bottom) * t[..., None]
    if tex is not None:
        c = c * (1 + tex[..., None])
    if mist is not None:
        m = np.clip(t, 0, 1) ** 1.6 * mistk
        c = c * (1 - m[..., None]) + hexc(mist) * m[..., None]
    img += (c - img) * a[..., None]


def karst(rng, base, count, hmin, hmax, wmin, wmax, lo=-.05, hi=1.05, gap=None):
    """Đảo đá vôi: sườn dựng đứng, đỉnh tròn, nhiều ngọn chồng lên nhau."""
    h = np.zeros(W, np.float32)
    xs = np.sort(rng.uniform(lo, hi, count)) * W
    for x in xs:
        if gap and gap[0] * W < x < gap[1] * W:
            continue
        ht, w = rng.uniform(hmin, hmax), rng.uniform(wmin, wmax)
        for _ in range(rng.integers(2, 5)):
            dx, k = rng.normal(0, w * .75), rng.uniform(.45, 1)
            p = rng.uniform(2.8, 4.6)
            u = (X - x - dx) * (1 + .25 * rng.normal() * np.sign(X - x - dx))
            h = np.maximum(h, ht * k * np.exp(-np.abs(u / (w * k)) ** p))
    rough = noise1(rng, 46, 6, .58) * .022 + noise1(rng, 9, 3) * .006
    h = h * (1 + rough * 2.2) + np.where(h > 4, noise1(rng, 5, 2) * 1.6, 0)
    return base - np.maximum(h, 0)


def water(img, y0, rng, tint, k, amp=5., shine=None):
    """Mặt nước: soi ngược phần trên, nhoè theo chiều dọc và gợn sóng theo phối cảnh."""
    n = H - y0
    src = img[max(0, y0 - n):y0][::-1].copy()
    if src.shape[0] < n:
        src = np.vstack([src, np.repeat(src[-1:], n - src.shape[0], 0)])
    src = cv2.GaussianBlur(src, (0, 0), sigmaX=2.2, sigmaY=13)
    d = np.linspace(0, 1, n, dtype=np.float32)[:, None]
    q = noise2(rng, 64, 4)[:n]
    q = cv2.resize(q, (W // 5, n), interpolation=cv2.INTER_AREA)
    rows = (np.log1p(d * 60) / np.log(61) * (n - 1)).astype(int)[:, 0]
    q = cv2.resize(q[rows], (W, n), interpolation=cv2.INTER_CUBIC)
    mx = np.repeat(X[None], n, 0) + q * amp * (1 + 9 * d)
    my = np.repeat(np.arange(n, dtype=np.float32)[:, None], W, 1) * .92 + q * amp * (1 + 5 * d)
    r = cv2.remap(src, mx, np.clip(my, 0, n - 1), cv2.INTER_LINEAR, borderMode=cv2.BORDER_REFLECT)
    r = r * (1 - k * (.35 + .65 * d[..., None])) + hexc(tint) * k * (.35 + .65 * d[..., None])
    r *= 1 + (q * .05 * (.3 + d))[..., None]
    if shine:
        x, color, s = shine
        w = 34 + 300 * d
        fine = rng.random((n // 3 + 1, W // 26)).astype(np.float32)
        fine = cv2.resize(fine, (W, n // 3 + 1), interpolation=cv2.INTER_CUBIC)[(np.log1p(d * 14) / np.log(15) * (n // 3)).astype(int)[:, 0]]
        fine = cv2.GaussianBlur(fine, (0, 0), sigmaX=3, sigmaY=.8)
        g = np.exp(-((X[None] - x) / w) ** 2) * np.clip((fine - .5) * 5, 0, 1) * s * (1 - .75 * d)
        r += (hexc(color) - r) * np.clip(g, 0, 1)[..., None]
    img[y0:] = r


def boat(img, x, y, s, hull, sail, lamp=None):
    p = lambda pts: (np.array(pts, np.float32) * s + [x, y])
    def poly(pts, c, k=1.):
        m = np.zeros((H, W), np.uint8)
        cv2.fillPoly(m, [np.round(p(pts) * 16).astype(np.int32)], 255, cv2.LINE_AA, 4)
        img[:] = img + (hexc(c) - img) * (m[..., None] / 255. * k)
    for ox, h, w in [(-34, 92, 40), (10, 122, 52), (56, 78, 34)]:   # ba cánh buồm dơi
        poly([(ox, -8), (ox + 3, -h), (ox + w * .55, -h * .86), (ox + w * .82, -h * .56), (ox + w * .86, -h * .26), (ox + w * .62, -8)], sail)
        for t in (.28, .5, .72):
            poly([(ox + 1, -h * t), (ox + 1, -h * t - 1.4), (ox + w * .84, -h * t * .93 - 1.4), (ox + w * .84, -h * t * .93)], hull, .45)
    poly([(-74, -9), (-58, -4), (72, -4), (92, -14), (80, 7), (-60, 7)], hull)
    if lamp:
        for ox in (-46, -2, 44):
            glow_at(img, x + ox * s, y - 9 * s, 62 * s, lamp, .85)
            disc(img, x + ox * s, y - 9 * s, 2.6 * s, "#fff3cf")


def glow_at(img, x, y, r, color, k):
    x0, x1, y0, y1 = int(max(0, x - 3 * r)), int(min(W, x + 3 * r)), int(max(0, y - 3 * r)), int(min(H, y + 3 * r))
    d = np.hypot(X[None, x0:x1] - x, Y[y0:y1] - y) / r
    a = np.clip((.6 / (1 + d * d * 16) + .4 * np.exp(-d * d * 3)) * np.clip(1 - d / 3, 0, 1), 0, 1) * k
    img[y0:y1, x0:x1] += (hexc(color) - img[y0:y1, x0:x1]) * a[..., None]


def finish(img, name, rng, grain=1.3, q=84):
    img = img + rng.normal(0, grain, (H, W, 1)).astype(np.float32)
    v = np.clip(img, 0, 255).astype(np.uint8)
    cv2.imwrite(f"{OUT}/{name}.webp", v, [cv2.IMWRITE_WEBP_QUALITY, q])
    cv2.imwrite(f"{OUT}/{name}-nho.webp", cv2.resize(v, (320, 180), interpolation=cv2.INTER_AREA), [cv2.IMWRITE_WEBP_QUALITY, 80])
    print(name, os.path.getsize(f"{OUT}/{name}.webp") // 1024, "KB")


def ha_long_som():
    r = np.random.default_rng(11)
    im = sky([(0, "#7fb9b4"), (.28, "#a9d2c8"), (.5, "#e6e6cf"), (.64, "#fbe3bf")])
    glow(im, 1900, 770, 620, "#fff0cc", .85); disc(im, 1900, 700, 46, "#fffaf0", 3)
    cl = np.clip(noise2(r, 420, 5) * .6 - .12, 0, 1) * np.clip(1 - Y / 760, 0, 1)
    im += (hexc("#f7f5ea") - im) * (cl * .6)[..., None]
    y0 = 930
    for n, hh, w, top, bot, mk in [(9, (90, 250), (90, 190), "#a7c9c1", "#dfe3cf", .9), (9, (120, 330), (90, 200), "#7fb0a7", "#c9d9c8", .85), (7, (150, 430), (100, 210), "#4f8d85", "#a9c9bb", .75)]:
        layer(im, karst(r, y0, n, *hh, *w), top, bot, 330, noise2(r, 30, 4) * .035, "#efe9d2", mk)
    layer(im, karst(r, y0 + 2, 5, 260, 560, 130, 240, -.04, .3), "#1f6058", "#5c988b", 520, noise2(r, 22, 5) * .07, "#cfe0cf", .5)
    layer(im, karst(r, y0 + 2, 3, 180, 380, 110, 190, .9, 1.06), "#1f6058", "#5c988b", 420, noise2(r, 22, 5) * .07, "#cfe0cf", .5)
    fog = np.exp(-((Y - y0) / 46) ** 2) * .55
    im += (hexc("#f6ecd4") - im) * np.repeat(fog, W, 1)[..., None]
    water(im, y0, r, "#4d928a", .42, 5, (1900, "#fff4d8", .8))
    boat(im, 1330, 1010, 1.05, "#3a2a22", "#a4502f")
    boat(im, 1985, 962, .46, "#4b3a30", "#b4694a")
    finish(im, "ha-long", r)


def ha_long_dem():
    r = np.random.default_rng(23)
    im = sky([(0, "#07161d"), (.35, "#0b2a31"), (.64, "#1c5253")])
    s = r.random((900, 3))
    for x, y, k in s:
        if y < .95:
            disc_at(im, x * W, y * 820, .7 + k ** 6 * 1.5, "#e9fbf5", .25 + .7 * k ** 3)
    glow(im, 1880, 300, 520, "#8fd8cb", .5); disc(im, 1880, 300, 58, "#f3fbf4", 3)
    y0 = 940
    for n, hh, w, top, bot in [(9, (90, 260), (90, 190), "#1f5557", "#2c6d6a"), (8, (130, 350), (90, 200), "#154347", "#266260"), (6, (170, 430), (110, 210), "#0e3236", "#1d5150")]:
        layer(im, karst(r, y0, n, *hh, *w), top, bot, 380, noise2(r, 30, 4) * .04, "#38807b", .55)
    layer(im, karst(r, y0 + 2, 5, 280, 600, 130, 250, -.05, .28), "#061c20", "#113c3e", 560, noise2(r, 22, 5) * .07)
    layer(im, karst(r, y0 + 2, 3, 200, 420, 110, 200, .91, 1.06), "#061c20", "#113c3e", 460, noise2(r, 22, 5) * .07)
    im += (hexc("#3f8b84") - im) * np.repeat(np.exp(-((Y - y0) / 40) ** 2) * .35, W, 1)[..., None]
    for x, y, s_ in [(1300, 1016, 1.05), (1660, 966, .5), (930, 955, .34)]:
        boat(im, x, y, s_, "#04110f", "#0a2a2b")
    base = im.copy()
    water(im, y0, r, "#061c22", .5, 5, (1880, "#c9f2e6", .6))
    for x, y, s_ in [(1300, 1016, 1.05), (1660, 966, .5), (930, 955, .34)]:
        for ox in (-46, -2, 44):    # vệt đèn dưới nước
            xx = x + ox * s_
            d = np.clip((Y - y - 6 * s_) / (190 * s_), 0, None)
            wob = noise1(np.random.default_rng(int(xx)), 30, 3)[:H][:, None] * 7 * s_
            a = np.exp(-((X[None] - xx - wob) / (5 * s_ + 7 * s_ * d)) ** 2) * np.exp(-d * 1.9) * (Y > y + 6 * s_) * .75
            im += (hexc("#ffc24d") - im) * a[..., None]
        boat(im, x, y, s_, "#04110f", "#0a2a2b", "#ffb938")
    finish(im, "dem-ha-long", r)


def disc_at(img, x, y, r, color, k):
    x0, x1, y0, y1 = int(max(0, x - 5)), int(min(W, x + 6)), int(max(0, y - 5)), int(min(H, y + 6))
    a = np.clip(r - np.hypot(X[None, x0:x1] - x, Y[y0:y1] - y) + .5, 0, 1) * k
    img[y0:y1, x0:x1] += (hexc(color) - img[y0:y1, x0:x1]) * a[..., None]


def ruong_bac_thang():
    r = np.random.default_rng(5)
    im = sky([(0, "#cfe3dd"), (.2, "#eaf0dc"), (.42, "#f9efcf")])
    glow(im, 700, 330, 700, "#fff6da", .8)
    for base, amp, top, bot in [(430, 120, "#a9c9c4", "#e3ead7"), (520, 130, "#7fb0a4", "#d3e2c7"), (610, 110, "#5a9682", "#bcd6ad")]:
        layer(im, base + noise1(r, 620, 6, .47) * amp * .62, top, bot, 330, noise2(r, 26, 4) * .03, "#f3efd6", .75)
    # sườn đồi: các thửa ruộng là đường đồng mức của một mặt đồi trơn
    hill = 690 + noise1(r, 900, 2, .35) * 62 + (X / W - .45) ** 2 * 190
    d = np.clip((Y - hill[None]) / (H - hill[None]), 0, 1)
    warp = cv2.GaussianBlur(noise2(r, 520, 3), (0, 0), 26)
    f = np.power(d, .62) * 19 + warp * 2.6 + np.sin(X[None] / 410 + d * 3.1) * 1.25 * (.3 + d)
    i, fr = np.floor(f), f - np.floor(f)
    rnd = np.random.default_rng(9).random(64)[(i.astype(int)) % 64].astype(np.float32)
    greens = np.stack([hexc(c) for c in ("#8fbf4d", "#5fa04a", "#c3cf5a", "#3f8a4e", "#a8c653")])
    base = greens[(rnd * 5).astype(int).clip(0, 4)]
    gy = np.abs(cv2.Sobel(f, cv2.CV_32F, 0, 1, ksize=3)) / 8 + 1e-4
    px = fr / gy                                                       # khoảng cách theo pixel tới bờ ruộng
    c = base * (.86 + .24 * fr[..., None]) * (1 + noise2(r, 7, 3)[..., None] * .05)
    wet = (rnd > .72)[..., None]                                       # thửa còn ngập nước soi trời
    wc = hexc("#dcebdc") * (1 - .35 * fr[..., None]) + hexc("#9cc7b4") * .35 * fr[..., None]
    c = np.where(wet, wc, c)
    bank = np.clip(1.6 - px / (3 + 13 * d), 0, 1)[..., None]
    c = c * (1 - bank) + hexc("#2f5b34") * bank
    lip = (np.clip(1 - np.abs(px - (6 + 21 * d)) / (1.5 + 4 * d), 0, 1) * .55)[..., None]
    c = c + (hexc("#eef2c0") - c) * lip
    haze = np.clip(1 - d * 3.2, 0, 1)[..., None] * .62
    c = c + (hexc("#eef0d3") - c) * haze
    im += (c - im) * np.clip(Y - hill[None] + .5, 0, 1)[..., None]
    finish(im, "ruong-bac-thang", r, q=80)


def doi_cat():
    r = np.random.default_rng(31)
    im = sky([(0, "#3f6f86"), (.3, "#8fb0ad"), (.52, "#f2cf9f"), (.62, "#f8b777")])
    glow(im, 860, 800, 640, "#ffe2ac", .9); disc(im, 860, 760, 60, "#fff5dc", 3)
    lay = [(800, 34, 900, "#e2a066", "#eab987", .5), (870, 60, 1100, "#cf8450", "#e3a46c", .25), (960, 95, 1300, "#b96a3d", "#d58f58", .1), (1090, 120, 1500, "#8f4a2c", "#bb6f43", 0), (1240, 110, 1700, "#5f2f22", "#8a4a31", 0)]
    for b, a, sc, top, bot, mk in lay:
        g = noise1(r, sc, 2, .28) * a
        ridge = b + g
        slope = np.gradient(cv2.GaussianBlur(ridge[None], (0, 0), 30)[0]) * 3.2
        # sườn khuất nắng tối hơn, vân cát chạy theo gió
        t = (Y - ridge[None]) / 260
        rip = np.sin((Y - ridge[None]) * .16 + noise1(r, 240, 3)[None] * 7 + X[None] * .012) * np.clip(t, 0, 1) * np.clip(1.6 - t, 0, 1) * .035
        layer(im, ridge, top, bot, 330, -np.clip(slope, -.35, .35)[None] * np.clip(1.25 - t, 0, 1) + rip, "#f6c58f", mk)
    finish(im, "doi-cat", r)


def nui_chieu():
    r = np.random.default_rng(47)
    im = sky([(0, "#14283f"), (.25, "#2c4f68"), (.46, "#8a7f86"), (.58, "#f0a27c"), (.66, "#ffd09a")])
    glow(im, 1500, 900, 760, "#ffd7a0", .75)
    cl = np.clip(np.abs(noise2(r, 340, 5)) * .9 - .35, 0, 1)
    cl = cv2.GaussianBlur(cv2.resize(cv2.resize(cl, (W // 6, H)), (W, H)), (0, 0), 4) * np.clip(1.15 - np.abs(Y / H - .36) * 3.6, 0, 1)
    im += (hexc("#ffb592") - im) * (cl * .55)[..., None]
    for b, a, sc, top, bot, mk in [(850, 120, 700, "#8d7f90", "#e9ac90", .8), (920, 170, 640, "#5f6680", "#c18f8b", .7), (1010, 190, 560, "#3a4c67", "#83717f", .55), (1130, 190, 520, "#203650", "#4c5871", .35), (1290, 160, 470, "#0d1f33", "#1d3249", 0)]:
        n = noise1(r, sc, 7, .5)
        layer(im, b - np.abs(n) * a * .9 + a * .32, top, bot, 360, noise2(r, 24, 4) * .03, "#f5b795", mk)
    finish(im, "nui-chieu", r)


for f in (ha_long_som, ha_long_dem, ruong_bac_thang, doi_cat, nui_chieu):
    f()
