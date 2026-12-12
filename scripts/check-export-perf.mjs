import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, rmSync, statSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { performance } from "node:perf_hooks";

function defaultEncoder() {
	if (process.platform === "darwin") return "h264_videotoolbox";
	if (process.platform === "win32") return "h264_nvenc";
	return "h264_vaapi";
}

function parsePositiveInt(flag, raw) {
	const trimmed = raw.trim();
	const n = Number(trimmed);
	if (!trimmed || !Number.isInteger(n) || n < 1) {
		throw new Error(`${flag} must be an integer >= 1 (got ${JSON.stringify(raw)})`);
	}
	return n;
}

function parsePositiveNumber(flag, raw) {
	const trimmed = raw.trim();
	const n = Number(trimmed);
	if (!trimmed || !Number.isFinite(n) || n <= 0) {
		throw new Error(`${flag} must be a positive finite number (got ${JSON.stringify(raw)})`);
	}
	return n;
}

function parseArgs(argv) {
	const opts = {
		bin: null,
		project: null,
		loudProject: null,
		ffmpeg: "ffmpeg",
		screen: null,
		encoder: defaultEncoder(),
		reps: 2,
		maxRatio: null,
		maxTailSec: null,
		json: false,
		help: false,
	};
	for (let i = 0; i < argv.length; i++) {
		const arg = argv[i];
		const next = () => {
			if (i + 1 >= argv.length) throw new Error(`Missing value for ${arg}`);
			return argv[++i];
		};
		switch (arg) {
			case "-h":
			case "--help":
				opts.help = true;
				break;
			case "--bin":
				opts.bin = path.resolve(next());
				break;
			case "--project":
				opts.project = path.resolve(next());
				break;
			case "--loud-project":
				opts.loudProject = path.resolve(next());
				break;
			case "--ffmpeg":
				opts.ffmpeg = next();
				break;
			case "--screen":
				opts.screen = path.resolve(next());
				break;
			case "--encoder":
				opts.encoder = next();
				break;
			case "--reps":
				opts.reps = parsePositiveInt("--reps", next());
				break;
			case "--max-ratio":
				opts.maxRatio = parsePositiveNumber("--max-ratio", next());
				break;
			case "--max-tail-sec":
				opts.maxTailSec = parsePositiveNumber("--max-tail-sec", next());
				break;
			case "--json":
				opts.json = true;
				break;
			default:
				throw new Error(`Unknown option: ${arg}`);
		}
	}
	return opts;
}

function printHelp() {
	console.log(`Usage: node scripts/check-export-perf.mjs [options]

Options:
  --bin <path>            OpenScreen executable path
  --project <path>        Quiet .openscreen project path
  --loud-project <path>   Optional loud-audio .openscreen project path
  --ffmpeg <path>         FFmpeg binary for floor + probing (default: ffmpeg)
  --screen <path>         Screen MP4 for FFmpeg floor benchmark
  --encoder <name>        FFmpeg encoder (default: ${defaultEncoder()})
  --reps <N>              Timed repetitions after 1 warmup (default: 2)
  --max-ratio <float>     Fail if mean commit / ffmpeg floor exceeds ratio
  --max-tail-sec <float>  Fail if mean tail after last pct exceeds seconds
  --json                  Print raw JSON summary instead of Markdown table
  -h, --help              Show this help message`);
}

function mean(values) {
	return +(values.reduce((a, b) => a + b, 0) / values.length).toFixed(3);
}

function runFfmpegFloor(ffmpeg, screenPath, encoder, workDir, tag) {
	return new Promise((resolve, reject) => {
		const outPath = path.join(workDir, `floor-${tag}.mp4`);
		rmSync(outPath, { force: true });
		const t0 = performance.now();
		const args = ["-y", "-i", screenPath];
		if (encoder === "h264_vaapi") {
			args.push(
				"-vaapi_device",
				"/dev/dri/renderD128",
				"-vf",
				"scale=1920:1080:flags=bicubic,format=nv12,hwupload",
			);
		} else {
			args.push("-vf", "scale=1920:1080:flags=bicubic,format=yuv420p");
		}
		args.push(
			"-r",
			"60",
			"-c:v",
			encoder,
			"-b:v",
			"20M",
			"-c:a",
			"aac",
			"-b:a",
			"128k",
			"-movflags",
			"+faststart",
			outPath,
		);
		const child = spawn(ffmpeg, args, { stdio: ["ignore", "pipe", "pipe"] });
		let stderr = "";
		child.on("error", (err) => {
			rmSync(outPath, { force: true });
			reject(err);
		});
		child.stderr.on("data", (d) => {
			stderr = (stderr + d.toString()).slice(-1200);
		});
		child.on("close", (code) => {
			const wallSec = +((performance.now() - t0) / 1000).toFixed(3);
			const exists = existsSync(outPath);
			const sizeBytes = exists ? statSync(outPath).size : 0;
			rmSync(outPath, { force: true });
			if (code !== 0 || sizeBytes === 0) {
				reject(new Error(`ffmpeg floor failed (code=${code}): ${stderr}`));
				return;
			}
			resolve({ wallSec, sizeBytes });
		});
	});
}

function runOpenscreenExport(bin, ffmpeg, projectPath, workDir, userDataDir, tag, profile) {
	return new Promise((resolve, reject) => {
		const outPath = path.join(workDir, `export-${tag}.mp4`);
		rmSync(outPath, { force: true });
		const tSpawn = performance.now();
		let tStarted = null;
		let tLastPct = null;
		const profileLines = [];

		const child = spawn(
			bin,
			[
				`--user-data-dir=${userDataDir}`,
				"export",
				projectPath,
				"-o",
				outPath,
				"--quality",
				"good",
				"--json",
			],
			{
				stdio: ["ignore", "pipe", "pipe"],
				env: profile ? { ...process.env, OPENSCREEN_EXPORT_PROFILE: "1" } : process.env,
			},
		);

		child.on("error", (err) => {
			rmSync(outPath, { force: true });
			reject(err);
		});

		let outBuf = "";
		child.stdout.on("data", (chunk) => {
			outBuf += chunk.toString();
			let idx = outBuf.indexOf("\n");
			while (idx !== -1) {
				const line = outBuf.slice(0, idx).trim();
				outBuf = outBuf.slice(idx + 1);
				if (line) {
					try {
						const ev = JSON.parse(line);
						const now = performance.now();
						if (
							tStarted === null &&
							(ev.event === "started" || ev.type === "started" || ev.percentage === 0)
						) {
							tStarted = now;
						}
						if (typeof ev.percentage === "number") tLastPct = now;
					} catch {
						// ignore non-json stdout
					}
				}
				idx = outBuf.indexOf("\n");
			}
		});

		let errBuf = "";
		child.stderr.on("data", (chunk) => {
			errBuf += chunk.toString();
			let idx = errBuf.indexOf("\n");
			while (idx !== -1) {
				const line = errBuf.slice(0, idx).trim();
				errBuf = errBuf.slice(idx + 1);
				if (profile && line.includes("[profile]")) profileLines.push(line);
				idx = errBuf.indexOf("\n");
			}
		});

		child.on("close", (code) => {
			const tClose = performance.now();
			const startRef = tStarted ?? tSpawn;
			const commitWallSec = +((tClose - startRef) / 1000).toFixed(3);
			const totalWallSec = +((tClose - tSpawn) / 1000).toFixed(3);
			const tailSec = tLastPct !== null ? +((tClose - tLastPct) / 1000).toFixed(3) : 0;
			const exists = existsSync(outPath);
			const sizeBytes = exists ? statSync(outPath).size : 0;
			const probe = exists
				? spawnSync(ffmpeg, ["-hide_banner", "-i", outPath], { encoding: "utf8" })
				: null;
			const probeText = probe ? `${probe.stdout || ""}\n${probe.stderr || ""}` : "";
			const durMatch = probeText.match(/Duration:\s*([0-9:.]+)/);
			rmSync(outPath, { force: true });
			if (code !== 0 || sizeBytes === 0 || !durMatch) {
				reject(new Error(`export failed for ${tag} (code=${code}, bytes=${sizeBytes})`));
				return;
			}
			resolve({
				tag,
				commitWallSec,
				totalWallSec,
				tailSec,
				sizeBytes,
				duration: durMatch[1],
				profileLines,
			});
		});
	});
}

async function runProjectSuite(opts, label, projectPath, workDir, userDataDir) {
	const warmup = await runOpenscreenExport(
		opts.bin,
		opts.ffmpeg,
		projectPath,
		workDir,
		userDataDir,
		`${label}-warmup`,
		true,
	);
	const reps = [];
	for (let r = 1; r <= opts.reps; r++) {
		reps.push(
			await runOpenscreenExport(
				opts.bin,
				opts.ffmpeg,
				projectPath,
				workDir,
				userDataDir,
				`${label}-r${r}`,
				false,
			),
		);
	}
	return {
		label,
		meanCommitSec: mean(reps.map((r) => r.commitWallSec)),
		meanTailSec: mean(reps.map((r) => r.tailSec)),
		duration: reps[0].duration,
		commits: reps.map((r) => r.commitWallSec),
		tails: reps.map((r) => r.tailSec),
		warmupProfile: warmup.profileLines,
	};
}

async function main() {
	const opts = parseArgs(process.argv.slice(2));
	if (opts.help) {
		printHelp();
		process.exit(0);
	}
	if (!opts.bin || !opts.project) {
		printHelp();
		throw new Error("--bin and --project are required");
	}
	if (!Number.isInteger(opts.reps) || opts.reps < 1) {
		throw new Error("--reps must be an integer >= 1");
	}
	if (opts.maxRatio !== null && (!Number.isFinite(opts.maxRatio) || opts.maxRatio <= 0)) {
		throw new Error("--max-ratio must be a positive finite number");
	}
	if (opts.maxTailSec !== null && (!Number.isFinite(opts.maxTailSec) || opts.maxTailSec <= 0)) {
		throw new Error("--max-tail-sec must be a positive finite number");
	}
	if (opts.maxRatio !== null && !opts.screen) {
		throw new Error("--max-ratio requires --screen to compute the FFmpeg floor");
	}

	const workDir = path.join(os.tmpdir(), `openscreen-perf-check-${process.pid}`);
	const userDataDir = path.join(workDir, "user-data");
	mkdirSync(userDataDir, { recursive: true });

	try {
		let floorSec = null;
		if (opts.screen) {
			await runFfmpegFloor(opts.ffmpeg, opts.screen, opts.encoder, workDir, "warmup");
			const floorRuns = [];
			for (let r = 1; r <= opts.reps; r++) {
				const run = await runFfmpegFloor(opts.ffmpeg, opts.screen, opts.encoder, workDir, `r${r}`);
				floorRuns.push(run.wallSec);
			}
			floorSec = mean(floorRuns);
		}

		const suites = [];
		suites.push(await runProjectSuite(opts, "quiet", opts.project, workDir, userDataDir));
		if (opts.loudProject) {
			suites.push(await runProjectSuite(opts, "loud", opts.loudProject, workDir, userDataDir));
		}

		for (const suite of suites) {
			suite.ratioVsFloor = floorSec ? +(suite.meanCommitSec / floorSec).toFixed(3) : null;
		}

		const violations = [];
		for (const suite of suites) {
			if (
				opts.maxRatio !== null &&
				suite.ratioVsFloor !== null &&
				suite.ratioVsFloor > opts.maxRatio
			) {
				violations.push(
					`${suite.label}: ratio ${suite.ratioVsFloor}x exceeds --max-ratio ${opts.maxRatio}x`,
				);
			}
			if (opts.maxTailSec !== null && suite.meanTailSec > opts.maxTailSec) {
				violations.push(
					`${suite.label}: tail ${suite.meanTailSec}s exceeds --max-tail-sec ${opts.maxTailSec}s`,
				);
			}
		}

		const output = {
			platform: `${process.platform}-${process.arch}`,
			floorEncoder: opts.screen ? opts.encoder : null,
			floorSec,
			suites,
			violations,
		};

		if (opts.json) {
			console.log(JSON.stringify(output, null, 2));
		} else {
			console.log(`Platform: ${output.platform}`);
			if (floorSec !== null) console.log(`FFmpeg floor (${opts.encoder}): ${floorSec}s`);
			console.log("| Suite | Mean Commit | Ratio vs Floor | Mean Tail | Duration |");
			console.log("|---|---:|---:|---:|---|");
			for (const s of suites) {
				const ratio = s.ratioVsFloor !== null ? `${s.ratioVsFloor}x` : "-";
				console.log(
					`| ${s.label} | ${s.meanCommitSec}s | ${ratio} | ${s.meanTailSec}s | ${s.duration} |`,
				);
			}
			if (violations.length > 0) {
				console.error("PERF BUDGET VIOLATIONS:\n" + violations.map((v) => `- ${v}`).join("\n"));
			}
		}

		if (violations.length > 0) process.exitCode = 1;
	} finally {
		rmSync(workDir, { recursive: true, force: true });
	}
}

main().catch((err) => {
	console.error(err instanceof Error ? err.message : String(err));
	process.exit(1);
});
