#!/usr/bin/env node
// Generate the OpenScreen V3 UI SSOT JSON + interactive clickable HTML guideline
// directly from `crates/openscreen-app/src/ui_spec.rs`.
//
// Usage:
//   node scripts/generate-ui-spec.mjs          # regenerate ui-spec.json + index.html
//   node scripts/generate-ui-spec.mjs --check  # fail if checked-in files drift from ui_spec.rs

import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

const ROOT = path.resolve(import.meta.dirname, "..");
const OUT_DIR = path.join(ROOT, "technical-documentation/ui-spec");
const JSON_OUT = path.join(OUT_DIR, "ui-spec.json");
const HTML_OUT = path.join(OUT_DIR, "index.html");
const CHECK_ONLY = process.argv.includes("--check");

function loadLocaleBundle(locale) {
	const dir = path.join(ROOT, "src/i18n/locales", locale);
	const flat = {};
	if (!fs.existsSync(dir)) return flat;
	for (const file of fs.readdirSync(dir).sort()) {
		if (!file.endsWith(".json")) continue;
		const ns = file.slice(0, -5);
		const data = JSON.parse(fs.readFileSync(path.join(dir, file), "utf8"));
		const walk = (obj, prefix) => {
			for (const [k, v] of Object.entries(obj)) {
				const key = prefix ? `${prefix}.${k}` : k;
				if (v && typeof v === "object" && !Array.isArray(v)) {
					walk(v, key);
				} else if (typeof v === "string") {
					flat[key] = v;
				}
			}
		};
		walk(data, ns);
	}
	return flat;
}

function dumpSpecJson() {
	const env = { ...process.env };
	const out = execFileSync(
		"cargo",
		[
			"run",
			"--quiet",
			"--locked",
			"--manifest-path",
			path.join(ROOT, "crates/Cargo.toml"),
			"-p",
			"openscreen-app",
			"--example",
			"dump_ui_spec",
		],
		{ cwd: ROOT, env, encoding: "utf8", maxBuffer: 16 * 1024 * 1024 },
	);
	return `${out.trimEnd()}\n`;
}

function escapeJsonForScript(obj) {
	return JSON.stringify(obj).replace(/</g, "\\u003c").replace(/>/g, "\\u003e");
}

function renderHtml(spec, locales) {
	const payload = escapeJsonForScript({ spec, locales });
	return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>OpenScreen V3 — Interactive UI Spec (SSOT)</title>
<style>
  :root {
    --bg: #0c0e14;
    --panel: #131722;
    --panel-2: #191f2e;
    --border: #262e42;
    --text: #eef2f7;
    --muted: #8c98ad;
    --mint: #10b981;
    --mint-soft: rgba(16, 185, 129, 0.16);
    --blue: #3b82f6;
    --amber: #f59e0b;
    --amber-soft: rgba(245, 158, 11, 0.16);
    --red: #ef4444;
    --red-soft: rgba(239, 68, 68, 0.16);
    --radius: 12px;
  }
  * { box-sizing: border-box; }
  body {
    margin: 0;
    font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    background: var(--bg);
    color: var(--text);
    display: grid;
    grid-template-columns: 270px 1fr;
    min-height: 100vh;
  }
  aside {
    border-right: 1px solid var(--border);
    background: #0f121b;
    padding: 18px 14px;
    display: flex;
    flex-direction: column;
    gap: 14px;
    position: sticky;
    top: 0;
    height: 100vh;
    overflow-y: auto;
  }
  .brand { display: flex; align-items: center; gap: 10px; padding: 4px 6px; }
  .brand-dot {
    width: 12px; height: 12px; border-radius: 999px;
    background: var(--mint); box-shadow: 0 0 12px var(--mint);
  }
  .brand h1 { font-size: 15px; margin: 0; letter-spacing: -0.01em; }
  .brand small { display: block; font-size: 11px; color: var(--muted); }
  .scorecards { display: grid; grid-template-columns: repeat(3, 1fr); gap: 6px; }
  .score {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 8px 6px;
    text-align: center;
  }
  .score .os { font-size: 10px; text-transform: uppercase; color: var(--muted); font-weight: 600; }
  .score .pct { font-size: 16px; font-weight: 700; margin: 2px 0; }
  .score .sub { font-size: 10px; color: var(--muted); }
  .nav { display: flex; flex-direction: column; gap: 4px; }
  .nav button {
    all: unset;
    cursor: pointer;
    padding: 9px 10px;
    border-radius: 9px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 13px;
    color: #cdd5e3;
    border: 1px solid transparent;
  }
  .nav button:hover { background: var(--panel); }
  .nav button.active {
    background: var(--mint-soft);
    border-color: rgba(16, 185, 129, 0.45);
    color: #fff;
    font-weight: 600;
  }
  .pills { display: flex; gap: 4px; }
  .pill {
    font-size: 10px; font-weight: 700; padding: 2px 6px; border-radius: 999px;
    border: 1px solid var(--border); background: var(--panel-2); color: var(--muted);
  }
  .pill.p0 { background: var(--red-soft); border-color: rgba(239,68,68,.45); color: #fca5a5; }
  .pill.p1 { background: var(--amber-soft); border-color: rgba(245,158,11,.45); color: #fcd34d; }
  .pill.ok { background: var(--mint-soft); border-color: rgba(16,185,129,.45); color: #6ee7b7; }
  main { padding: 20px 26px 60px; max-width: 1320px; width: 100%; }
  .simbar {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 12px 14px;
    display: flex;
    flex-wrap: wrap;
    gap: 10px 14px;
    align-items: center;
    margin-bottom: 18px;
    position: sticky;
    top: 12px;
    z-index: 10;
    backdrop-filter: blur(10px);
  }
  .sim-group { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); }
  .sim-group label { display: inline-flex; align-items: center; gap: 5px; cursor: pointer; color: var(--text); }
  select, input[type="search"] {
    background: var(--panel-2);
    color: var(--text);
    border: 1px solid var(--border);
    border-radius: 7px;
    padding: 5px 8px;
    font-size: 12px;
  }
  .surface-hdr { margin-bottom: 16px; }
  .surface-hdr h2 { margin: 0 0 4px; font-size: 20px; }
  .surface-hdr p { margin: 0; font-size: 13px; color: var(--muted); }
  .groups { display: flex; flex-direction: column; gap: 16px; }
  .group-card {
    background: var(--panel);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 14px 16px;
  }
  .group-card h3 {
    margin: 0 0 12px;
    font-size: 12px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    display: flex;
    justify-content: space-between;
  }
  .ctrl-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(310px, 1fr));
    gap: 10px;
  }
  .ctrl {
    background: var(--panel-2);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    transition: opacity .15s, border-color .15s;
  }
  .ctrl.dim { opacity: 0.36; }
  .ctrl.has-p0 { border-color: rgba(239, 68, 68, 0.55); }
  .ctrl.has-p1 { border-color: rgba(245, 158, 11, 0.45); }
  .ctrl-top { display: flex; justify-content: space-between; align-items: flex-start; gap: 8px; }
  .ctrl-title { font-size: 13px; font-weight: 600; color: #f8fafc; }
  .ctrl-id {
    font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
    font-size: 11px;
    color: #93c5fd;
    background: rgba(59, 130, 246, 0.12);
    padding: 2px 6px;
    border-radius: 6px;
    white-space: nowrap;
  }
  .mock-widget { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; min-height: 28px; }
  .mock-btn {
    background: #232b3e; border: 1px solid #33405b; color: #eef2f7;
    border-radius: 7px; padding: 4px 10px; font-size: 12px; cursor: pointer;
  }
  .mock-btn.primary { background: var(--mint); color: #052e1f; border-color: var(--mint); font-weight: 600; }
  .mock-toggle {
    display: inline-flex; align-items: center; gap: 6px; font-size: 12px; cursor: pointer;
  }
  .switch {
    width: 32px; height: 18px; border-radius: 999px; background: #334155;
    position: relative; transition: background .15s;
  }
  .switch.on { background: var(--mint); }
  .switch::after {
    content: ""; position: absolute; width: 14px; height: 14px; border-radius: 50%;
    background: #fff; top: 2px; left: 2px; transition: transform .15s;
  }
  .switch.on::after { transform: translateX(14px); }
  .vu { display: inline-flex; gap: 2px; align-items: center; height: 16px; }
  .vu span { width: 5px; height: 100%; border-radius: 2px; background: #2d3748; }
  .vu span.lit { background: var(--mint); }
  .vu span.warn { background: var(--amber); }
  .vu span.peak { background: var(--red); }
  .os-row { display: flex; flex-wrap: wrap; gap: 5px; align-items: center; margin-top: auto; }
  .os-chip {
    font-size: 10px; font-weight: 700; padding: 2px 7px; border-radius: 6px;
    border: 1px solid var(--border);
  }
  .os-chip.wired { background: var(--mint-soft); border-color: rgba(16,185,129,.4); color: #6ee7b7; }
  .os-chip.p0 { background: var(--red-soft); border-color: rgba(239,68,68,.5); color: #fca5a5; }
  .os-chip.p1 { background: var(--amber-soft); border-color: rgba(245,158,11,.5); color: #fcd34d; }
  .os-chip.na { background: transparent; color: #56637a; }
  .gap-notes { font-size: 11px; color: #cbd5e1; border-top: 1px dashed var(--border); padding-top: 6px; display: flex; flex-direction: column; gap: 3px; }
  .gap-notes code { color: #94a3b8; font-size: 10px; }
  .meta-tags { display: flex; flex-wrap: wrap; gap: 4px; font-size: 10px; color: var(--muted); }
  .meta-tags span { background: rgba(255,255,255,0.04); padding: 1px 6px; border-radius: 5px; }
</style>
</head>
<body>
<aside>
  <div class="brand">
    <div class="brand-dot"></div>
    <div>
      <h1>OpenScreen UI Spec</h1>
      <small id="ver-line">SSOT · v3</small>
    </div>
  </div>
  <div class="scorecards" id="scorecards"></div>
  <div class="nav" id="surface-nav"></div>
</aside>
<main>
  <div class="simbar">
    <div class="sim-group">
      <span>OS:</span>
      <select id="f-os">
        <option value="all">All 3 OSes</option>
        <option value="windows">Windows</option>
        <option value="macos">macOS</option>
        <option value="linux">Linux</option>
      </select>
    </div>
    <div class="sim-group">
      <span>Locale:</span>
      <select id="f-loc">
        <option value="en">EN</option>
        <option value="fr">FR</option>
      </select>
    </div>
    <div class="sim-group">
      <span>Filter:</span>
      <select id="f-gap">
        <option value="all">All controls</option>
        <option value="gaps">Gaps only</option>
        <option value="p0">P0 gaps only</option>
      </select>
    </div>
    <div class="sim-group"><label><input type="checkbox" id="s-rec" /> Recording</label></div>
    <div class="sim-group"><label><input type="checkbox" id="s-upd" checked /> Update ready</label></div>
    <div class="sim-group"><label><input type="checkbox" id="s-managed" /> Managed (Store/Flatpak)</label></div>
    <div class="sim-group"><label><input type="checkbox" id="s-cam" checked /> Camera</label></div>
    <div class="sim-group"><label><input type="checkbox" id="s-mic" checked /> Mic</label></div>
    <div class="sim-group"><label><input type="checkbox" id="s-onnx" checked /> ONNX</label></div>
    <div class="sim-group"><input type="search" id="f-q" placeholder="Search id or label..." /></div>
  </div>
  <div class="surface-hdr">
    <h2 id="s-title"></h2>
    <p id="s-desc"></p>
  </div>
  <div class="groups" id="groups"></div>
</main>
<script>
const DATA = ${payload};
const { spec, locales } = DATA;
const PLATFORMS = ["windows", "macos", "linux"];
const state = {
  surfaceId: spec.surfaces[0].id,
  os: "all",
  locale: "en",
  gapFilter: "all",
  recording: false,
  updateReady: true,
  managed: false,
  camera: true,
  mic: true,
  onnx: true,
  query: "",
  toggles: {},
};

const gapMap = new Map();
for (const g of spec.knownGaps) {
  gapMap.set(g.platform + ":" + g.controlId, g);
}

function applies(scope, os) {
  if (scope === "all") return true;
  if (scope === "win_and_macos") return os === "windows" || os === "macos";
  if (scope === "macos_only") return os === "macos";
  if (scope === "linux_only") return os === "linux";
  if (scope === "windows_only") return os === "windows";
  return true;
}

function isVisible(ctrl) {
  for (const r of ctrl.visibility) {
    if (r === "when_idle" && state.recording) return false;
    if (r === "when_recording" && !state.recording) return false;
    if (r === "when_update_ready" && !state.updateReady) return false;
    if (r === "not_managed_channel" && state.managed) return false;
    if (r === "when_has_camera" && !state.camera) return false;
    if (r === "when_mic_enabled" && !state.mic) return false;
    if (r === "when_onnx_available" && !state.onnx) return false;
  }
  return true;
}

function resolveLabel(ctrl) {
  if (ctrl.i18nKey && locales[state.locale] && locales[state.locale][ctrl.i18nKey]) {
    return locales[state.locale][ctrl.i18nKey];
  }
  return ctrl.label;
}

function renderScorecards() {
  document.getElementById("ver-line").textContent = "SSOT · v" + spec.version + " · " + spec.surfaces.reduce((a,s)=>a+s.controls.length,0) + " controls";
  const box = document.getElementById("scorecards");
  box.innerHTML = "";
  for (const os of PLATFORMS) {
    let req = 0, p0 = 0, p1 = 0;
    for (const s of spec.surfaces) {
      for (const c of s.controls) {
        if (!applies(c.scope, os)) continue;
        req++;
        const g = gapMap.get(os + ":" + c.id);
        if (g?.priority === "P0") p0++;
        else if (g?.priority === "P1") p1++;
      }
    }
    const wired = req - p0 - p1;
    const pct = Math.round((wired / Math.max(1, req)) * 100);
    const el = document.createElement("div");
    el.className = "score";
    el.innerHTML = '<div class="os">' + os.slice(0,3) + '</div><div class="pct" style="color:' + (p0 ? '#fca5a5' : '#6ee7b7') + '">' + pct + '%</div><div class="sub">' + p0 + ' P0 · ' + p1 + ' P1</div>';
    box.appendChild(el);
  }
}

function renderNav() {
  const nav = document.getElementById("surface-nav");
  nav.innerHTML = "";
  for (const s of spec.surfaces) {
    let p0 = 0, p1 = 0;
    const targetOses = state.os === "all" ? PLATFORMS : [state.os];
    for (const c of s.controls) {
      for (const os of targetOses) {
        const g = gapMap.get(os + ":" + c.id);
        if (g?.priority === "P0") p0++;
        else if (g?.priority === "P1") p1++;
      }
    }
    const btn = document.createElement("button");
    if (s.id === state.surfaceId) btn.className = "active";
    btn.innerHTML = '<span>' + s.title + '</span><span class="pills">' +
      (p0 ? '<span class="pill p0">' + p0 + ' P0</span>' : '') +
      (p1 ? '<span class="pill p1">' + p1 + ' P1</span>' : '') +
      (!p0 && !p1 ? '<span class="pill ok">OK</span>' : '') +
      '</span>';
    btn.onclick = () => { state.surfaceId = s.id; render(); };
    nav.appendChild(btn);
  }
}

function renderMockWidget(ctrl, label) {
  const wrap = document.createElement("div");
  wrap.className = "mock-widget";
  if (ctrl.kind === "toggle") {
    const on = state.toggles[ctrl.id] ?? true;
    const t = document.createElement("div");
    t.className = "mock-toggle";
    t.innerHTML = '<div class="switch ' + (on ? 'on' : '') + '"></div><span>' + (on ? 'On' : 'Off') + '</span>';
    t.onclick = () => { state.toggles[ctrl.id] = !on; render(); };
    wrap.appendChild(t);
  } else if (ctrl.kind === "meter") {
    const vu = document.createElement("div");
    vu.className = "vu";
    for (let i = 0; i < 12; i++) {
      const s = document.createElement("span");
      if (i < 7) s.className = "lit";
      else if (i < 9) s.className = "warn";
      else if (i === 9) s.className = "peak";
      vu.appendChild(s);
    }
    wrap.appendChild(vu);
  } else if (ctrl.kind === "dropdown" || ctrl.kind === "tab") {
    const opts = ctrl.options.length ? ctrl.options : [label];
    for (const o of opts) {
      const b = document.createElement("button");
      b.className = "mock-btn" + (o === opts[0] ? " primary" : "");
      b.textContent = o;
      wrap.appendChild(b);
    }
  } else if (ctrl.kind === "slider") {
    const inp = document.createElement("input");
    inp.type = "range"; inp.min = 0; inp.max = 100; inp.value = 50;
    wrap.appendChild(inp);
  } else if (ctrl.kind === "text_input") {
    const inp = document.createElement("input");
    inp.type = "search"; inp.placeholder = label; inp.style.width = "100%";
    wrap.appendChild(inp);
  } else {
    const b = document.createElement("button");
    b.className = "mock-btn" + (ctrl.id.includes("start") || ctrl.id.includes("export") || ctrl.id.includes("update") ? " primary" : "");
    b.textContent = label;
    wrap.appendChild(b);
  }
  return wrap;
}

function renderSurface() {
  const surface = spec.surfaces.find(s => s.id === state.surfaceId) || spec.surfaces[0];
  document.getElementById("s-title").textContent = surface.title;
  document.getElementById("s-desc").textContent = surface.description;
  const groupsEl = document.getElementById("groups");
  groupsEl.innerHTML = "";

  const byGroup = new Map();
  const q = state.query.trim().toLowerCase();
  const targetOses = state.os === "all" ? PLATFORMS : [state.os];

  for (const c of surface.controls) {
    if (state.os !== "all" && !applies(c.scope, state.os)) continue;
    const gaps = targetOses.map(os => gapMap.get(os + ":" + c.id)).filter(Boolean);
    if (state.gapFilter === "gaps" && gaps.length === 0) continue;
    if (state.gapFilter === "p0" && !gaps.some(g => g.priority === "P0")) continue;
    if (q && !(c.id.toLowerCase().includes(q) || c.label.toLowerCase().includes(q) || c.group.toLowerCase().includes(q))) continue;
    if (!byGroup.has(c.group)) byGroup.set(c.group, []);
    byGroup.get(c.group).push({ ctrl: c, gaps });
  }

  for (const [groupName, items] of byGroup) {
    const card = document.createElement("section");
    card.className = "group-card";
    card.innerHTML = '<h3><span>' + groupName + '</span><span>' + items.length + ' controls</span></h3>';
    const grid = document.createElement("div");
    grid.className = "ctrl-grid";
    for (const { ctrl, gaps } of items) {
      const label = resolveLabel(ctrl);
      const vis = isVisible(ctrl);
      const hasP0 = gaps.some(g => g.priority === "P0");
      const hasP1 = !hasP0 && gaps.length > 0;
      const el = document.createElement("div");
      el.className = "ctrl" + (vis ? "" : " dim") + (hasP0 ? " has-p0" : hasP1 ? " has-p1" : "");
      el.innerHTML = '<div class="ctrl-top"><div class="ctrl-title"></div><span class="ctrl-id"></span></div>';
      el.querySelector(".ctrl-title").textContent = label;
      el.querySelector(".ctrl-id").textContent = ctrl.id;
      el.appendChild(renderMockWidget(ctrl, label));

      const meta = document.createElement("div");
      meta.className = "meta-tags";
      meta.innerHTML = '<span>' + ctrl.kind + '</span><span>scope:' + ctrl.scope + '</span>' +
        ctrl.visibility.filter(v => v !== "always").map(v => '<span>' + v + '</span>').join("");
      el.appendChild(meta);

      const osRow = document.createElement("div");
      osRow.className = "os-row";
      for (const os of PLATFORMS) {
        const chip = document.createElement("span");
        if (!applies(ctrl.scope, os)) {
          chip.className = "os-chip na";
          chip.textContent = os.slice(0,3).toUpperCase() + " N/A";
        } else {
          const g = gapMap.get(os + ":" + ctrl.id);
          if (g) {
            chip.className = "os-chip " + g.priority.toLowerCase();
            chip.textContent = os.slice(0,3).toUpperCase() + " " + g.priority;
            chip.title = g.sourceRef + " — " + g.reason;
          } else {
            chip.className = "os-chip wired";
            chip.textContent = os.slice(0,3).toUpperCase() + " ✓";
          }
        }
        osRow.appendChild(chip);
      }
      el.appendChild(osRow);

      if (gaps.length > 0) {
        const notes = document.createElement("div");
        notes.className = "gap-notes";
        for (const g of gaps) {
          const line = document.createElement("div");
          line.innerHTML = '<strong>[' + g.platform.toUpperCase() + ' ' + g.priority + ']</strong> ' + g.reason + ' <code>(' + g.sourceRef + ')</code>';
          notes.appendChild(line);
        }
        el.appendChild(notes);
      }
      grid.appendChild(el);
    }
    card.appendChild(grid);
    groupsEl.appendChild(card);
  }
}

function render() {
  renderScorecards();
  renderNav();
  renderSurface();
}

document.getElementById("f-os").onchange = e => { state.os = e.target.value; render(); };
document.getElementById("f-loc").onchange = e => { state.locale = e.target.value; render(); };
document.getElementById("f-gap").onchange = e => { state.gapFilter = e.target.value; render(); };
document.getElementById("s-rec").onchange = e => { state.recording = e.target.checked; render(); };
document.getElementById("s-upd").onchange = e => { state.updateReady = e.target.checked; render(); };
document.getElementById("s-managed").onchange = e => { state.managed = e.target.checked; render(); };
document.getElementById("s-cam").onchange = e => { state.camera = e.target.checked; render(); };
document.getElementById("s-mic").onchange = e => { state.mic = e.target.checked; render(); };
document.getElementById("s-onnx").onchange = e => { state.onnx = e.target.checked; render(); };
document.getElementById("f-q").oninput = e => { state.query = e.target.value; render(); };

render();
</script>
</body>
</html>
`;
}

function main() {
	const jsonText = dumpSpecJson();
	const spec = JSON.parse(jsonText);
	const locales = {
		en: loadLocaleBundle("en"),
		fr: loadLocaleBundle("fr"),
	};
	const htmlText = renderHtml(spec, locales);

	if (CHECK_ONLY) {
		const norm = (s) => s.replace(/\r\n/g, "\n");
		const curJson = fs.existsSync(JSON_OUT) ? norm(fs.readFileSync(JSON_OUT, "utf8")) : "";
		const curHtml = fs.existsSync(HTML_OUT) ? norm(fs.readFileSync(HTML_OUT, "utf8")) : "";
		if (curJson !== norm(jsonText) || curHtml !== norm(htmlText)) {
			console.error(
				"UI spec artifacts are out of date! Run: node scripts/generate-ui-spec.mjs",
			);
			process.exit(1);
		}
		console.log("UI spec JSON & interactive HTML are strictly in sync with ui_spec.rs");
		return;
	}

	fs.mkdirSync(OUT_DIR, { recursive: true });
	fs.writeFileSync(JSON_OUT, jsonText, "utf8");
	fs.writeFileSync(HTML_OUT, htmlText, "utf8");
	const total = spec.surfaces.reduce((acc, s) => acc + s.controls.length, 0);
	console.log(
		`Generated ${path.relative(ROOT, JSON_OUT)} and ${path.relative(ROOT, HTML_OUT)} (${spec.surfaces.length} surfaces, ${total} controls, ${spec.knownGaps.length} tracked gaps)`,
	);
}

main();
