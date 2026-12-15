const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let busy = false;
let tgUrl = "";

// ---------- снег ----------
(function snow() {
  const c = $("snow"), x = c.getContext("2d");
  let w, h, flakes = [];
  const resize = () => { w = c.width = innerWidth; h = c.height = innerHeight; };
  addEventListener("resize", resize); resize();
  for (let i = 0; i < 90; i++)
    flakes.push({ x: Math.random() * w, y: Math.random() * h, r: 1 + Math.random() * 2.6, v: .4 + Math.random() * 1.1, s: Math.random() * 6 });
  (function frame() {
    x.clearRect(0, 0, w, h);
    x.fillStyle = "rgba(255,255,255,.8)";
    for (const f of flakes) {
      f.y += f.v; f.s += .01; f.x += Math.sin(f.s) * .4;
      if (f.y > h) { f.y = -5; f.x = Math.random() * w; }
      x.beginPath(); x.arc(f.x, f.y, f.r, 0, 7); x.fill();
    }
    requestAnimationFrame(frame);
  })();
})();

// ---------- вспомогательное ----------
const validNick = (n) => /^[A-Za-z0-9_]{3,16}$/.test(n);
function setBusy(b) {
  busy = b;
  $("play").disabled = b; $("repair").disabled = b; $("nick").disabled = b; $("ram").disabled = b;
  $("progressBox").classList.toggle("hidden", !b);
}
function showError(msg) {
  const e = $("error");
  if (!msg) { e.classList.add("hidden"); return; }
  e.textContent = msg; e.classList.remove("hidden");
}
function ramLabel(mb) { return (mb / 1024).toFixed(mb % 1024 ? 1 : 0) + " ГБ"; }

$("ram").addEventListener("input", () => { $("ramVal").textContent = ramLabel(+$("ram").value); });
$("nick").addEventListener("input", () => {
  const ok = !$("nick").value || validNick($("nick").value);
  $("nickHint").classList.toggle("bad", !ok);
});

// ---------- прогресс ----------
listen("progress", (e) => {
  const p = e.payload, fill = $("barFill");
  if (p.total > 0) {
    fill.classList.remove("indeterminate");
    fill.style.width = Math.round((p.done / p.total) * 100) + "%";
    $("progressText").textContent = `${p.message} ${p.done} / ${p.total}`;
  } else {
    fill.classList.add("indeterminate"); fill.style.width = "";
    $("progressText").textContent = p.message;
  }
});

listen("game-exit", (e) => {
  setBusy(false);
  if (e.payload !== 0) {
    showError(`Игра закрылась с кодом ${e.payload}. Журнал: «Папка игры» → logs → launcher-game.log. Если сборка повреждена, нажмите «Починить сборку».`);
  }
  loadInfo();
});

// ---------- действия ----------
$("play").addEventListener("click", async () => {
  const nick = $("nick").value.trim();
  if (!validNick(nick)) { $("nickHint").classList.add("bad"); $("nick").focus(); return; }
  showError(""); setBusy(true);
  $("progressText").textContent = "Готовлюсь…";
  try {
    await invoke("play", { nickname: nick, ramMb: +$("ram").value });
    $("progressText").textContent = "Игра запущена. Это окно можно свернуть.";
  } catch (err) { setBusy(false); showError(String(err)); }
});

$("repair").addEventListener("click", async () => {
  showError(""); setBusy(true);
  try { await invoke("repair"); $("progressText").textContent = "Готово: сборка проверена."; setTimeout(() => setBusy(false), 1200); }
  catch (err) { setBusy(false); showError(String(err)); }
  loadInfo();
});

$("folder").addEventListener("click", () => invoke("open_game_folder").catch((e) => showError(String(e))));
$("tg").addEventListener("click", () => tgUrl && invoke("open_url", { url: tgUrl }).catch((e) => showError(String(e))));

// ---------- загрузка данных ----------
async function loadInfo() {
  try {
    const info = await invoke("pack_info");
    const m = info.manifest;
    $("packName").textContent = m.name;
    const state = info.installed
      ? (info.installed === m.version ? "установлена последняя версия" : `будет обновлено: ${info.installed} → ${m.version}`)
      : "будет установлена при первом запуске";
    $("packSub").textContent = `Minecraft ${m.minecraft} · Forge ${m.forge} · ${state}` + (info.offline ? " · нет сети (используется сохранённая копия)" : "");
    $("verChip").textContent = "v" + m.version;
    $("play").textContent = !info.installed ? "Установить и играть" : (info.installed !== m.version ? "Обновить и играть" : "Играть");
    if (m.links && m.links.telegram) { tgUrl = m.links.telegram; $("tg").classList.remove("hidden"); }
    const list = $("newsList"); list.innerHTML = "";
    for (const n of m.news || []) {
      const d = document.createElement("div"); d.className = "item";
      const t = document.createElement("b"); t.textContent = n.title;
      const s = document.createElement("small"); s.textContent = n.date || "";
      const p = document.createElement("p"); p.textContent = n.text || "";
      d.append(t, s, p); list.append(d);
    }
  } catch (err) {
    $("packSub").textContent = "Не удалось получить информацию о сборке";
    showError(String(err));
  }
}

(async () => {
  const s = await invoke("get_settings");
  $("nick").value = s.nickname === "Player" ? "" : s.nickname;
  $("ram").value = s.ram_mb; $("ramVal").textContent = ramLabel(s.ram_mb);
  loadInfo();
})();
