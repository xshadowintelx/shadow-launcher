const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let settings = { nickname: "Player", ram_mb: 6144, theme: "sakura", advanced: false, use_dgpu: true, animated: true, palette: "sakura", skin: "" };
let busy = false, tgUrl = "", phrases = [], phraseIdx = -1, typeTimer = 0, phraseTimer = 0;
const reduceMotion = matchMedia("(prefers-reduced-motion: reduce)").matches;

// ---------- сохранение настроек ----------
let saveTm = 0;
function save() { clearTimeout(saveTm); saveTm = setTimeout(() => invoke("save_settings", { settings }).catch(() => {}), 250); }

// ---------- вкладки ----------
function openTab(name) {
  document.querySelectorAll("nav button").forEach((b) => b.classList.toggle("active", b.dataset.tab === name));
  document.querySelectorAll(".tab").forEach((t) => t.classList.toggle("active", t.id === "tab-" + name));
  if (name === "packs" && !pk.loadedOnce) { pk.loadedOnce = true; pkLoad(false); }   // сразу показываем самые популярные моды
}
$("nav").addEventListener("click", (e) => { const b = e.target.closest("button"); if (b) openTab(b.dataset.tab); });

// ---------- оформление ----------
function applyTheme(theme, instant) {
  settings.theme = theme;
  document.body.dataset.theme = theme;
  $("optWinter").checked = theme === "winter";
  Bg.setWinter(theme === "winter", instant);
}
// ---------- палитры ----------
const PALETTES = [
  ["sakura", "Сакура", "#ff5c93", 341], ["crimson", "Алый", "#ff3b4e", 352], ["violet", "Сирень", "#b58cff", 270],
  ["ocean", "Океан", "#4cc3ff", 198], ["jade", "Нефрит", "#3fe0a0", 156], ["amber", "Янтарь", "#ffb454", 34],
];
function applyPalette(id) {
  const p = PALETTES.find((x) => x[0] === id) || PALETTES[0];
  settings.palette = p[0];
  const st = document.documentElement.style, h = p[3];
  const V = ["--bg", "--panel", "--panel2", "--line", "--text", "--muted", "--accent", "--accent2", "--red", "--ink", "--glow"];
  if (p[0] === "sakura") V.forEach((v) => st.removeProperty(v));
  else {
    const set = { "--bg": `hsl(${h} 44% 4%)`, "--panel": `hsla(${h},50%,6%,.58)`, "--panel2": `hsla(${h},100%,70%,.07)`,
      "--line": `hsla(${h},100%,72%,.22)`, "--text": `hsl(${h} 100% 95%)`, "--muted": `hsl(${h} 25% 70%)`,
      "--accent": `hsl(${h} 100% 68%)`, "--accent2": `hsl(${h} 100% 80%)`, "--red": `hsl(${h - 12} 100% 58%)`,
      "--ink": `hsl(${h} 70% 10%)`, "--glow": `hsla(${h},100%,68%,.45)` };
    for (const k in set) st.setProperty(k, set[k]);
  }
  document.querySelectorAll(".pal").forEach((b) => b.classList.toggle("on", b.dataset.id === p[0]));
  Bg.setPalette(p[0]);
}
(function buildPalettes() {
  const box = $("palettes");
  for (const [id, name, col] of PALETTES) {
    const b = document.createElement("button");
    b.className = "pal"; b.dataset.id = id; b.title = name; b.style.background = col;
    const sp = document.createElement("span"); sp.textContent = name; b.append(sp);
    b.onclick = () => { applyPalette(id); save(); };
    box.append(b);
  }
})();

function applyAdvanced(on) {
  settings.advanced = on; $("optAdv").checked = on;
  document.querySelectorAll(".adv").forEach((b) => b.classList.toggle("hidden", !on));
  if (!on && ["versions", "packs"].includes(document.querySelector(".tab.active").id.slice(4))) openTab("home");
}
$("themeBtn").addEventListener("click", () => { applyTheme(settings.theme === "winter" ? "sakura" : "winter"); save(); });
$("optWinter").addEventListener("change", (e) => { applyTheme(e.target.checked ? "winter" : "sakura"); save(); });
$("optAdv").addEventListener("change", (e) => { applyAdvanced(e.target.checked); save(); });
$("optGpu").addEventListener("change", (e) => { settings.use_dgpu = e.target.checked; save(); });
$("optAnim").addEventListener("change", (e) => { settings.animated = e.target.checked; Bg.setAnimated(e.target.checked); document.documentElement.classList.toggle("calm", !e.target.checked); save(); });
const ramLabel = (mb) => (mb / 1024).toFixed(mb % 1024 ? 1 : 0) + " ГБ";
$("ram").addEventListener("input", () => { settings.ram_mb = +$("ram").value; $("ramVal").textContent = ramLabel(settings.ram_mb); save(); });

// ---------- ник, ошибки, занятость ----------
const validNick = (n) => /^[A-Za-z0-9_]{3,16}$/.test(n);
let nickTm = 0;
$("nick").addEventListener("input", () => {
  const v = $("nick").value.trim();
  $("nickHint").classList.toggle("bad", !!$("nick").value && !validNick($("nick").value));
  // ник запоминаем сразу, как только он корректен (а не только при нажатии «Играть»)
  if (validNick(v)) { settings.nickname = v; clearTimeout(nickTm); nickTm = setTimeout(save, 400); }
});
function setBusy(b) {
  busy = b;
  ["play", "repair", "nick"].forEach((id) => ($(id).disabled = b));
  $("progressBox").classList.toggle("hidden", !b);
}
function showError(msg) { const e = $("error"); if (!msg) { e.classList.add("hidden"); return; } e.textContent = msg; e.classList.remove("hidden"); }

// ---------- прогресс ----------
listen("progress", (e) => {
  const p = e.payload, fill = $("barFill");
  $("pkProg").textContent = p.total > 0 ? `${p.message} ${p.done} / ${p.total}` : p.message;
  if (p.total > 0) { fill.classList.remove("indeterminate"); fill.style.width = Math.round((p.done / p.total) * 100) + "%"; $("progressText").textContent = `${p.message} ${p.done} / ${p.total}`; }
  else { fill.classList.add("indeterminate"); fill.style.width = ""; $("progressText").textContent = p.message; }
});
listen("game-exit", (e) => {
  setBusy(false); $("pkProg").textContent = "";
  if (e.payload !== 0) showError(`Игра закрылась с кодом ${e.payload}. Журнал: «Папка игры» → logs → launcher-game.log. Если сборка повреждена, нажмите «Починить сборку».`);
  loadInfo();
});

// ---------- кнопки ----------
$("play").addEventListener("click", async () => {
  const nick = $("nick").value.trim();
  if (!validNick(nick)) { $("nickHint").classList.add("bad"); $("nick").focus(); return; }
  settings.nickname = nick;
  showError(""); setBusy(true); $("progressText").textContent = "Готовлюсь…";
  try { await invoke("play", { nickname: nick }); $("progressText").textContent = "Игра запущена. Это окно можно свернуть."; }
  catch (err) { setBusy(false); showError(String(err)); }
});
$("repair").addEventListener("click", async () => {
  showError(""); setBusy(true);
  try { await invoke("repair"); $("progressText").textContent = "Готово: сборка проверена."; setTimeout(() => setBusy(false), 1200); }
  catch (err) { setBusy(false); showError(String(err)); }
  loadInfo();
});
$("folder").addEventListener("click", () => invoke("open_game_folder").catch((e) => showError(String(e))));
$("tg").addEventListener("click", () => tgUrl && invoke("open_url", { url: tgUrl }).catch((e) => showError(String(e))));

// ---------- баннер новостей ----------
let slideIdx = 0, slideTimer = 0;
function showSlide(i) {
  const s = document.querySelectorAll(".slide"), d = document.querySelectorAll("#dots i");
  if (!s.length) return;
  slideIdx = (i + s.length) % s.length;
  s.forEach((el, k) => el.classList.toggle("on", k === slideIdx));
  d.forEach((el, k) => el.classList.toggle("on", k === slideIdx));
}
function renderNews(news) {
  const box = $("slides"), dots = $("dots"); box.innerHTML = ""; dots.innerHTML = "";
  clearInterval(slideTimer);
  if (!news.length) { $("banner").classList.add("hidden"); return; }
  $("banner").classList.remove("hidden");
  news.slice(0, 5).forEach((n, k) => {
    const s = document.createElement("div"); s.className = "slide";
    const b = document.createElement("b"); b.textContent = n.title;
    const sm = document.createElement("small"); sm.textContent = n.date || "";
    const p = document.createElement("p"); p.textContent = n.text || "";
    const row = document.createElement("div"); row.append(sm); s.append(b, row, p); box.append(s);
    const d = document.createElement("i"); d.onclick = () => { showSlide(k); restart(); }; dots.append(d);
  });
  showSlide(0);
  const restart = () => { clearInterval(slideTimer); if (news.length > 1) slideTimer = setInterval(() => showSlide(slideIdx + 1), 7000); };
  restart();
}

// ---------- фразы ----------
function typeText(text) {
  const el = $("phrase"); clearInterval(typeTimer);
  if (reduceMotion) { el.textContent = text; return; }
  el.textContent = ""; let i = 0;
  typeTimer = setInterval(() => { el.textContent = text.slice(0, ++i); if (i >= text.length) clearInterval(typeTimer); }, 30);
}
function nextPhrase() {
  if (!phrases.length) { $("phrase").textContent = "Пока тихо… Владелец ещё не написал ни одной фразочки."; return; }
  let k; do { k = (Math.random() * phrases.length) | 0; } while (phrases.length > 1 && k === phraseIdx);
  phraseIdx = k; typeText(phrases[k]);
  clearInterval(phraseTimer); phraseTimer = setInterval(nextPhrase, 14000);
}
$("nextPhrase").addEventListener("click", nextPhrase);

// ---------- данные сборки ----------
async function loadInfo() {
  try {
    const info = await invoke("pack_info"), m = info.manifest;
    $("packName").textContent = m.name;
    const state = info.installed ? (info.installed === m.version ? "установлена последняя версия" : `будет обновлено: ${info.installed} → ${m.version}`) : "будет установлена при первом запуске";
    $("packSub").textContent = `Minecraft ${m.minecraft} · ${({ neoforge: "NeoForge", forge: "Forge", fabric: "Fabric" })[m.loader || "forge"] || m.loader} ${m.loader_version || m.forge || ""} · ${state}` + (info.offline ? " · нет сети, используется сохранённая копия" : "");
    $("verChip").textContent = "v" + m.version;
    $("play").firstElementChild.textContent = !info.installed ? "Установить и играть" : (info.installed !== m.version ? "Обновить и играть" : "Играть");
    if (m.links && m.links.telegram) { tgUrl = m.links.telegram; $("tg").classList.remove("hidden"); }
    renderNews(m.news || []);
    const fresh = JSON.stringify(m.phrases || []) !== JSON.stringify(phrases);
    phrases = m.phrases || []; if (fresh) nextPhrase();
  } catch (err) { $("packSub").textContent = "Не удалось получить информацию о сборке"; showError(String(err)); }
}

// ---------- старт ----------
(async () => {
  try { settings = Object.assign(settings, await invoke("get_settings")); } catch (_) {}
  $("nick").value = settings.nickname === "Player" ? "" : settings.nickname;
  $("ram").value = settings.ram_mb; $("ramVal").textContent = ramLabel(settings.ram_mb);
  $("optGpu").checked = settings.use_dgpu; $("optAnim").checked = settings.animated;
  Bg.setAnimated(settings.animated && !reduceMotion); document.documentElement.classList.toggle("calm", !(settings.animated && !reduceMotion));
  applyPalette(settings.palette); applyTheme(settings.theme, true); applyAdvanced(settings.advanced);
  initSkins(); initPacks();
  loadInfo();
})();


// ---------- скины ----------
let skinList = [];
const skinImgs = {};
const loadImg = (b64) => new Promise((res, rej) => { const i = new Image(); i.onload = () => res(i); i.onerror = rej; i.src = "data:image/png;base64," + b64; });

function isSlim(img) {
  if (img.height < 64) return false;
  const c = document.createElement("canvas"); c.width = 64; c.height = 64;
  const g = c.getContext("2d"); g.drawImage(img, 0, 0);
  const d = g.getImageData(54, 20, 2, 12).data;
  for (let i = 3; i < d.length; i += 4) if (d[i] !== 0) return false;
  return true;
}
function drawFigure(img, cv) {
  const c = cv.getContext("2d"); c.clearRect(0, 0, cv.width, cv.height); c.imageSmoothingEnabled = false;
  if (!img) return;
  const modern = img.height >= 64, slim = isSlim(img), aw = slim ? 3 : 4;
  const part = (sx, sy, w, h, dx, dy) => c.drawImage(img, sx, sy, w, h, dx, dy, w, h);
  part(8, 8, 8, 8, 4, 0);                                   // голова
  part(20, 20, 8, 12, 4, 8);                                // тело
  part(44, 20, aw, 12, 4 - aw, 8);                          // правая рука
  part(4, 20, 4, 12, 4, 20);                                // правая нога
  if (modern) { part(36, 52, aw, 12, 12, 8); part(20, 52, 4, 12, 8, 20); }
  else { part(44, 20, aw, 12, 12, 8); part(4, 20, 4, 12, 8, 20); }
  if (modern) {                                             // второй слой: шапка, куртка, рукава, штаны
    part(40, 8, 8, 8, 4, 0); part(20, 36, 8, 12, 4, 8); part(44, 36, aw, 12, 4 - aw, 8);
    part(52, 52, aw, 12, 12, 8); part(4, 36, 4, 12, 4, 20); part(4, 52, 4, 12, 8, 20);
  }
}
function drawHead(img, cv) {
  const c = cv.getContext("2d"); c.imageSmoothingEnabled = false; c.clearRect(0, 0, 8, 8);
  c.drawImage(img, 8, 8, 8, 8, 0, 0, 8, 8);
  if (img.height >= 64) c.drawImage(img, 40, 8, 8, 8, 0, 0, 8, 8);
}
function skinMsg(t) { $("skinMsg").textContent = t || ""; }

async function renderSkins() {
  const grid = $("skinGrid"); grid.innerHTML = "";
  if (!skinList.length) {
    const e = document.createElement("div"); e.className = "skin-empty";
    e.textContent = "Пока пусто. Нажмите «Добавить скин» и выберите PNG-файл 64×64 (скины можно скачать, например, на namemc.com или minecraftskins.com).";
    grid.append(e);
  }
  for (const s of skinList) {
    const card = document.createElement("div"); card.className = "skin-card" + (s.id === settings.skin ? " on" : "");
    const cv = document.createElement("canvas"); cv.width = 8; cv.height = 8;
    const nm = document.createElement("span"); nm.textContent = s.name; nm.title = s.name;
    const del = document.createElement("button"); del.className = "del"; del.textContent = "✕"; del.title = "Удалить";
    del.onclick = async (ev) => {
      ev.stopPropagation();
      try { await invoke("skin_delete", { id: s.id }); if (settings.skin === s.id) settings.skin = ""; delete skinImgs[s.id]; await refreshSkins(); }
      catch (e) { skinMsg(String(e)); }
    };
    card.onclick = () => selectSkin(s.id);
    card.append(cv, nm, del); grid.append(card);
    getSkinImg(s.id).then((img) => img && drawHead(img, cv));
  }
  const cur = skinList.find((s) => s.id === settings.skin);
  $("skinName").textContent = cur ? cur.name : "Скин не выбран";
  $("skinClear").disabled = !cur;
  drawFigure(cur ? await getSkinImg(cur.id) : null, $("figure"));
  $("skinNick").textContent = cur ? "" : "В игре будет обычный скин (Стив или Алекс)";
  const nick = ($("nick").value.trim() || settings.nickname || "ник");
  $("shareName").textContent = nick + ".png";
}
async function getSkinImg(id) {
  if (skinImgs[id]) return skinImgs[id];
  try { skinImgs[id] = await loadImg(await invoke("skin_get", { id })); return skinImgs[id]; } catch (_) { return null; }
}
async function refreshSkins() { try { skinList = (await invoke("skin_list")) || []; } catch (_) { skinList = []; } await renderSkins(); }
async function selectSkin(id) {
  skinMsg("");
  try {
    const r = await invoke("skin_select", { id }); settings.skin = id; skinMsg(""); await renderSkins();
    if (r === "server") skinMsg(id ? "Скин загружен на сервер — друзья увидят его." : "Скин убран.");
    else if (r) skinMsg("Скин выбран, но на сервер не загрузился: " + r);
  }
  catch (e) { skinMsg(String(e)); }
}
function initSkins() {
  invoke("skin_server_on").then((on) => { $("skinAuto").hidden = !on; $("skinManual").hidden = !!on; }).catch(() => {});
  $("skinAdd").onclick = () => $("skinFile").click();
  $("skinClear").onclick = () => selectSkin("");
  $("skinShare").onclick = () => invoke("open_share_folder").catch((e) => skinMsg(String(e)));
  $("skinFile").onchange = async (ev) => {
    const f = ev.target.files[0]; ev.target.value = ""; if (!f) return;
    skinMsg("");
    const dataUrl = await new Promise((res) => { const r = new FileReader(); r.onload = () => res(r.result); r.readAsDataURL(f); });
    const b64 = String(dataUrl).split(",")[1] || "";
    try {
      const img = await loadImg(b64);
      if (img.width !== 64 || (img.height !== 64 && img.height !== 32)) { skinMsg(`Нужен скин 64×64, а у файла ${img.width}×${img.height}.`); return; }
      const info = await invoke("skin_add", { name: f.name.replace(/\.png$/i, ""), data: b64 });
      skinImgs[info.id] = img; skinList.push(info);
      await selectSkin(info.id);
    } catch (e) { skinMsg(typeof e === "string" ? e : "Не удалось прочитать картинку. Нужен PNG-файл скина."); }
  };
  $("nick").addEventListener("input", () => { const n = $("nick").value.trim() || "ник"; $("shareName").textContent = n + ".png"; });
  refreshSkins();
}


// ---------- конструктор сборок ----------
const pk = { source: "modrinth", loader: "forge", offset: 0, query: "", picked: [], resolved: [], timer: 0, token: 0 };
const fmtNum = (n) => (n >= 1e6 ? (n / 1e6).toFixed(1) + " млн" : n >= 1e3 ? Math.round(n / 1e3) + " тыс" : String(n));
const pkMc = () => $("pkMc").value.trim();

function pkMsg(t, ok) { const m = $("pkMsg"); m.textContent = t || ""; m.classList.toggle("ok", !!ok); }

async function pkLoad(more) {
  const my = ++pk.token;
  if (pk.source === "curseforge" && !(await invoke("cf_available").catch(() => false))) {
    $("pkGrid").innerHTML = ""; $("pkMore").style.visibility = "hidden";
    $("pkState").textContent = "Ключ CurseForge не подключён. Как добавить — в README_RU.md, раздел «CurseForge»."; return;
  }
  if (!more) { pk.offset = 0; $("pkGrid").innerHTML = ""; }
  $("pkTitle").textContent = pk.query ? "Результаты поиска" : "Популярные моды";
  $("pkState").textContent = "Загружаю…";
  let hits;
  try { hits = (await invoke("mods_search", { source: pk.source, query: pk.query, mc: pkMc(), loader: pk.loader, offset: pk.offset })) || []; }
  catch (e) { if (my === pk.token) $("pkState").textContent = "Не удалось загрузить список: " + e; return; }
  if (my !== pk.token) return;
  pk.offset += hits.length;
  $("pkState").textContent = hits.length || more ? "" : "Для этой версии и загрузчика ничего не найдено";
  $("pkMore").style.visibility = hits.length >= 30 ? "visible" : "hidden";
  for (const h of hits) $("pkGrid").append(pkCard(h));
}
function pkCard(h) {
  const d = document.createElement("div"); d.className = "mod" + (pk.picked.some((p) => p.id === h.project_id) ? " on" : ""); d.dataset.id = h.project_id;
  const img = h.icon_url ? Object.assign(document.createElement("img"), { src: h.icon_url, loading: "lazy" }) : Object.assign(document.createElement("div"), { className: "ph" });
  const tx = document.createElement("div"); tx.className = "tx";
  const b = document.createElement("b"); b.textContent = h.title; b.title = h.title;
  const s = document.createElement("small"); s.textContent = h.description;
  const em = document.createElement("em"); em.textContent = "⬇ " + fmtNum(h.downloads);
  tx.append(b, s, em);
  const plus = document.createElement("button"); plus.className = "plus"; plus.textContent = d.classList.contains("on") ? "✓" : "+";
  plus.title = "Добавить вместе с зависимостями";
  plus.onclick = (e) => { e.stopPropagation(); pkToggle(h, d, plus); };
  d.onclick = () => pkDetails(h, d, plus);
  d.append(img, tx, plus); return d;
}
// ---- окно с описанием мода ----
const esc = (t) => t.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
// очень простой и безопасный markdown: всё экранируется, ссылок и картинок нет
function miniMd(src) {
  src = src.replace(/<[^>]*>/g, " ").replace(/!\[[^\]]*\]\([^)]*\)/g, "").replace(/\[([^\]]*)\]\([^)]*\)/g, "$1");
  if (src.length > 2500) src = src.slice(0, 2500) + "…";
  const inline = (t) => esc(t).replace(/\*\*([^*]+)\*\*/g, "<b>$1</b>").replace(/`([^`]+)`/g, "<b>$1</b>");
  let html = "", list = false;
  for (const raw of src.split("\n")) {
    const l = raw.trim();
    const li = l.match(/^[-*+]\s+(.*)/);
    if (li) { if (!list) { html += "<ul>"; list = true; } html += "<li>" + inline(li[1]) + "</li>"; continue; }
    if (list) { html += "</ul>"; list = false; }
    const h = l.match(/^#{1,6}\s+(.*)/);
    if (h) html += "<h4>" + inline(h[1]) + "</h4>";
    else if (l) html += "<p>" + inline(l) + "</p>";
  }
  return html + (list ? "</ul>" : "");
}
let mdTok = 0;
function pkDetails(h, card, plus) {
  const my = ++mdTok, m = $("modal");
  $("mdTitle").textContent = h.title; $("mdMeta").textContent = "⬇ " + fmtNum(h.downloads) + (h.author ? " · " + h.author : "");
  if (h.icon_url) $("mdIcon").src = h.icon_url; else $("mdIcon").removeAttribute("src");
  $("mdShots").innerHTML = ""; $("mdBody").textContent = "Загружаю…";
  const upd = () => { $("mdAdd").textContent = card.classList.contains("on") ? "Убрать из сборки" : "Добавить в сборку"; };
  upd(); m.hidden = false;
  $("mdAdd").onclick = async () => { $("mdAdd").disabled = true; await pkToggle(h, card, plus); $("mdAdd").disabled = false; upd(); };
  invoke("mod_details", { id: h.project_id }).then((d) => {
    if (my !== mdTok) return;
    if (d.categories && d.categories.length) $("mdMeta").textContent += " · " + d.categories.slice(0, 4).join(", ");
    for (const u of d.images || []) { const i = document.createElement("img"); i.src = u; i.loading = "lazy"; $("mdShots").append(i); }
    const txt = (d.body || "").trim() || d.summary || "Описания нет.";
    $("mdBody").innerHTML = miniMd(txt.length < 40 && d.summary ? d.summary + "\n" + txt : txt);
  }).catch((e) => { if (my === mdTok) $("mdBody").textContent = h.description + "\n\n(Подробности не загрузились: " + e + ")"; });
}
$("mdClose").onclick = () => { $("modal").hidden = true; mdTok++; };
$("modal").addEventListener("click", (e) => { if (e.target.id === "modal") { $("modal").hidden = true; mdTok++; } });
document.addEventListener("keydown", (e) => { if (e.key === "Escape") { $("modal").hidden = true; mdTok++; } });

async function pkToggle(h, card, btn) {
  pkMsg("");
  const i = pk.picked.findIndex((p) => p.id === h.project_id);
  if (i >= 0) { pk.picked.splice(i, 1); card.classList.remove("on"); btn.textContent = "+"; return pkResolve(); }
  pk.picked.push({ id: h.project_id, title: h.title }); card.classList.add("on"); btn.textContent = "…"; btn.disabled = true;
  const ok = await pkResolve();
  btn.disabled = false;
  if (!ok) { pk.picked = pk.picked.filter((p) => p.id !== h.project_id); card.classList.remove("on"); btn.textContent = "+"; pkResolve(); }
  else btn.textContent = "✓";
}
// подбираем файлы и зависимости для всего выбранного заново — так список всегда точный
async function pkResolve() {
  if (!pk.picked.length) { pk.resolved = []; pkRenderSel(); return true; }
  try {
    const r = await invoke("mods_resolve", { ids: pk.picked.map((p) => p.id), mc: pkMc(), loader: pk.loader });
    const miss = (r.missing || []).map(String);
    const bad = pk.picked.filter((p) => miss.some((m) => m.startsWith(p.id + "|")));
    if (bad.length) { const why = miss.find((m) => m.startsWith(bad[0].id + "|")).split("|")[1] || ""; pkMsg(why.includes("запретил") ? why : `Для ${pkMc()} / ${pk.loader} у «${bad[0].title}» нет подходящей версии.`); pk.picked = pk.picked.filter((p) => !bad.includes(p)); document.querySelectorAll(".mod").forEach((m) => { if (bad.some((b) => b.id === m.dataset.id)) { m.classList.remove("on"); m.querySelector(".plus").textContent = "+"; } }); await pkResolve(); return false; }
    pk.resolved = r.mods || []; pk.missingDeps = miss.filter((m) => !pk.picked.some((p) => m.startsWith(p.id + "|"))).map((m) => m.split("|")[1]);
    pkRenderSel(); if (pk.missingDeps.length) pkMsg("Нет версии для этой сборки у зависимостей: " + pk.missingDeps.join(", ")); return true;
  } catch (e) { pkMsg("Не удалось подобрать зависимости: " + e); return false; }
}
function pkRenderSel() {
  const box = $("pkSel"); box.innerHTML = "";
  $("pkCount").textContent = pk.resolved.length;
  
  const dropped = (pk.missingDeps || []);
  if (!pk.resolved.length) { const e = document.createElement("div"); e.className = "sel-empty"; e.textContent = "Нажмите «+» у мода — он добавится вместе со всеми нужными ему модами-зависимостями. Можно создать и пустую сборку: только Minecraft и загрузчик."; box.append(e); return; }
  const mains = pk.resolved.filter((m) => !m.dep);
  for (const m of mains) {
    const row = document.createElement("div"); row.className = "sel-item";
    const t = document.createElement("span"); t.textContent = m.title;
    const x = document.createElement("button"); x.textContent = "✕"; x.title = "Убрать";
    x.onclick = () => { pk.picked = pk.picked.filter((p) => p.id !== m.project_id); const c = document.querySelector(`.mod[data-id="${m.project_id}"]`); if (c) { c.classList.remove("on"); c.querySelector(".plus").textContent = "+"; } pkResolve(); };
    row.append(t, x); box.append(row);
    for (const d of pk.resolved.filter((q) => q.dep && q.needed_by === m.project_id)) {
      const r2 = document.createElement("div"); r2.className = "sel-item dep"; const s2 = document.createElement("span"); s2.textContent = "+ " + d.title + " (зависимость)"; r2.append(s2); box.append(r2);
    }
  }
}
async function pkSavedList() {
  const box = $("pkSaved"); box.innerHTML = ""; let list = [];
  try { list = (await invoke("pack_list")) || []; } catch (_) {}
  for (const p of list) {
    const r = document.createElement("div"); r.className = "row"; const s = document.createElement("span"); s.textContent = `${p.name} · ${p.minecraft} ${p.loader} · ${p.mods.length}`; s.title = s.textContent;
    const go = document.createElement("button"); go.className = "go"; go.textContent = "▶"; go.title = "Установить и играть";
    go.onclick = () => pkPlay(p);
    const fo = document.createElement("button"); fo.textContent = "📁"; fo.title = "Папка сборки"; fo.onclick = () => invoke("open_pack_folder", { name: p.name }).catch((e) => pkMsg(String(e)));
    const x = document.createElement("button"); x.textContent = "✕"; x.title = "Удалить сборку";
    x.onclick = async () => { await invoke("pack_delete", { name: p.name }); pkSavedList(); };
    r.append(s, go, fo, x); box.append(r);
  }
}
function initPacks() {
  $("pkLoader").querySelectorAll("button").forEach((b) => b.onclick = () => {
    $("pkLoader").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b)); pk.loader = b.dataset.l; pkReset();
  });
  $("pkMc").addEventListener("change", pkReset);
  $("pkSource").querySelectorAll("button").forEach((b) => b.onclick = () => {
    $("pkSource").querySelectorAll("button").forEach((x) => x.classList.toggle("on", x === b)); pk.source = b.dataset.s; pkReset();
  });
  invoke("mc_versions").then((v) => {
    const ok = (v || []).filter((x) => { const m = x.split("."); return m[0] === "1" && +m[1] >= 17; }).slice(0, 40);
    if (!ok.length) return;
    const cur = $("pkMc").value;
    $("pkMc").innerHTML = ok.map((x) => `<option>${x}</option>`).join("");
    $("pkMc").value = ok.includes(cur) ? cur : ok[0];
    if ($("pkMc").value !== cur) pkReset();
  }).catch(() => {});
  $("pkSearch").addEventListener("input", () => { clearTimeout(pk.timer); pk.timer = setTimeout(() => { pk.query = $("pkSearch").value.trim(); pkLoad(false); }, 420); });
  $("pkMore").onclick = () => pkLoad(true);
  $("pkCreate").onclick = async () => {
    const name = $("pkName").value.trim();
    if (!name) { pkMsg("Введите название сборки"); $("pkName").focus(); return; }
    try {
      await invoke("pack_save", { pack: { name, minecraft: pkMc(), loader: pk.loader, mods: pk.resolved.map((m) => m.entry) } });
      pkMsg(`Сборка «${name}» сохранена (${pk.resolved.length} модов). Нажмите ▶ в списке ниже, чтобы установить и играть.`, true); pkSavedList();
    } catch (e) { pkMsg(String(e)); }
  };
  pkRenderSel(); pkSavedList();
}
async function pkPlay(p) {
  const nick = $("nick").value.trim();
  if (busy) { pkMsg("Уже идёт установка или игра."); return; }
  if (!validNick(nick)) { pkMsg("Сначала введите ник на вкладке «Играть» (3–16 символов, латиница, цифры, «_»)."); return; }
  pkMsg(""); setBusy(true); $("pkProg").textContent = "Готовлюсь…";
  try { await invoke("pack_play", { name: p.name, nickname: nick }); $("pkProg").textContent = "Игра запущена."; }
  catch (e) { setBusy(false); $("pkProg").textContent = ""; pkMsg(String(e)); }
}
function pkReset() { pk.picked = []; pk.resolved = []; pkRenderSel(); pkMsg(""); pkLoad(false); }
