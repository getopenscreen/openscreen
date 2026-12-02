import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { cp, mkdir, mkdtemp, readdir, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

const sherpa = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/";
const crisp = "https://github.com/CrispStrobe/CrispASR/releases/download/v0.8.55/";
const sherpaArchives = {
	"win32-x64": [
		"win-x64-shared-MD-Release-no-tts",
		"88adaac47d3b3fe5b341634fd17f8287340d1b99e23ba1b5a57ffc0a2a38d0bc",
	],
	"win32-arm64": [
		"win-arm64-shared-MD-Release-no-tts",
		"8060e1cb8bfc27ec9b30152837208c400b763761c83ce183c0a372f34917a106",
	],
	"linux-x64": [
		"linux-x64-shared-no-tts",
		"c16987540bc90cd10bab271023b2dcfb0864892b5af74cb1c9a9c7f1c4efe3af",
	],
	"linux-arm64": [
		"linux-aarch64-shared-cpu",
		"c42748225180235bdd4ba10f8c4575b54beb8d5b26a5303bb3051026a0fe4e53",
	],
	"darwin-x64": [
		"osx-universal2-shared-no-tts",
		"9fa9f41b28b961a32ff538ae640dd54f7e92c3c2942d1a41728f36153e747ce5",
	],
	"darwin-arm64": [
		"osx-universal2-shared-no-tts",
		"9fa9f41b28b961a32ff538ae640dd54f7e92c3c2942d1a41728f36153e747ce5",
	],
};
const crispArchives = {
	"win32-x64": [
		"windows-x86_64-cpu.zip",
		"f3b9643b7874e66cd366cda81d37d101677f18ab6e3a3255ff65dae19a439740",
	],
	"linux-x64": [
		"linux-x86_64.tar.gz",
		"93fae68ebd8d22e705447ce01d4953003628ec6b42fddf446ea6892a9c6899ed",
	],
	"linux-arm64": [
		"linux-arm64.tar.gz",
		"9d70561bb67d6ff2e6922ea4ebc871b1951e3ede353c44b78a34cd1e1f801697",
	],
	"darwin-x64": [
		"macos-x86_64.tar.gz",
		"a2378f2631cdb06f397dc9692d0556c217470950b839f24d9d519af8830e14a1",
	],
	"darwin-arm64": [
		"macos-arm64.tar.gz",
		"859b22e9af4114633ddd8d6d02d6ed4c88288fa9fe908306d9c9c93deac00ef2",
	],
};

const target = process.argv[2] ?? process.platform + "-" + process.arch;
if (!Object.hasOwn(sherpaArchives, target))
	throw new Error("Unknown voice treatment target " + target);
const destination = path.resolve("electron/native/bin", target, "voice-treatment");
const work = await mkdtemp(path.join(os.tmpdir(), "openscreen-voice-runtimes-"));
const windows = target.startsWith("win32-");
const executableSuffix = windows ? ".exe" : "";

async function unpack(url, sha256, name) {
	const file = path.join(work, path.basename(url));
	console.log("Downloading " + path.basename(url));
	const response = await fetch(url);
	if (!response.ok || !response.body) throw new Error("Download failed: " + response.status);
	await pipeline(Readable.fromWeb(response.body), createWriteStream(file));
	const digest = createHash("sha256");
	for await (const chunk of createReadStream(file)) digest.update(chunk);
	if (digest.digest("hex") !== sha256) throw new Error("Archive checksum mismatch: " + name);
	const directory = path.join(work, name);
	await mkdir(directory);
	const args =
		file.endsWith(".zip") && process.platform !== "win32"
			? ["-q", file, "-d", directory]
			: ["-xf", file, "-C", directory];
	const command = args[0] === "-q" ? "unzip" : "tar";
	const result = spawnSync(command, args, { stdio: "inherit" });
	if (result.status !== 0) throw result.error ?? new Error("Could not unpack " + file);
	const [root] = await readdir(directory);
	if (!root) throw new Error("Empty archive " + file);
	return path.join(directory, root);
}

try {
	const [sherpaName, sherpaSha] = sherpaArchives[target];
	const sherpaRoot = await unpack(
		sherpa + "sherpa-onnx-v2.0.3-" + sherpaName + ".tar.bz2",
		sherpaSha,
		"sherpa",
	);
	const denoiser = path.join(destination, "dpdfnet");
	const bin = windows ? denoiser : path.join(denoiser, "bin");
	await mkdir(bin, { recursive: true });
	for (const file of await readdir(path.join(sherpaRoot, "bin"))) {
		if (file === "sherpa-onnx-offline-denoiser" + executableSuffix || file.endsWith(".dll")) {
			await cp(path.join(sherpaRoot, "bin", file), path.join(bin, file));
		}
	}
	if (!windows) {
		await cp(path.join(sherpaRoot, "lib"), path.join(denoiser, "lib"), {
			recursive: true,
			verbatimSymlinks: true,
		});
	}

	if (Object.hasOwn(crispArchives, target)) {
		const [crispName, crispSha] = crispArchives[target];
		const crispRoot = await unpack(crisp + "crispasr-" + crispName, crispSha, "crisp");
		const directory = path.join(destination, "sidon");
		await mkdir(directory, { recursive: true });
		for (const file of await readdir(crispRoot)) {
			if (
				file === "crispasr" + executableSuffix ||
				/license|notices|\.(?:dll|so|dylib)(?:\.|$)/i.test(file)
			) {
				await cp(path.join(crispRoot, file), path.join(directory, file), {
					recursive: true,
					verbatimSymlinks: true,
				});
			}
		}
	} else {
		console.log("No native CrispASR release for " + target);
	}
	console.log("Voice treatment sidecars staged at " + destination);
} finally {
	await rm(work, { recursive: true, force: true });
}
