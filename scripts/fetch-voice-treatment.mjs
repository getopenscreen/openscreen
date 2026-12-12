import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { cp, mkdir, mkdtemp, readdir, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";

import catalog from "./voice-treatment-runtimes.json" with { type: "json" };

const target = process.argv[2] ?? process.platform + "-" + process.arch;
if (!Object.hasOwn(catalog.targets, target))
	throw new Error("Unknown voice treatment target " + target);
const release = catalog.targets[target];
const destination = path.resolve("electron/native/bin", target, "voice-treatment");
const work = await mkdtemp(path.join(os.tmpdir(), "openscreen-voice-runtimes-"));
const windows = target.startsWith("win32-");
const executableSuffix = windows ? ".exe" : "";

async function verifiedFile({ url, sha256, name = path.basename(url) }) {
	const cached = process.env.OPENSCREEN_VOICE_TREATMENT_ARCHIVES;
	const file = path.join(cached || work, name);
	if (!cached) {
		console.log("Downloading " + path.basename(url));
		const response = await fetch(url);
		if (!response.ok || !response.body) throw new Error("Download failed: " + response.status);
		await pipeline(Readable.fromWeb(response.body), createWriteStream(file));
	}
	const digest = createHash("sha256");
	for await (const chunk of createReadStream(file)) digest.update(chunk);
	if (digest.digest("hex") !== sha256) throw new Error("Checksum mismatch: " + name);
	return file;
}

async function unpack(asset, name) {
	const file = await verifiedFile(asset);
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

async function stageWindowsRuntime(directory) {
	for (const name of [
		"msvcp140.dll",
		"msvcp140_1.dll",
		"vcruntime140.dll",
		"vcruntime140_1.dll",
		"vcomp140.dll",
	]) {
		try {
			await cp(path.join(destination, "..", name), path.join(directory, name));
		} catch (cause) {
			throw new Error("Stage the Visual C++ runtime first with npm run stage:vcomp for " + target, {
				cause,
			});
		}
	}
}

try {
	const sherpaRoot = await unpack(release.sherpa, "sherpa");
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

	for (const notice of catalog.notices) {
		await cp(await verifiedFile(notice), path.join(denoiser, notice.name));
	}
	const ortNotices = await unpack(catalog.onnxruntimeNotices, "onnxruntime-notices");
	await cp(path.join(ortNotices, "LICENSE"), path.join(denoiser, "LICENSE-onnxruntime"));
	await cp(
		path.join(ortNotices, "ThirdPartyNotices.txt"),
		path.join(denoiser, "THIRD-PARTY-NOTICES-onnxruntime.txt"),
	);
	if (windows) await stageWindowsRuntime(bin);

	if (release.crisp) {
		const crispRoot = await unpack(release.crisp, "crisp");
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
		if (windows) await stageWindowsRuntime(directory);
	} else {
		console.log("No native CrispASR release for " + target);
	}
	console.log("Voice treatment sidecars staged at " + destination);
} finally {
	await rm(work, { recursive: true, force: true });
}
