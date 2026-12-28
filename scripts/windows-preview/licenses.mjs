// Licence files omitted by the binary-only Whisper/ONNX staging steps and by some
// crates.io packages. Use the same revisions as the native inputs, including the
// .cargo_vcs_info.json revisions of the three MIT/Boost crates without a licence file.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { collectCrates, renderSection } from "../generate-third-party-licenses.mjs";

const ONNX = "microsoft/onnxruntime/df2ba1cf8108aa63627cf4cdf8f807880b938616";
const FILES = {
	"FFmpeg GPLv3": [
		"FFmpeg/FFmpeg/9b6c8969e05b4f0b29f0f85cd501be6b3e582e6b/COPYING.GPLv3",
		"8ceb4b9ee5adedde47b31e975c1d90c73ad27b6b165a1dcd80c7c545eb65b903",
	],
	"ONNX Runtime 1.27.1": [
		`${ONNX}/LICENSE`,
		"2f07c72751aed99790b8a4869cf2311df85a860b22ded05fa22803587a48922c",
	],
	"ONNX Runtime third-party notices": [
		`${ONNX}/ThirdPartyNotices.txt`,
		"0e07b95f3a8d6230037707c5c4a2b554d12c4cb67369669ac255635528ffcee2",
	],
	"whisper.cpp and ggml 1.9.1": [
		"ggml-org/whisper.cpp/v1.9.1/LICENSE",
		"94f29bbed6a22c35b992c5c6ebf0e7c92f13b836b90f36f461c9cf2f0f1d010d",
	],
	"cpp-httplib 0.18.1": [
		"yhirose/cpp-httplib/v0.18.1/LICENSE",
		"4b45cbe16d7b71b89ae6127e26e0d90a029198ca5e958ad8e3d0b8bbed364d8b",
	],
	"nlohmann/json 3.11.3": [
		"nlohmann/json/v3.11.3/LICENSE.MIT",
		"86b998c792894ccb911a1cb7994f7a9652894e7a094c0b5e45be2f553f45cf14",
	],
	"taffy 0.16.1 (MIT)": [
		"DioxusLabs/taffy/d0ab9cf7344d702d2d24774d31e5237bde989c14/LICENSE",
		"f97daf1a0124413dccf399a4e6626b4b74acd05282f80b6d64ac82225650b77a",
	],
	"harfrust 0.5.2 (MIT)": [
		"harfbuzz/harfrust/efdae3142ab76a2f1524d72cff9e3dfdc5afd7ca/LICENSE",
		"3a7c3f0b887abb7c638faf022d29257418458614c6724b120ceeffb279f9c7d2",
	],
	"clipboard-win 5.5.0 (BSL-1.0)": [
		"DoumanAsh/clipboard-win/a71229f8eab05000491982a0e6b4b3e66b3e0c6c/LICENSE",
		"c9bff75738922193e67fa726fa225535870d2aa1059f91452c411736284ad566",
	],
	"nom-language 0.1.0 (MIT)": [
		"rust-bakery/nom/2cec1b3e4c9ccac62c902d60c00de6d1549ccbe1/LICENSE",
		"4dbda04344456f09a7a588140455413a9ac59b6b26a1ef7cdf9c800c012d87f0",
	],
	"sonora-aec3 0.3.0 (BSD-3-Clause)": [
		"dignifiedquire/sonora/1632d47c1e77d0857f9145bd175134b348541e11/LICENSE",
		"d130affc26760004865ad4fb009f8daf7f6d4b1b738f01fb7623e99c1a275a4a",
	],
	"MediaPipe (Apache-2.0)": [
		"spdx/license-list-data/v3.26.0/text/Apache-2.0.txt",
		"074e6e32c86a4c0ef8b3ed25b721ca23aca83df277cd88106ef7177c354615ff",
	],
	"Kenney UI Audio (CC0-1.0)": [
		"spdx/license-list-data/v3.26.0/text/CC0-1.0.txt",
		"a2010f343487d3f7618affe54f789f5487602331c0a8d03f49e9a7c547cf0499",
	],
};

export const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

async function getLicense([label, [source, hash]], cache) {
	const file = cache && path.join(cache, `${hash}.txt`);
	let bytes;
	if (file && fs.existsSync(file)) {
		bytes = fs.readFileSync(file);
	} else {
		const response = await fetch(`https://raw.githubusercontent.com/${source}`, {
			signal: AbortSignal.timeout(30000),
		});
		if (!response.ok) throw new Error(`${label} licence HTTP ${response.status}`);
		bytes = Buffer.from(await response.arrayBuffer());
		if (file && sha256(bytes) === hash) fs.writeFileSync(file, bytes, { flag: "wx" });
	}
	if (sha256(bytes) !== hash) throw new Error(`Invalid licence digest for ${label}`);
	return [label, bytes.toString("utf8")];
}

export function completeCrateLicenses(crates, files) {
	for (const crate of crates) {
		if (crate.texts.length) continue;
		let text = files[crate.label];
		if (crate.label.endsWith(" (MIT OR Apache-2.0)") || crate.label.endsWith(" (Apache-2.0)")) {
			text = files["MediaPipe (Apache-2.0)"];
		}
		if (crate.label.endsWith(" (CC0-1.0)")) text = files["Kenney UI Audio (CC0-1.0)"];
		if (!text) throw new Error(`No licence text for ${crate.label}`);
		crate.texts.push(text);
	}
}

export async function nativeLicenses(metadata, sdk, cache) {
	if (cache) fs.mkdirSync(cache, { recursive: true });
	const entries = await Promise.all(Object.entries(FILES).map((entry) => getLicense(entry, cache)));
	const crates = [
		...new Map(
			["openscreen-win", "openscreen-cli"]
				.flatMap((name) => collectCrates(metadata, name))
				.map((item) => [item.label, item]),
		).values(),
	];
	completeCrateLicenses(crates, Object.fromEntries(entries));
	const lgpl = fs.readFileSync(path.join(sdk, "LICENSE.txt"));
	if (sha256(lgpl) !== "da7eabb7bafdf7d3ae5e9f223aa5bdc1eece45ac569dc21b3b037520b4464768") {
		throw new Error("Unexpected FFmpeg SDK licence. Check the FFmpeg pin and notices.");
	}
	const rustLabels = new Set(crates.map((item) => item.label));
	const others = entries
		.filter(([label]) => !rustLabels.has(label))
		.map(([label, text]) => ({ label, texts: [text] }));
	others.push({ label: "FFmpeg LGPLv3", texts: [lgpl.toString("utf8")] });
	return renderSection("OpenScreen for Windows x64 | Third-party licences", [...crates, ...others]);
}
