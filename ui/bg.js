// Фон лаунчера: ASCII-сакура (сетка снята с образца 1 в 1), плотная текстура из символов
// и аккуратно падающие точки (лепестки / снег).
const Bg = (() => {
  const cv = document.getElementById("bg");
  const ctx = cv.getContext("2d");

  // ---------- настройки вида ----------
  const CW = 4, CH = 7;                                   // клетка в CSS-пикселях (мелкие символы = плотность)
  const LV = 14;                                          // ступеней яркости
  const CHARS = ".:-=+*o#%&8$@";
  const TRUNK = "|/|l!I|\\|t/|1";                          // ствол и ветки: тонкие «палочки», как в образце                          // от лёгких к тяжёлым
  // цвета дерева: тёмный -> средний -> светлый (из видео-образца), сакура и зима
  const TONES = {
    S: [[[110, 88, 84], [176, 150, 144], [226, 202, 198]],     // ствол
        [[80, 32, 52], [190, 118, 146], [252, 218, 230]],   // крона
        [[60, 24, 38], [150, 75, 100], [205, 125, 150]]],   // земля
    W: [[[35, 42, 58], [80, 95, 125], [150, 165, 190]],
        [[40, 60, 100], [130, 170, 215], [238, 248, 255]],
        [[28, 45, 80], [80, 125, 185], [170, 215, 250]]],
  };
  // палитра фоновой текстуры
  const RAMP = " .'`^\",:;Il!i><~+_-?][}{1)(|\\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$";
  let PAL_S = [[255,60,100],[255,105,160],[255,200,220],[230,40,80],[255,40,60],[255,150,190],[190,30,60],[255,235,240]];
  // ---------- цветовые палитры (кроме сакуры строятся из одного оттенка) ----------
  function hsl(h, s, l) {
    h = ((h % 360) + 360) % 360; s /= 100; l /= 100;
    const a = s * Math.min(l, 1 - l), f = (n) => { const k = (n + h / 30) % 12; return l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)); };
    return [Math.round(f(0) * 255), Math.round(f(8) * 255), Math.round(f(4) * 255)];
  }
  function genPalette(h, petal) {
    return {
      canopy: [hsl(h, 42, 22), hsl(h, 34, 60), hsl(h, 72, 91)],
      ground: [hsl(h, 43, 17), hsl(h, 34, 44), hsl(h, 47, 64)],
      tex: [[h - 6, 100, 62], [h, 100, 71], [h, 100, 88], [h + 50, 100, 68], [h - 14, 100, 58], [h, 100, 79], [h + 35, 60, 52], [h, 100, 95]].map((a) => hsl(...a)),
      petal: `rgb(${hsl(h, 100, 80).join(",")})`, glow: `rgba(${hsl(h, 100, 66).join(",")},.9)`,
    };
  }
  const PALETTES = {
    sakura: { canopy: [[80, 32, 52], [190, 118, 146], [252, 218, 230]], ground: [[60, 24, 38], [150, 75, 100], [205, 125, 150]], tex: PAL_S, petal: "#ff9ec0", glow: "rgba(255,110,160,.9)" },
    crimson: genPalette(352), violet: genPalette(270), ocean: genPalette(198), jade: genPalette(156), amber: genPalette(34),
  };
  let pal = PALETTES.sakura;
  const PAL_W = [[120,200,255],[200,235,255],[255,255,255],[90,140,255],[150,120,255],[180,225,255],[70,110,200],[225,245,255]];
  const NL = 12, NH = 8, NB = NL * NH;
  const lists = Array.from({ length: NB }, () => []);
  const colors = new Array(NB).fill("#000");

  let W = 0, H = 0, dpr = 1, cols = 0, rows = 0, sw = 5, sh = 9;
  let layerS, layerW = null, atlas, actx;
  let focused = true, baseDirty = true, canopyWT = -1, canopyFT = -1;
  let wT = 0, wTarget = 0, animated = true, t = 3, last = 0, frameNo = 0, force = true, lastK = -1, wasMoving = false;
  const FONT = (px, w = "") => `${w} ${px}px Consolas, "Cascadia Mono", "Courier New", monospace`;

  // ---------- утилиты ----------
  function mulberry(a) { return () => { a |= 0; a = a + 0x6D2B79F5 | 0; let x = Math.imul(a ^ a >>> 15, 1 | a); x = x + Math.imul(x ^ x >>> 7, 61 | x) ^ x; return ((x ^ x >>> 14) >>> 0) / 4294967296; }; }
  function hash(x, y) { let h = Math.imul(x, 374761393) + Math.imul(y, 668265263) | 0; h = Math.imul(h ^ h >>> 13, 1274126177); return ((h ^ h >>> 16) >>> 0) / 4294967296; }
  const sn = (x, y, tt) => (Math.sin(x * .19 + tt * .8) + Math.sin(y * .23 - tt * .6) + Math.sin((x + y) * .11 + tt * .4)) / 3;
  const lerp = (a, b, k) => a + (b - a) * k;
  const clamp = (v, a, b) => v < a ? a : v > b ? b : v;

  // ---------- дерево: готовая сетка из tree-data.js (снято с образца 1 в 1) ----------
  const TREE = window.TREE, TCOLS = TREE.cols, TROWS = TREE.rows.length;
  const TCODE = TREE.rows.map((r) => Array.from(r, (ch) => (ch === " " ? -1 : ch.charCodeAt(0) - 48)));

    const TREE_X = .68;                                       // где по ширине стоит дерево
  const treeCx0 = () => Math.round((W * TREE_X - TCOLS * CW / 2) / CW), treeCy0 = () => rows - TROWS - 2;
  // клетки кроны (откуда падают «цветочки») и строка, где начинается земля
  const CANOPY = [];
  let GROUND_ROW = TROWS;
  TCODE.forEach((row, r) => { let g = 0; row.forEach((v, c) => { if (v < 0) return; const t = (v / 14) | 0; if (t === 1) CANOPY.push([c, r]); if (t === 2) g++; }); if (g > 14 && r > TROWS * .6 && GROUND_ROW === TROWS) GROUND_ROW = r; });

  // ---------- атлас спрайтов (символ + цвет + фон клетки) ----------
  function buildAtlas(k) {
    const bg = `rgb(${lerp(10, 5, k) | 0},${lerp(5, 10, k) | 0},${lerp(9, 18, k) | 0})`;
    actx.setTransform(1, 0, 0, 1, 0, 0);
    actx.fillStyle = bg; actx.fillRect(0, 0, atlas.width, atlas.height);
    actx.font = FONT(sh - Math.round(dpr), "bold"); actx.textBaseline = "top";
    for (let tone = 0; tone < 3; tone++) for (let lv = 0; lv < LV; lv++) {
      const f = lv / (LV - 1), s = f < .5 ? f * 2 : (f - .5) * 2, a = f < .5 ? 0 : 1;
      const mix = (T) => { const A = T[tone][a], Bc = T[tone][a + 1]; return [lerp(A[0], Bc[0], s), lerp(A[1], Bc[1], s), lerp(A[2], Bc[2], s)]; };
      const cs = mix(TONES.S), cw = mix(TONES.W);
      const rr = lerp(cs[0], cw[0], k), gg = lerp(cs[1], cw[1], k), bb = lerp(cs[2], cw[2], k);
      const fill = tone === 1 ? .30 : tone === 0 ? .14 : .10;          // цветная подложка клетки: сплошная масса, как в видео
      for (let c = 0; c < CHARS.length; c++) {
        actx.fillStyle = `rgb(${rr * fill | 0},${gg * fill | 0},${bb * fill | 0})`;
        actx.fillRect(c * sw, (tone * LV + lv) * sh, sw, sh);
        actx.fillStyle = `rgb(${rr | 0},${gg | 0},${bb | 0})`;
        actx.font = FONT(sh - Math.round(dpr), "bold");
        actx.fillText(tone === 0 ? TRUNK[c] : CHARS[c], c * sw, (tone * LV + lv) * sh);
      }
    }
  }

  // ---------- текстура фона ----------
  function buildColors(k) {
    for (let h = 0; h < NH; h++) {
      const a = PAL_S[h], b = PAL_W[h];
      const r = lerp(a[0], b[0], k), g = lerp(a[1], b[1], k), bl = lerp(a[2], b[2], k);
      for (let l = 0; l < NL; l++) { const m = .16 + .84 * (l / (NL - 1)); colors[h * NL + l] = `rgb(${r * m | 0},${g * m | 0},${bl * m | 0})`; }
    }
  }
  const baseB = (cx, cy) => .17 + .10 * hash(cx, cy) + .06 * (sn(cx * .5, cy * .5, 0) + 1) / 2;
  function put(cx, cy, b) {
    const h = [0, 4, 6, 3][(hash(cx + 7, cy + 3) * 4) | 0];
    const l = Math.min(NL - 1, (b * NL) | 0);
    const ci = clamp(Math.pow(b, .8) * (RAMP.length - 1) | 0, 1, RAMP.length - 1);
    lists[h * NL + l].push(cx | (cy << 10) | (ci << 20));
  }
  function makeLayer(k) {
    const c = document.createElement("canvas"); c.width = W * dpr; c.height = H * dpr;
    const g = c.getContext("2d");
    g.setTransform(dpr, 0, 0, dpr, 0, 0); g.font = FONT(CH - 1); g.textBaseline = "top";
    buildColors(k);
    for (let y = 0; y < rows; y++) for (let x = 0; x < cols; x++) put(x, y, baseB(x, y));
    for (let b = 0; b < NB; b++) {
      const L = lists[b]; if (!L.length) continue;
      g.fillStyle = colors[b];
      for (let i = 0; i < L.length; i++) { const v = L[i]; g.fillText(RAMP[v >> 20], (v & 1023) * CW, ((v >> 10) & 1023) * CH); }
      L.length = 0;
    }
    return c;
  }

  // ---------- падающие точки: фоновые + «цветочки», что осыпаются с кроны на землю ----------
  let dots = [], bloom = [];
  function newDot(anywhere) {
    const big = Math.random() > .93;
    return {
      x: Math.random() * (W + 120) - 20, y: anywhere ? Math.random() * H : -6 - Math.random() * 40,
      r: big ? 1.6 + Math.random() * 1.0 : .6 + Math.random() * 1.0, vy: 7 + Math.random() * 15, vx: -3 - Math.random() * 5,
      amp: 4 + Math.random() * 12, sp: .4 + Math.random() * .9, ph: Math.random() * 6.3, a: .3 + Math.random() * .55, pink: Math.random() < .3,
    };
  }
  function newBloom(anywhere) {
    const [c, r] = CANOPY[(Math.random() * CANOPY.length) | 0];
    const x = (treeCx0() + c + Math.random()) * CW, y0 = (treeCy0() + r + Math.random()) * CH;
    const endY = (treeCy0() + GROUND_ROW + 2 + Math.random() * (TROWS - GROUND_ROW - 4)) * CH;
    const b = { x, y: y0, y0, endY, r: .7 + Math.random() * 1.5, vy: 10 + Math.random() * 18, vx: (Math.random() - .55) * 5,
      amp: 3 + Math.random() * 9, sp: .5 + Math.random() * 1.1, ph: Math.random() * 6.3, a: .55 + Math.random() * .45, pink: Math.random() < .18 };
    if (anywhere) b.y = y0 + Math.random() * Math.max(0, endY - y0);
    return b;
  }
  function drawDots(dt) {
    const sec = dt / 60, cold = wT > .5;
    const nDots = cold ? 90 : 60, nBloom = cold ? 70 : 130;
    while (dots.length < nDots) dots.push(newDot(!dots.seeded));
    while (bloom.length < nBloom) bloom.push(newBloom(!bloom.seeded));
    dots.seeded = bloom.seeded = true;
    ctx.save();
    const paint = (d, x, al) => {
      ctx.fillStyle = cold ? "#eaf6ff" : d.pink ? pal.petal : "#fff";
      // shadowBlur очень дорог для GPU — свечение крупных точек рисуем вторым, полупрозрачным кругом
      if (d.r > 1.5) { ctx.globalAlpha = al * .22; ctx.beginPath(); ctx.arc(x, d.y, d.r * 3, 0, 6.2832); ctx.fill(); }
      ctx.globalAlpha = al;
      ctx.beginPath(); ctx.arc(x, d.y, d.r, 0, 6.2832); ctx.fill();
    };
    for (let i = dots.length - 1; i >= 0; i--) {
      const d = dots[i];
      d.y += d.vy * sec; d.x += d.vx * sec;
      if (d.y > H + 8 || d.x < -30) { dots[i] = newDot(false); continue; }
      paint(d, d.x + Math.sin(t * d.sp + d.ph) * d.amp, d.a * (.75 + .25 * Math.sin(t * 2.1 * d.sp + d.ph * 3)));
    }
    for (let i = bloom.length - 1; i >= 0; i--) {
      const d = bloom[i];
      d.y += d.vy * sec; d.x += d.vx * sec;
      if (d.y >= d.endY) { bloom[i] = newBloom(false); continue; }
      const fadeIn = Math.min(1, (d.y - d.y0) / 12), fadeOut = Math.min(1, (d.endY - d.y) / 26);
      paint(d, d.x + Math.sin(t * d.sp + d.ph) * d.amp, d.a * Math.max(0, Math.min(fadeIn, fadeOut)));
    }
    ctx.restore();
  }


  // ---------- снежинки (только зимой): обычные шестилучевые, плавно падают и вращаются ----------
  let flakes = [];
  function newFlake(anywhere) {
    const r = 2.5 + Math.random() * 5;
    return { x: Math.random() * (W + 80) - 20, y: anywhere ? Math.random() * H : -10 - Math.random() * 60, r,
      vy: 14 + r * 5 + Math.random() * 10, vx: -2 - Math.random() * 5, amp: 6 + Math.random() * 14, sp: .3 + Math.random() * .6,
      ph: Math.random() * 6.3, rot: Math.random() * 6.3, vr: (Math.random() - .5) * .8, a: .45 + Math.random() * .5, plain: r < 3 };
  }
  function drawSnow(dt) {
    const sec = dt / 60, k = clamp((wT - .15) / .85, 0, 1);
    if (k <= 0) { flakes.length = 0; return; }
    const n = 70;
    while (flakes.length < n) flakes.push(newFlake(!flakes.seeded));
    flakes.seeded = true;
    ctx.save();
    ctx.strokeStyle = ctx.fillStyle = "#f4faff"; ctx.lineCap = "round";
    for (let i = flakes.length - 1; i >= 0; i--) {
      const f = flakes[i];
      f.y += f.vy * sec; f.x += f.vx * sec; f.rot += f.vr * sec;
      if (f.y > H + 12 || f.x < -30) { flakes[i] = newFlake(false); continue; }
      const x = f.x + Math.sin(t * f.sp + f.ph) * f.amp;
      ctx.globalAlpha = f.a * k;
      if (f.plain) { ctx.beginPath(); ctx.arc(x, f.y, f.r * .55, 0, 6.2832); ctx.fill(); continue; }
      ctx.lineWidth = f.r > 4.5 ? 1.2 : .9;
      ctx.beginPath();
      for (let a = 0; a < 3; a++) {
        const an = f.rot + a * 1.0472, dx = Math.cos(an) * f.r, dy = Math.sin(an) * f.r;
        ctx.moveTo(x - dx, f.y - dy); ctx.lineTo(x + dx, f.y + dy);
        // маленькие «веточки» на каждом луче
        for (const sg of [-1, 1]) {
          const bx = x + dx * .55 * sg, by = f.y + dy * .55 * sg, bl = f.r * .32;
          for (const sd of [-.6, .6]) { const b2 = an + sd; ctx.moveTo(bx, by); ctx.lineTo(bx + Math.cos(b2) * bl * sg, by + Math.sin(b2) * bl * sg); }
        }
      }
      ctx.stroke();
    }
    ctx.restore();
  }

  // ---------- дерево: ~8000 клеток рисуются НЕ каждый кадр, а запекаются в два слоя ----------
  // base = ствол + земля (меняется только при смене темы/палитры/размера),
  // canopy = крона (перезапекается раз в ~0.45 с ради мерцания и во время зимнего перехода).
  // Покачивание кроны — это 19 сдвигов горизонтальных полос готового слоя вместо 8000 drawImage.
  let treeBase = null, treeCanopy = null, tX0 = 0, tY0 = 0;
  const STRIP = 5;
  const mkCanvas = (w, h) => { const c = document.createElement("canvas"); c.width = w; c.height = h; return c; };
  function bakeTree(ft, canopyOnly) {
    const cwd = CW * dpr, chd = CH * dpr, ncar = CHARS.length - 1;
    const cx0 = treeCx0(), cy0 = treeCy0();
    if (!canopyOnly) {
      tX0 = Math.round(cx0 * cwd); tY0 = Math.round(cy0 * chd);
      const w = Math.ceil(TCOLS * cwd + sw) + 2, h = Math.round((cy0 + TROWS) * chd) - tY0 + sh + 2;
      treeBase = mkCanvas(w, h); treeCanopy = mkCanvas(w, h);
    }
    const gb = treeBase.getContext("2d"), gc = treeCanopy.getContext("2d");
    if (!canopyOnly) gb.clearRect(0, 0, treeBase.width, treeBase.height);
    gc.clearRect(0, 0, treeCanopy.width, treeCanopy.height);
    for (let r = 0; r < TROWS; r++) {
      const row = TCODE[r], cy = cy0 + r;
      for (let c = 0; c < row.length; c++) {
        const v = row[c]; if (v < 0) continue;
        const cx = cx0 + c, tone = (v / LV) | 0; let lv = v % LV;
        if (canopyOnly && tone !== 1) continue;
        lv = Math.min(LV - 1, Math.round(tone === 1 ? lv * 1.6 + 2 : tone === 0 ? 8 + (lv > 7 ? 1 : 0) : lv * 1.7 + 4));
        if (tone === 1) {
          if (wT > 0 && hash(cx + 5, cy) < wT * .42) continue;                // зимой крона редеет
          if (hash(cx * 3, cy + ft) < .05) lv = Math.min(LV - 1, lv + 2);     // мерцание
          if (wT > 0) lv = Math.min(LV - 1, lv + Math.round(wT * 1.5));
        }
        const b = lv / (LV - 1);
        const ci = tone === 0 ? ((hash(cx * 7, cy * 3) * ncar) | 0) : clamp(Math.round(b * ncar + (hash(cx, cy) - .5) * 2.4), 0, ncar);
        (tone === 1 ? gc : gb).drawImage(atlas, ci * sw, (tone * LV + lv) * sh, sw, sh,
          Math.round(cx * cwd) - tX0, Math.round(cy * chd) - tY0, sw, sh);
      }
    }
  }
  function drawTree() {
    const ft = (t * 2.2) | 0;
    if (baseDirty) { bakeTree(ft, false); baseDirty = false; canopyWT = wT; canopyFT = ft; }
    else if (canopyWT !== wT || canopyFT !== ft) { bakeTree(ft, true); canopyWT = wT; canopyFT = ft; }
    const chd = CH * dpr, cy0 = treeCy0(), w = treeCanopy.width;
    ctx.drawImage(treeBase, tX0, tY0);
    for (let r0 = 0; r0 < TROWS; r0 += STRIP) {
      const r1 = Math.min(TROWS, r0 + STRIP), rm = (r0 + r1) / 2;
      const sy0 = Math.round((cy0 + r0) * chd) - tY0;
      const sy1 = r1 === TROWS ? treeCanopy.height : Math.round((cy0 + r1) * chd) - tY0;
      const sway = animated ? Math.sin(t * .9 + rm * .07 + TCOLS / 2 * .018) * (.5 + 1.6 * (1 - rm / TROWS)) * dpr : 0;
      ctx.drawImage(treeCanopy, 0, sy0, w, sy1 - sy0, tX0 + Math.round(sway), tY0 + sy0, w, sy1 - sy0);
    }
  }

  // ---------- кадр ----------
  function render(dt) {
    if (Math.abs(wT - lastK) > .004) { buildAtlas(wT); lastK = wT; baseDirty = true; }
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.clearRect(0, 0, cv.width, cv.height);
    ctx.globalAlpha = 1; ctx.drawImage(layerS, 0, 0);
    if (wT > .001 && layerW) { ctx.globalAlpha = wT; ctx.drawImage(layerW, 0, 0); ctx.globalAlpha = 1; }

    drawTree();
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (animated) { drawDots(dt); drawSnow(dt); }
  }

  function frame(ts) {
    requestAnimationFrame(frame);
    if (document.hidden || !focused) return;   // окно свёрнуто или в фоне (например, запущена игра) — iGPU не трогаем
    const ms = ts - last;
    const moving = Math.abs(wT - wTarget) > .001;
    if (!animated && !moving && !wasMoving && !force) return;
    if (ms < 30) return;                       // ~30 кадров/с
    last = ts; frameNo++;
    const dt = Math.min(ms / 16.67, 3);
    if (animated) t += ms / 1000;
    if (moving) wT = clamp(wT + (wTarget > wT ? 1 : -1) * ms / 1300, 0, 1);
    else if (wasMoving) wT = wTarget;
    wasMoving = moving; force = false;
    if (!animated) { dots.length = 0; bloom.length = 0; flakes.length = 0; }
    render(animated ? dt : 0);
  }

  function resize() {
    dpr = Math.min(window.devicePixelRatio || 1, 1.5);   // выше 1.5 для ASCII-текстуры нет смысла, а площадь растёт x1.8
    W = innerWidth; H = innerHeight;
    cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
    cols = Math.ceil(W / CW); rows = Math.ceil(H / CH);
    sw = Math.ceil(CW * dpr); sh = Math.ceil(CH * dpr);
    atlas = document.createElement("canvas"); atlas.width = CHARS.length * sw; atlas.height = 3 * LV * sh; actx = atlas.getContext("2d");
    layerS = makeLayer(0); layerW = (wTarget > 0 || wT > 0) ? makeLayer(1) : null;   // зимний слой — только когда он нужен
    lastK = -1; force = true; baseDirty = true;
  }

  TONES.S[1] = pal.canopy; TONES.S[2] = pal.ground;
  addEventListener("blur", () => { focused = false; });
  addEventListener("focus", () => { focused = true; last = performance.now(); });
  addEventListener("resize", () => { clearTimeout(resize.tm); resize.tm = setTimeout(resize, 150); });
  resize(); requestAnimationFrame(frame);

  return {
    setWinter(on, instant) { wTarget = on ? 1 : 0; if (on && !layerW && W) layerW = makeLayer(1); if (instant) { wT = wTarget; lastK = -1; dots = []; bloom = []; flakes = []; } force = true; },
    setAnimated(on) { animated = on; force = true; },
    setPalette(name) {
      pal = PALETTES[name] || PALETTES.sakura;
      TONES.S[1] = pal.canopy; TONES.S[2] = pal.ground; PAL_S = pal.tex;
      if (W) { layerS = makeLayer(0); lastK = -1; force = true; baseDirty = true; }
    },
  };
})();
