// Linux twin of perf-ab/gui-bench.mjs for the #1621 proof: one editor session of a build,
// preview frames at given instants (canvas readback), then N s of playback with the paint probe.
// node gui.mjs --app <bin> --profile <dir> --project <file> --out <prefix> [--seek 2,7] [--play 20]
import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { parseArgs } from "node:util";
import { connect, sleep, waitTarget } from "./cdp.mjs";

const { values: a } = parseArgs({
	options: {
		app: { type: "string" }, profile: { type: "string" }, project: { type: "string" },
		out: { type: "string" }, seek: { type: "string", default: "" }, play: { type: "string", default: "0" },
	},
});
const HERE = path.dirname(new URL(import.meta.url).pathname);
const projDir = path.join(a.profile, "projects");
fs.rmSync(projDir, { recursive: true, force: true });
fs.mkdirSync(projDir, { recursive: true });
fs.copyFileSync(a.project, path.join(projDir, path.basename(a.project)));
fs.writeFileSync(path.join(a.profile, "editor-window.json"),
	JSON.stringify({ x: 0, y: 0, width: 1920, height: 1080, maximized: true }));
const port = 9300 + Math.floor(Math.random() * 500);
const log = fs.openSync(`${a.out}.app.log`, "w");
const app = spawn(a.app, [`--user-data-dir=${a.profile}`, `--remote-debugging-port=${port}`, `--ozone-platform=${process.env.OZONE ?? "wayland"}`],
	{ stdio: ["ignore", log, log], detached: true });
const until = async (fn, ms = 60000) => {
	const end = Date.now() + ms;
	while (Date.now() < end) { try { if (await fn()) return; } catch {} await sleep(20); }
	throw new Error(`timeout: ${fn}`);
};
const result = { project: path.basename(a.project) };
try {
	const hud = await connect(await waitTarget(port, (ts) => ts.find((t) => t.url.includes("hud-overlay")), 90000));
	await until(() => hud.evaluate(`!!document.querySelector('[data-testid="launch-record-button"]')`));
	await sleep(1000);
	await hud.evaluate("void window.electronAPI.switchToEditor(), true").catch(() => {});
	const ed = await connect(await waitTarget(port, (ts) => ts.find((t) => t.url.includes("windowType=editor")), 90000));
	await ed.evaluate(fs.readFileSync(path.join(HERE, "probe.js"), "utf8"));
	// Open the project as a user does: drop the .openscreen file on the empty editor.
	await until(() => ed.evaluate("/drop a saved project/i.test(document.body.innerText)"), 60000);
	await ed.evaluate("(() => { const i = document.createElement('input'); i.type = 'file'; i.id = '__proofIn'; document.body.appendChild(i); return true; })()");
	const { root } = await ed.send("DOM.getDocument", {});
	const { nodeId } = await ed.send("DOM.querySelector", { nodeId: root.nodeId, selector: "#__proofIn" });
	await ed.send("DOM.setFileInputFiles", { nodeId, files: [path.resolve(a.project)] });
	result.dropped = await ed.evaluate(`(() => { const f = document.getElementById('__proofIn').files[0]; const dt = new DataTransfer(); dt.items.add(f);
		const w = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); let el = null; while (w.nextNode()) if (/drop a saved project/i.test(w.currentNode.textContent)) { el = w.currentNode.parentElement; break; }
		for (const type of ['dragenter', 'dragover', 'drop']) el.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true }));
		return !!el; })()`);
	await until(() => ed.evaluate("!!document.querySelector('canvas[data-painted]')"), Number(process.env.PAINT_MS ?? 120000));
	await until(() => ed.evaluate("[...document.querySelectorAll('video')].some(v => v.readyState >= 2)"));
	await sleep(3000);
	result.canvas = await ed.evaluate(`(() => { const c = document.querySelector('canvas[data-painted]'); const r = c.getBoundingClientRect(); return { w: c.width, h: c.height, cssW: r.width, cssH: r.height, dpr: devicePixelRatio }; })()`);
	result.backend = await ed.evaluate("document.querySelector('canvas[data-painted]') && window.electronAPI ? 'native' : 'unknown'");
	for (const t of a.seek.split(",").filter(Boolean).map(Number)) {
		// Seek as a user does: a click on the timeline ruler, between the second labels.
		const lab = (n) => `0:${String(n).padStart(2, "0")}`;
		const pt = await ed.evaluate(`(() => { const f = (s) => [...document.querySelectorAll('*')].find((n) => !n.childElementCount && n.textContent.trim() === s)?.getBoundingClientRect();
			const a = f('${lab(t)}'), b = f('${lab(t + 1)}'); if (!a || !b) return null; return { x: a.x + a.width / 2, dx: b.x - a.x, y: a.y + a.height / 2 }; })()`);
		if (!pt) throw new Error(`no ruler label for ${t}`);
		const tc = () => ed.evaluate("[...document.querySelectorAll('*')].map((n) => !n.childElementCount && n.textContent.trim()).find((s) => s && s.length < 16 && s.split('/').length === 2 && s.split(':').length === 3)");
		const vt = () => ed.evaluate("document.querySelector('video').currentTime");
		let x = pt.x, cur = null;
		for (let k = 0; k < 6; k++) {
			for (const type of ["mousePressed", "mouseReleased"])
				await ed.send("Input.dispatchMouseEvent", { type, x, y: pt.y, button: "left", clickCount: 1 });
			await sleep(900);
			cur = await vt();
			if (Math.abs(cur - t) < 1 / 120) break;
			x += (t - cur) * pt.dx;
		}
		const shown = cur;
		result[`timecodeAt${t}`] = shown;
		await sleep(3000);
		const url = await ed.evaluate("document.querySelector('canvas[data-painted]').toDataURL('image/png')");
		fs.writeFileSync(`${a.out}.preview-${t}s.png`, Buffer.from(url.split(",")[1], "base64"));
		result[`videoTimeAt${t}`] = await ed.evaluate("document.querySelector('video').currentTime");
	}
	const playSec = Number(a.play);
	if (playSec > 0) {
		await ed.evaluate("(() => { const v = document.querySelector('video'); v.currentTime = 0; return true; })()");
		await sleep(2000);
		await ed.evaluate("window.__bench.start(), true");
		const c0 = await ed.evaluate("[performance.now(), document.querySelector('video').currentTime]");
		await ed.key(" ", "Space", 32);
		await sleep(300);
		if (!(await ed.evaluate("[...document.querySelectorAll('video')].some(v => !v.paused)")))
			await ed.evaluate("document.querySelector('video').play().then(() => true)");
		await sleep(playSec * 1000 - 300);
		const p = await ed.evaluate("window.__bench.stop()");
		const c1 = await ed.evaluate("[performance.now(), document.querySelector('video').currentTime]");
		const win = (p.t1 - p.t0) / 1000;
		const gaps = p.draw.slice(1).map((x, i) => x - p.draw[i]).sort((x, y) => x - y);
		result.play = {
			wallSec: win, mediaSec: c1[1] - c0[1], draws: p.draw.length, rafs: p.raf.length,
			fps: p.draw.length / win, rafFps: p.raf.length / win,
			p50Ms: gaps[Math.floor(gaps.length * 0.5)], p95Ms: gaps[Math.floor(gaps.length * 0.95)],
			over50ms: gaps.filter((g) => g > 50).length, longTasks: p.lt.length, shared: p.shared, readback: p.readback,
		};
	}
	result.ok = true;
} catch (e) {
	result.ok = false;
	result.error = String(e?.stack ?? e);
	try {
		const t = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()).find((x) => x.url.includes("windowType=editor"));
		if (t) { const c = await connect(t); result.dom = await c.evaluate("new Promise(r => { let n = 0; const f = () => { n++; requestAnimationFrame(f); }; requestAnimationFrame(f); setTimeout(() => r(JSON.stringify({raf1s: n, vis: document.visibilityState, canvases:[...document.querySelectorAll('canvas')].map(c=>({w:c.width,h:c.height,ds:{...c.dataset}})), text: document.body.innerText.slice(0,200)})), 1000); })"); }
	} catch (x) { result.domError = String(x); }
} finally {
	if (process.env.KEEP && !result.ok) console.error(`kept on port ${port}`);
	else try { process.kill(-app.pid, "SIGKILL"); } catch {}
	fs.writeFileSync(`${a.out}.json`, JSON.stringify(result, null, 1));
	console.log(JSON.stringify(result));
	process.exit(0);
}
