// Assemble a standalone preview from release binaries. No build, tag or publication.
// See technical-documentation/engineering/native-windows-preview.md.
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { checkWinNoRedistDependency, importedDlls } from "./before-pack.cjs";
import { nativeLicenses, sha256 } from "./windows-preview/licenses.mjs";

const ROOT = path.resolve(import.meta.dirname, "..");
const SDK = path.join(ROOT, "crates/thirdparty/ffmpeg-n8.1.2-win64-lgpl-shared");
const BIN = path.join(ROOT, "electron/native/bin/win32-x64");
const APP = "openscreen-win.exe";
const LOCALES = "ar cs de en es fa fr it ja-JP ko-KR nl pl pt-BR ru tr vi zh-CN zh-TW".split(" ");
const NAMESPACES = "common dialogs editor launch settings shortcuts timeline".split(" ");
const FONTS = "Caveat IBMPlexMono Inter Lora Oswald Vazirmatn".split(" ");
const REDIST = [
	"msvcp140.dll",
	"msvcp140_1.dll",
	"vcruntime140.dll",
	"vcruntime140_1.dll",
	"vcomp140.dll",
];
const FFMPEG = [
	"avcodec-62.dll",
	"avdevice-62.dll",
	"avfilter-11.dll",
	"avformat-62.dll",
	"avutil-60.dll",
	"swresample-6.dll",
	"swscale-9.dll",
];
const SPEECH = [
	"whisper-stt-server.exe",
	"whisper.dll",
	"ggml.dll",
	"ggml-base.dll",
	"ggml-cpu.dll",
	"ggml-vulkan.dll",
	"vulkan-1.dll",
	"VulkanRT-License.txt",
	"onnxruntime.dll",
];

// Never copy the build, public, recordings or profiles directories wholesale.
export function previewInputs(exe, runtime) {
	const sources = new Map([[APP, exe]]);
	for (const name of ["openscreen-cli.exe", "openscreen-mcp.exe"]) {
		sources.set(name, path.join(path.dirname(exe), name));
	}
	for (const name of ["cursor-sampler.exe", "wgc-capture.exe"]) {
		sources.set(name, path.join(BIN, name));
	}
	for (const name of SPEECH) sources.set(name, path.join(runtime, name));
	for (const name of FFMPEG) sources.set(name, path.join(SDK, "bin", name));
	sources.set("ffmpeg-shared.exe", path.join(SDK, "bin/ffmpeg.exe"));
	for (const lang of LOCALES) {
		for (const ns of NAMESPACES) {
			const name = `locales/${lang}/${ns}.json`;
			sources.set(name, path.join(ROOT, "src/i18n", name));
		}
	}
	const asset = (name) => sources.set(`public/${name}`, path.join(ROOT, "public", name));
	for (let i = 1; i <= 18; i++) {
		asset(`wallpapers/wallpaper${i}.jpg`);
		asset(`wallpapers/thumbs/wallpaper${i}.jpg`);
	}
	for (const font of FONTS) {
		for (const suffix of ["Regular.ttf", "Bold.ttf", "OFL.txt"]) asset(`fonts/${font}-${suffix}`);
	}
	for (const style of [
		"default",
		"glass-lens",
		"pixel-candy",
		"pop-coral",
		"prism-glow",
		"star-sprout",
		"studio-ink",
	]) {
		asset(`cursors/${style}/arrow.png`);
		asset(`cursors/${style}/pointer.png`);
	}
	for (const shape of [
		"app-starting",
		"closed-hand",
		"crosshair",
		"help",
		"move",
		"not-allowed",
		"open-hand",
		"resize-ew",
		"resize-nesw",
		"resize-ns",
		"resize-nwse",
		"text",
		"up-arrow",
		"wait",
	]) {
		asset(`cursors/default/${shape}.png`);
	}
	asset("mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx");
	asset("cursors/touch/disk.png");
	asset("mediapipe/selfie_segmentation/selfie_segmentation_landscape.onnx");
	asset("sounds/click-down.wav");
	asset("sounds/click-up.wav");
	sources.set("LICENSE", path.join(ROOT, "LICENSE"));
	sources.set("public/fonts/Geist-OFL.txt", path.join(ROOT, "src/assets/fonts/OFL.txt"));
	sources.set("THIRD-PARTY-NOTICES.md", path.join(ROOT, "scripts/windows-preview/NOTICES.md"));
	sources.set(
		"README.md",
		path.join(ROOT, "technical-documentation/engineering/native-windows-preview-notes.md"),
	);
	return sources;
}

function readMetadata(work) {
	const raw = execFileSync(
		"cargo",
		[
			"metadata",
			"--locked",
			"--offline",
			"--format-version",
			"1",
			"--manifest-path",
			"Cargo.toml",
			"--features",
			"openscreen-win/compositor-bridge,openscreen-cli/compositor-bridge",
			"--filter-platform",
			"x86_64-pc-windows-msvc",
		],
		{
			cwd: path.join(ROOT, "crates"),
			env: { ...process.env, CARGO_TARGET_DIR: path.join(work, "metadata") },
			maxBuffer: 32 * 1024 * 1024,
			windowsHide: true,
		},
	);
	return JSON.parse(raw);
}

export function previewIdentity(version, testOnly) {
	if (!/^3\.\d+\.\d+-(?:preview|rc)\.[1-9]\d*$/.test(version)) {
		throw new Error(`Expected an OpenScreen 3 preview version, got ${version}`);
	}
	return {
		version,
		// Electron RCs compare every published tag as SemVer. Stay below them and outside v*.
		tag: testOnly ? null : `0.0.0-native.${version.replace("-", ".")}`,
		archive: `OpenScreen-3-Windows-x64${testOnly ? ".TEST-ONLY" : ""}.zip`,
		testOnly,
	};
}

function checkWindowsBinaries(stage) {
	checkWinNoRedistDependency(stage);
	const imports = importedDlls(path.join(stage, APP)).map((item) => item.toLowerCase());
	if (!imports.includes("avcodec-62.dll") || !imports.includes("avformat-62.dll")) {
		throw new Error("Rebuild openscreen-win with --features compositor-bridge");
	}
}

function fileEntry(name, source) {
	if (!fs.lstatSync(source).isFile()) throw new Error(`Invalid input for ${name}`);
	const bytes = fs.readFileSync(source);
	if (!bytes.length) throw new Error(`Empty package input: ${name}`);
	if (name.endsWith(".json")) JSON.parse(bytes.toString("utf8"));
	if (name.endsWith(".exe") || name.endsWith(".dll")) {
		const home = os.homedir();
		if (bytes.includes(home) || bytes.includes(Buffer.from(home, "utf16le"))) {
			console.warn(`Warning: ${name} contains a local build path. Check Rust path remapping.`);
		}
	}
	return { name, bytes: bytes.length, sha256: sha256(bytes) };
}

export function verifyExtraction(folder, files) {
	const actual = fs
		.readdirSync(folder, { recursive: true, withFileTypes: true })
		.filter((item) => !item.isDirectory());
	if (actual.length !== files.length) throw new Error("Unexpected ZIP contents");
	for (const entry of files) {
		const extracted = fs.readFileSync(path.join(folder, entry.name));
		if (sha256(extracted) !== entry.sha256) throw new Error(`SHA-256 mismatch: ${entry.name}`);
	}
}

export function smokeEnvironment(profile, systemRoot) {
	return {
		SystemRoot: systemRoot,
		WINDIR: systemRoot,
		PATH: `${systemRoot}\\System32;${systemRoot}`,
		USERPROFILE: profile,
		APPDATA: profile,
		LOCALAPPDATA: profile,
		HOME: profile,
		TEMP: profile,
		TMP: profile,
	};
}

function smoke(folder, profile) {
	fs.mkdirSync(profile);
	const env = smokeEnvironment(profile, process.env.SystemRoot);
	const run = (name, args, expected = 0) => {
		const result = spawnSync(path.join(folder, name), args, {
			env,
			cwd: folder,
			windowsHide: true,
			timeout: 30000,
			encoding: "utf8",
		});
		if (result.error) throw result.error;
		if (result.status !== expected) {
			throw new Error(`${name} returned ${result.status}. ${result.stderr}`);
		}
		return result;
	};
	for (const name of ["openscreen-cli.exe", "openscreen-mcp.exe"]) {
		const { stdout, stderr } = run(name, ["--help"]);
		if (!(stdout + stderr).includes("--projects-dir")) {
			throw new Error(name + " failed its project support smoke check");
		}
	}
	const ffmpeg = "ffmpeg-shared.exe";
	const version = run(ffmpeg, ["-version"]).stdout;
	if (
		!version.includes("n8.1.2-34-g9b6c8969e0-20260731") ||
		!version.includes("--enable-shared") ||
		/--enable-(gpl|nonfree)/.test(version) ||
		!run(ffmpeg, ["-hide_banner", "-L"]).stdout.includes("Lesser General Public License")
	) {
		throw new Error("Unexpected FFmpeg build. Check the FFmpeg pin and licence.");
	}
	run(ffmpeg, [
		"-v",
		"error",
		"-f",
		"lavfi",
		"-i",
		"testsrc2=size=128x72",
		"-frames:v",
		"2",
		"-f",
		"null",
		"-",
	]);
	// Loading the server without a model must reach its argument parser and exit before it binds.
	if (!run("whisper-stt-server.exe", [], 2).stderr.includes("--model")) {
		throw new Error("Whisper server did not reach its model check");
	}
	for (const locale of ["fr", "ar"]) {
		const summary = JSON.parse(run(APP, ["--smoke-offscreen", "--locale", locale]).stdout);
		if (
			summary.mode !== "smoke-offscreen" ||
			!summary.zeroCopyValid ||
			summary.locale !== locale ||
			!(summary.localeStringsCount > 0)
		) {
			throw new Error(`Failed offscreen smoke test for ${locale}`);
		}
		console.log(summary);
	}
}

async function buildArchive(work, options) {
	const metadata = readMetadata(work);
	const app = metadata.packages.find((pkg) => pkg.name === "openscreen-win");
	const identity = previewIdentity(app.version, Boolean(options["test-exe"]));
	const output = path.resolve(options.output);
	const target = path.join(output, identity.archive);
	if (fs.existsSync(target) || fs.existsSync(`${target}.sha256`)) {
		throw new Error("Choose an output directory without an existing ZIP or checksum.");
	}
	const exe = options["test-exe"] || path.join(ROOT, "crates/target/release", APP);
	const inputs = previewInputs(path.resolve(exe), path.resolve(options.runtime || BIN));
	execFileSync(
		process.execPath,
		[path.join(ROOT, "scripts/stage-vcomp-runtime.mjs"), "--arch=x64", `--bin-root=${work}`],
		{ windowsHide: true },
	);
	for (const name of REDIST) inputs.set(name, path.join(work, "win32-x64", name));
	const licenses = await nativeLicenses(metadata, SDK, options["license-cache"]);
	const writeInput = (name, data) => {
		const file = path.join(work, name);
		fs.writeFileSync(file, data);
		inputs.set(name, file);
	};
	writeInput("THIRD-PARTY-LICENSES.txt", licenses);
	const files = [...inputs.keys()].sort().map((name) => fileEntry(name, inputs.get(name)));
	const manifest = { schema: "openscreen-windows-preview/v1", ...identity, files };
	writeInput("bundle-manifest.json", `${JSON.stringify(manifest, null, 2)}\n`);

	// Stream from the originals to avoid a second full copy of the ~260 MiB payload.
	// Only this temporary file contains source paths. It is never a ZIP input.
	const paths = path.join(work, "inputs.json");
	fs.writeFileSync(paths, JSON.stringify(Object.fromEntries(inputs)));
	const archive = path.join(work, identity.archive);
	const extract = path.join(work, "extracted", "win32-x64");
	execFileSync(
		"pwsh.exe",
		[
			"-NoLogo",
			"-NoProfile",
			"-File",
			path.join(ROOT, "scripts/windows-preview/archive.ps1"),
			"-Inputs",
			paths,
			"-Archive",
			archive,
			"-Extract",
			extract,
		],
		{ windowsHide: true, stdio: "inherit" },
	);
	verifyExtraction(extract, [
		fileEntry("bundle-manifest.json", inputs.get("bundle-manifest.json")),
		...files,
	]);
	checkWindowsBinaries(extract);
	smoke(extract, path.join(work, "isolated-profile"));
	const checksum = `${sha256(fs.readFileSync(archive))}  ${identity.archive}\n`;
	fs.mkdirSync(output, { recursive: true });
	fs.copyFileSync(archive, target, fs.constants.COPYFILE_EXCL);
	fs.writeFileSync(`${target}.sha256`, checksum, { flag: "wx" });
	console.log(`Verified ${target}\n${checksum}`);
}

async function main() {
	if (process.platform !== "win32") throw new Error("Build the Windows preview on Windows.");
	const { values } = parseArgs({
		options: {
			output: { type: "string" },
			runtime: { type: "string" },
			"test-exe": { type: "string" },
			"license-cache": { type: "string" },
		},
	});
	if (!values.output) throw new Error("Specify --output <directory>");
	const temp = fs.realpathSync(os.tmpdir());
	const work = fs.mkdtempSync(path.join(temp, "openscreen-preview-"));
	try {
		await buildArchive(work, values);
	} finally {
		if (fs.realpathSync(work) === work && path.dirname(work) === temp) {
			fs.rmSync(work, { recursive: true, force: true, maxRetries: 3 });
		}
	}
}

if (process.argv[1] && import.meta.url === pathToFileURL(fs.realpathSync(process.argv[1])).href) {
	await main();
}
