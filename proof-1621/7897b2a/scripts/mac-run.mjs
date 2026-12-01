// node mac-run.mjs <addon.node> <dump.json> export <out.mp4>
// node mac-run.mjs <addon.node> <dump.json> preview <outPrefix> <w> <h> <t1,t2,...> <playSec>
// The compositor addon straight from Node: exportMulti as `openscreen export` calls it, and the
// live preview view (createView/setScene/readFrame) the editor's canvas is fed from.
import fs from "node:fs";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const [addonPath, dumpPath, mode, out, W, H, seeks, play] = process.argv.slice(2);
const A = require(addonPath);
const d = JSON.parse(fs.readFileSync(dumpPath, "utf8"));
d.params = Object.fromEntries(Object.entries(d.params).filter(([, v]) => v != null));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
if (mode === "export") {
	const t0 = performance.now();
	const stats = await A.exportMulti(d.clips, out, d.scene, d.params, null, null);
	console.log(JSON.stringify({ wallSec: (performance.now() - t0) / 1000, stats }));
} else {
	const c = d.clips[0];
	const id = A.createView({ x: 0, y: 0, width: Number(W), height: Number(H) }, c.screenPath, c.webcamPath, d.cursorPath);
	A.setScene(id, d.scene);
	A.setActiveClip(id, c.screenPath, c.webcamPath, c.webcamOffsetSec, 0, 0);
	let gen = 0;
	const res = { seeks: {} };
	for (const t of seeks.split(",").map(Number)) {
		A.setPlaying(id, false);
		A.presentTime(id, t);
		let f = null;
		const end = Date.now() + 20000;
		while (Date.now() < end) {
			const p = A.readFrame(id, gen);
			if (p) { gen = p.gen; if (Math.abs(p.sourceTimeSec - t) < 0.01) f = p; }
			if (f && Date.now() > end - 17000) break;
			await sleep(5);
		}
		if (!f) throw new Error(`no frame at ${t}`);
		fs.writeFileSync(`${out}.preview-${t}s.rgba`, f.data);
		res.seeks[t] = { w: f.width, h: f.height, sourceTimeSec: f.sourceTimeSec };
	}
	const sec = Number(play);
	if (sec > 0) {
		A.presentTime(id, 0);
		await sleep(1000);
		A.setPlaying(id, true);
		const times = [];
		let first = null, last = null;
		const t0 = performance.now();
		while (performance.now() - t0 < sec * 1000) {
			const p = A.readFrame(id, gen);
			if (p) { gen = p.gen; times.push(performance.now()); first ??= p.sourceTimeSec; last = p.sourceTimeSec; }
			await sleep(1);
		}
		A.setPlaying(id, false);
		const gaps = times.slice(1).map((x, i) => x - times[i]).sort((a, b) => a - b);
		const win = (times.at(-1) - times[0]) / 1000;
		res.play = { frames: times.length, fps: (times.length - 1) / win, mediaSec: last - first, p50Ms: gaps[Math.floor(gaps.length / 2)], p95Ms: gaps[Math.floor(gaps.length * 0.95)], over50ms: gaps.filter((g) => g > 50).length };
	}
	A.destroyView(id);
	console.log(JSON.stringify(res));
}
process.exit(0);
