#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

export const DEFAULT_DURATION_SEC = 15;
export const DEFAULT_FPS = 60;
export const DEFAULT_SCREEN_WIDTH = 1920;
export const DEFAULT_SCREEN_HEIGHT = 1080;
export const DEFAULT_WEBCAM_WIDTH = 1280;
export const DEFAULT_WEBCAM_HEIGHT = 720;
export const DEFAULT_WEBCAM_FPS = 30;

export const GOLDEN_CLICKS = [
	{ timeMs: 2000, cx: 0.25, cy: 0.35, label: "CLICK 1 @ 2.0s" },
	{ timeMs: 6000, cx: 0.75, cy: 0.45, label: "CLICK 2 @ 6.0s" },
	{ timeMs: 10000, cx: 0.5, cy: 0.7, label: "CLICK 3 @ 10.0s" },
];

function lerp(a, b, t) {
	return a + (b - a) * t;
}

function smoothstep(t) {
	const clamped = Math.max(0, Math.min(1, t));
	return clamped * clamped * (3 - 2 * clamped);
}

function round4(value) {
	return Math.round(value * 10000) / 10000;
}

/**
 * Build the deterministic FFmpeg filter_complex string for `screen.mp4`.
 * Uses a 120px calibration grid, fixed click target markers, frame counter,
 * monotonic pts timecode, and an overlay-masked progress bar.
 */
export function buildScreenFiltergraph({
	durationSec = DEFAULT_DURATION_SEC,
	fps = DEFAULT_FPS,
	width = DEFAULT_SCREEN_WIDTH,
	height = DEFAULT_SCREEN_HEIGHT,
} = {}) {
	const barX = 120;
	const barY = Math.round(height * 0.84);
	const barW = width - barX * 2;
	const barH = 36;

	const clickBoxes = GOLDEN_CLICKS.map((click, index) => {
		const boxSize = 72;
		const bx = Math.round(click.cx * width - boxSize / 2);
		const by = Math.round(click.cy * height - boxSize / 2);
		const labelY = Math.max(24, by - 30);
		return [
			`drawbox=x=${bx}:y=${by}:w=${boxSize}:h=${boxSize}:color=#38bdf8@0.9:t=4`,
			`drawtext=text='C${index + 1} ${(click.timeMs / 1000).toFixed(1)}s':x=${bx}:y=${labelY}:fontsize=22:fontcolor=#e2e8f0`,
		].join(",");
	}).join(",");

	const totalFrames = Math.round(durationSec * fps);
	const baseChain = [
		"[0:v]drawgrid=width=120:height=120:thickness=1:color=#1e293b",
		`drawbox=x=24:y=24:w=40:h=40:color=#22c55e:t=fill`,
		`drawbox=x=${width - 64}:y=24:w=40:h=40:color=#eab308:t=fill`,
		`drawbox=x=24:y=${height - 64}:w=40:h=40:color=#ef4444:t=fill`,
		`drawbox=x=${width - 64}:y=${height - 64}:w=40:h=40:color=#3b82f6:t=fill`,
		`drawbox=x=${barX}:y=${barY}:w=${barW}:h=${barH}:color=#1e293b:t=fill`,
		clickBoxes,
		`drawtext=text='OPENSCREEN GOLDEN TIMECODE  ${width}x${height}@${fps}':x=120:y=68:fontsize=34:fontcolor=#94a3b8`,
		`drawtext=text='FRAME %{eif\\:n\\:d\\:4} / ${String(totalFrames).padStart(4, "0")}':x=120:y=130:fontsize=64:fontcolor=#f8fafc`,
		`drawtext=text='TC %{pts\\:hms}':x=120:y=215:fontsize=54:fontcolor=#34b27b`,
	].join(",");

	return [
		`${baseChain}[bg]`,
		`[bg][1:v]overlay=x='${barX}-${barW}*(1-t/${durationSec})':y=${barY}:shortest=1[prog]`,
		`[prog]drawbox=x=0:y=${barY - 4}:w=${barX}:h=${barH + 8}:color=#0f172a:t=fill[v]`,
	].join(";");
}

/**
 * Build the deterministic FFmpeg filter_complex string for synced `webcam.mp4`.
 */
export function buildWebcamFiltergraph({
	durationSec = DEFAULT_DURATION_SEC,
	fps = DEFAULT_WEBCAM_FPS,
	width = DEFAULT_WEBCAM_WIDTH,
	height = DEFAULT_WEBCAM_HEIGHT,
} = {}) {
	const totalFrames = Math.round(durationSec * fps);
	const markerSize = 48;
	const maxTravelX = width - markerSize - 80;
	const baseChain = [
		`[0:v]drawgrid=width=80:height=80:thickness=1:color=#1e3a5f`,
		`drawbox=x=20:y=20:w=${width - 40}:h=${height - 40}:color=#14b8a6:t=4`,
		`drawtext=text='WEBCAM SYNCED FEED  ${width}x${height}@${fps}':x=60:y=60:fontsize=32:fontcolor=#ccfbf1`,
		`drawtext=text='CAM FRAME %{eif\\:n\\:d\\:4} / ${String(totalFrames).padStart(4, "0")}':x=60:y=120:fontsize=48:fontcolor=#ffffff`,
		`drawtext=text='CAM TC %{pts\\:hms}':x=60:y=190:fontsize=42:fontcolor=#5eead4`,
	].join(",");

	return [
		`${baseChain}[cam_bg]`,
		`[cam_bg][1:v]overlay=x='40+${maxTravelX}*(t/${durationSec})':y=${height - 120}:shortest=1[v]`,
	].join(";");
}

/**
 * Build deterministic audio filter expression with 220 Hz carrier and 880 Hz click ticks
 * at 2.0s, 6.0s, and 10.0s so A/V alignment can be measured by waveform or spectrum.
 */
export function buildAudioSourceExpression() {
	const clickGate = GOLDEN_CLICKS.map(
		(c) => `lt(abs(t-${(c.timeMs / 1000).toFixed(1)}),0.04)`,
	).join("+");
	const channel = `0.03*sin(2*PI*220*t)+0.25*(${clickGate})*sin(2*PI*880*t)`;
	return `${channel}|${channel}`;
}

/**
 * Generate deterministic cursor telemetry (`version: 2`, `provider: "native"`)
 * matching `electron/media/cursorSidecar.ts` with clicks at 2s, 6s, and 10s.
 */
export function buildCursorTelemetry({
	durationSec = DEFAULT_DURATION_SEC,
	fps = DEFAULT_FPS,
} = {}) {
	const totalMs = Math.round(durationSec * 1000);
	const stepMs = 1000 / fps;
	const waypoints = [
		{ timeMs: 0, cx: 0.15, cy: 0.2 },
		{ timeMs: 1600, cx: 0.25, cy: 0.35 },
		{ timeMs: 2400, cx: 0.25, cy: 0.35 },
		{ timeMs: 5600, cx: 0.75, cy: 0.45 },
		{ timeMs: 6400, cx: 0.75, cy: 0.45 },
		{ timeMs: 9600, cx: 0.5, cy: 0.7 },
		{ timeMs: 10400, cx: 0.5, cy: 0.7 },
		{ timeMs: totalMs, cx: 0.85, cy: 0.8 },
	];

	function positionAt(timeMs) {
		for (let i = 0; i < waypoints.length - 1; i++) {
			const curr = waypoints[i];
			const next = waypoints[i + 1];
			if (timeMs >= curr.timeMs && timeMs <= next.timeMs) {
				const span = Math.max(1, next.timeMs - curr.timeMs);
				const t = smoothstep((timeMs - curr.timeMs) / span);
				return {
					cx: round4(lerp(curr.cx, next.cx, t)),
					cy: round4(lerp(curr.cy, next.cy, t)),
				};
			}
		}
		const last = waypoints[waypoints.length - 1];
		return { cx: last.cx, cy: last.cy };
	}

	const clickByTime = new Map(GOLDEN_CLICKS.map((c) => [c.timeMs, c]));
	const mouseupByTime = new Map(GOLDEN_CLICKS.map((c) => [c.timeMs + 80, c]));

	const timestamps = new Set();
	for (let frame = 0; frame * stepMs <= totalMs; frame++) {
		timestamps.add(Math.round(frame * stepMs));
	}
	for (const click of GOLDEN_CLICKS) {
		timestamps.add(click.timeMs);
		timestamps.add(click.timeMs + 80);
	}

	const sortedTimes = [...timestamps].sort((a, b) => a - b);
	const samples = sortedTimes.map((timeMs) => {
		const click = clickByTime.get(timeMs);
		const mouseup = mouseupByTime.get(timeMs);
		const pos = click
			? { cx: click.cx, cy: click.cy }
			: mouseup
				? { cx: mouseup.cx, cy: mouseup.cy }
				: positionAt(timeMs);

		let interactionType = "move";
		if (click) interactionType = "click";
		else if (mouseup) interactionType = "mouseup";

		const cursorType = click || mouseup ? "pointer" : "arrow";
		return {
			timeMs,
			cx: pos.cx,
			cy: pos.cy,
			assetId: null,
			visible: true,
			cursorType,
			interactionType,
		};
	});

	return {
		version: 2,
		provider: "native",
		samples,
		assets: [],
	};
}

/**
 * Build a valid OpenScreen v2 project JSON (`PROJECT_VERSION = 2`) exercising
 * Full Camera, Zoom, Trim, Speed, and Annotation regions.
 */
export function buildSampleProject({
	screenVideoPath,
	webcamVideoPath,
	durationSec = DEFAULT_DURATION_SEC,
} = {}) {
	const durationMs = Math.round(durationSec * 1000);
	const clampEnd = (ms) => Math.min(durationMs, ms);

	return {
		version: 2,
		media: {
			screenVideoPath,
			webcamVideoPath,
			cursorCaptureMode: "editable-overlay",
		},
		editor: {
			wallpaper: "#0f172a",
			wallpaperMotion: "none",
			shadowIntensity: 0.45,
			backgroundBlur: 0,
			motionBlurAmount: 0.35,
			depthOfField: false,
			borderRadius: 12,
			padding: 40,
			cropRegion: { x: 0, y: 0, width: 1, height: 1 },
			zoomRegions: [
				{
					id: "zoom-1",
					startMs: 1600,
					endMs: clampEnd(3200),
					depth: 2,
					focus: { cx: GOLDEN_CLICKS[0].cx, cy: GOLDEN_CLICKS[0].cy },
					focusMode: "manual",
					source: "manual",
				},
				{
					id: "zoom-2",
					startMs: 9500,
					endMs: clampEnd(11800),
					depth: 3,
					focus: { cx: GOLDEN_CLICKS[2].cx, cy: GOLDEN_CLICKS[2].cy },
					focusMode: "manual",
					source: "manual",
				},
			],
			cameraFullscreenRegions: [
				{
					id: "cam-full-1",
					startMs: 3500,
					endMs: clampEnd(5500),
				},
			],
			autoZoomEnabled: true,
			autoFocusAll: false,
			trimRegions: [
				{
					id: "trim-1",
					startMs: Math.min(durationMs - 1000, 12500),
					endMs: clampEnd(13500),
				},
			],
			speedRegions: [
				{
					id: "speed-1",
					startMs: 7000,
					endMs: clampEnd(9000),
					speed: 1.5,
				},
			],
			annotationRegions: [
				{
					id: "ann-1",
					startMs: 500,
					endMs: clampEnd(2500),
					type: "text",
					content: "Golden Timecode Click 1",
					textContent: "Golden Timecode Click 1",
					position: { x: 50, y: 15 },
					size: { width: 32, height: 12 },
					style: {
						color: "#ffffff",
						backgroundColor: "#0f172a",
						fontSize: 32,
						fontFamily: "Inter",
						fontWeight: "bold",
						fontStyle: "normal",
						textDecoration: "none",
						textAlign: "center",
						textAnimation: "none",
					},
					zIndex: 1,
				},
			],
			aspectRatio: "16:9",
			webcamLayoutPreset: "picture-in-picture",
			webcamMaskShape: "rounded",
			webcamMirrored: false,
			webcamReactiveZoom: true,
			webcamSizePreset: 35,
			webcamPosition: { cx: 0.86, cy: 0.8 },
			exportQuality: "source",
			exportFormat: "mp4",
			gifFrameRate: 15,
			gifLoop: true,
			gifSizePreset: "medium",
			cursorTheme: "default",
		},
	};
}

/**
 * Construct the full deterministic generation plan without executing FFmpeg or writing files.
 */
export function buildFixturePlan({
	outDir = "golden-timecode",
	durationSec = DEFAULT_DURATION_SEC,
	fps = DEFAULT_FPS,
	width = DEFAULT_SCREEN_WIDTH,
	height = DEFAULT_SCREEN_HEIGHT,
	webcamWidth = DEFAULT_WEBCAM_WIDTH,
	webcamHeight = DEFAULT_WEBCAM_HEIGHT,
	webcamFps = DEFAULT_WEBCAM_FPS,
} = {}) {
	const resolvedOutDir = resolve(outDir);
	const screenVideoPath = join(resolvedOutDir, "screen.mp4");
	const webcamVideoPath = join(resolvedOutDir, "webcam.mp4");
	const cursorPath = `${screenVideoPath}.cursor.json`;
	const projectPath = join(resolvedOutDir, "project.openscreen");
	const manifestPath = join(resolvedOutDir, "manifest.json");

	const screenFiltergraph = buildScreenFiltergraph({ durationSec, fps, width, height });
	const webcamFiltergraph = buildWebcamFiltergraph({
		durationSec,
		fps: webcamFps,
		width: webcamWidth,
		height: webcamHeight,
	});
	const audioExpr = buildAudioSourceExpression();

	const screenFfmpegArgs = [
		"-y",
		"-hide_banner",
		"-f",
		"lavfi",
		"-i",
		`color=c=#0f172a:s=${width}x${height}:r=${fps}:d=${durationSec}`,
		"-f",
		"lavfi",
		"-i",
		`color=c=#34b27b:s=${width - 240}x36:r=${fps}:d=${durationSec}`,
		"-f",
		"lavfi",
		"-i",
		`aevalsrc='${audioExpr}':c=stereo:s=48000:d=${durationSec}`,
		"-filter_complex",
		screenFiltergraph,
		"-map",
		"[v]",
		"-map",
		"2:a",
		"-c:v",
		"libx264",
		"-preset",
		"veryfast",
		"-pix_fmt",
		"yuv420p",
		"-g",
		String(fps),
		"-c:a",
		"aac",
		"-b:a",
		"192k",
		"-ar",
		"48000",
		"-movflags",
		"+faststart",
		screenVideoPath,
	];

	const webcamFfmpegArgs = [
		"-y",
		"-hide_banner",
		"-f",
		"lavfi",
		"-i",
		`color=c=#0b132b:s=${webcamWidth}x${webcamHeight}:r=${webcamFps}:d=${durationSec}`,
		"-f",
		"lavfi",
		"-i",
		`color=c=#2dd4bf:s=48x48:r=${webcamFps}:d=${durationSec}`,
		"-filter_complex",
		webcamFiltergraph,
		"-map",
		"[v]",
		"-c:v",
		"libx264",
		"-preset",
		"veryfast",
		"-pix_fmt",
		"yuv420p",
		"-g",
		String(webcamFps),
		"-an",
		"-movflags",
		"+faststart",
		webcamVideoPath,
	];

	const cursorTelemetry = buildCursorTelemetry({ durationSec, fps });
	const project = buildSampleProject({
		screenVideoPath,
		webcamVideoPath,
		durationSec,
	});

	return {
		outDir: resolvedOutDir,
		durationSec,
		fps,
		screen: { width, height, fps, path: screenVideoPath, filtergraph: screenFiltergraph },
		webcam: {
			width: webcamWidth,
			height: webcamHeight,
			fps: webcamFps,
			path: webcamVideoPath,
			filtergraph: webcamFiltergraph,
		},
		ffmpegCommands: {
			screen: { command: "ffmpeg", args: screenFfmpegArgs },
			webcam: { command: "ffmpeg", args: webcamFfmpegArgs },
		},
		cursorTelemetry,
		project,
		files: {
			screenVideoPath,
			webcamVideoPath,
			cursorPath,
			projectPath,
			manifestPath,
		},
	};
}

function sha256File(filePath) {
	return createHash("sha256").update(readFileSync(filePath)).digest("hex");
}

/**
 * Execute the golden timecode fixture generator or return the dry-run plan.
 */
export function generateGoldenTimecode(options = {}) {
	const plan = buildFixturePlan(options);
	if (options.dryRun) {
		return { dryRun: true, plan };
	}

	const exec = options.execFileSyncImpl ?? execFileSync;
	mkdirSync(plan.outDir, { recursive: true });

	exec(plan.ffmpegCommands.screen.command, plan.ffmpegCommands.screen.args, {
		stdio: options.quiet ? "pipe" : "inherit",
	});
	exec(plan.ffmpegCommands.webcam.command, plan.ffmpegCommands.webcam.args, {
		stdio: options.quiet ? "pipe" : "inherit",
	});

	writeFileSync(
		plan.files.cursorPath,
		`${JSON.stringify(plan.cursorTelemetry, null, 2)}\n`,
		"utf8",
	);
	writeFileSync(plan.files.projectPath, `${JSON.stringify(plan.project, null, 2)}\n`, "utf8");

	const manifest = {
		generator: "generate-golden-timecode.mjs",
		durationSec: plan.durationSec,
		fps: plan.fps,
		clicksMs: GOLDEN_CLICKS.map((c) => c.timeMs),
		sha256: {
			"screen.mp4": sha256File(plan.files.screenVideoPath),
			"webcam.mp4": sha256File(plan.files.webcamVideoPath),
			"screen.mp4.cursor.json": sha256File(plan.files.cursorPath),
			"project.openscreen": sha256File(plan.files.projectPath),
		},
	};
	writeFileSync(plan.files.manifestPath, `${JSON.stringify(manifest, null, 2)}\n`, "utf8");

	return { dryRun: false, plan, manifest };
}

export function parseCliArgs(argv) {
	const { values } = parseArgs({
		args: argv,
		options: {
			out: { type: "string", default: "golden-timecode" },
			duration: { type: "string", default: String(DEFAULT_DURATION_SEC) },
			fps: { type: "string", default: String(DEFAULT_FPS) },
			"dry-run": { type: "boolean", default: false },
			"plan-json": { type: "boolean", default: false },
			help: { type: "boolean", short: "h", default: false },
		},
		strict: true,
	});

	const durationSec = Number(values.duration);
	const fps = Number(values.fps);
	if (!Number.isFinite(durationSec) || durationSec <= 0) {
		throw new Error(`Invalid --duration value: ${values.duration}`);
	}
	if (!Number.isFinite(fps) || fps <= 0) {
		throw new Error(`Invalid --fps value: ${values.fps}`);
	}

	return {
		outDir: values.out,
		durationSec,
		fps,
		dryRun: Boolean(values["dry-run"]),
		planJson: Boolean(values["plan-json"]),
		help: Boolean(values.help),
	};
}

function main() {
	const parsed = parseCliArgs(process.argv.slice(2));
	if (parsed.help) {
		console.log(
			"Usage: node scripts/qa/generate-golden-timecode.mjs [--out <dir>] [--duration 15] [--fps 60] [--dry-run] [--plan-json]",
		);
		return;
	}

	const result = generateGoldenTimecode({
		outDir: parsed.outDir,
		durationSec: parsed.durationSec,
		fps: parsed.fps,
		dryRun: parsed.dryRun,
		quiet: parsed.planJson,
	});

	if (parsed.planJson) {
		console.log(JSON.stringify(result, null, 2));
		return;
	}

	const mode = result.dryRun ? "Dry-run plan" : "Generated golden timecode fixture";
	console.log(`${mode} at ${result.plan.outDir}`);
	console.log(
		`  screen: ${result.plan.screen.width}x${result.plan.screen.height}@${result.plan.screen.fps} (${result.plan.durationSec}s)`,
	);
	console.log(
		`  webcam: ${result.plan.webcam.width}x${result.plan.webcam.height}@${result.plan.webcam.fps} (${result.plan.durationSec}s)`,
	);
	console.log(`  cursor samples: ${result.plan.cursorTelemetry.samples.length}`);
	console.log(`  project: ${result.plan.files.projectPath}`);
}

const isEntrypoint =
	process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isEntrypoint) {
	main();
}
