// node variants.mjs <projectsDir> <outDir>: from gen-projects' heavy project, writes the proof set.
import fs from "node:fs";
import path from "node:path";
const [inDir, outDir] = process.argv.slice(2);
fs.mkdirSync(outDir, { recursive: true });
const heavy = fs.readdirSync(inDir).map((f) => JSON.parse(fs.readFileSync(path.join(inDir, f), "utf8")))
	.find((d) => d.project.title === "bench-heavy");
const presets = {
	none: [0, 0, 0, 0, 0, "#000000"],
	close: [0, 4, 14, 0, 0.5, "#0b1220"],
	soft: [0, 12, 32, 0, 0.35, "#000000"],
	lifted: [0, 22, 52, -4, 0.4, "#0b1220"],
	floating: [0, 40, 88, -14, 0.38, "#0b1220"],
	ambient: [0, 2, 64, 4, 0.24, "#0b1220"],
};
const DUR = Number(process.env.DUR ?? 12);
const cut = (d) => {
	const c = d.timeline.clips[0];
	c.sourceEndSec = c.timelineEndSec = DUR;
	const keep = (r) => r.startMs < DUR * 1000;
	const clamp = (r) => ({ ...r, endMs: Math.min(r.endMs, DUR * 1000), sourceEndSec: Math.min(r.sourceEndSec, DUR) });
	d.zoomRanges = d.zoomRanges.filter(keep).map(clamp);
	d.annotations = d.annotations.filter(keep).map(clamp);
	d.audioTracks = d.audioTracks.map(clamp);
};
const write = (name, extra) => {
	const d = structuredClone(heavy);
	cut(d);
	d.project.id = `proj_${name}`;
	d.project.title = name;
	Object.assign(d.legacyEditor, extra);
	fs.writeFileSync(path.join(outDir, `${name}.openscreen`), JSON.stringify(d, null, 1));
};
write("ref-noshadow", {});
write("ref-legacy03", { webcamShadowIntensity: 0.3 });
for (const [id, [ox, oy, blur, spread, opacity, color]] of Object.entries(presets))
	write(`preset-${id}`, {
		webcamShadowPreset: id, webcamShadowOffsetX: ox, webcamShadowOffsetY: oy, webcamShadowBlur: blur,
		webcamShadowSpread: spread, webcamShadowOpacity: opacity, webcamShadowColor: color,
	});
