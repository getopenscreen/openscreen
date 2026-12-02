// Populates `onnx-ocr-assets/` so the packaged app ships the in-process ONNX
// OCR pipeline (see electron/native-bridge/services/onnxOcrEngine.ts) instead
// of relying on the heavier PaddleOCR service or CDN access at runtime.
//
//   onnx-ocr-assets/
//     det.onnx     ← PP-OCRv4 DBNet text detector (language-agnostic)
//     cls.onnx     ← PP-OCR 180° orientation classifier
//     rec.onnx     ← PP-OCRv6 medium recognizer fine-tuned for Vietnamese
//     dict.txt     ← CTC character dictionary for rec.onnx (full NFC vi set)
//
// The Vietnamese recognizer is a paddle2onnx conversion of
// tieubaoca/pp-ocrv6-medium-rec-vietnamese: stock PP-OCR latin dictionaries
// drop two-tier Vietnamese diacritics (ế, ộ, ậ…), so the OpenScreen release
// hosts the converted model. det/cls fall back to RapidAI's HuggingFace
// mirrors when the release is unreachable.
//
// Idempotent: existing non-empty files are left alone, so re-runs and CI
// cache hits are no-ops. `onnx-ocr-assets/` is gitignored and shipped via
// electron-builder `extraResources`.

import { createWriteStream } from "node:fs";
import { mkdir, rename, stat } from "node:fs/promises";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUT = path.join(ROOT, "onnx-ocr-assets");

const RELEASE_TAG = "onnx-ocr-models-v1";
const RELEASE_BASE = `https://gittea.softs.business/sso-admin/openscreen/releases/download/${RELEASE_TAG}`;
const HF_RAPIDOCR = "https://huggingface.co/SWHL/RapidOCR/resolve/main/PP-OCRv4";

const MODEL_FILES = [
	{
		file: "det.onnx",
		urls: [`${RELEASE_BASE}/det.onnx`, `${HF_RAPIDOCR}/ch_PP-OCRv4_det_infer.onnx`],
	},
	{
		// The release copy matches ch_ppocr_mobile_v2.0_cls_infer.onnx (RapidOCR).
		file: "cls.onnx",
		urls: [`${RELEASE_BASE}/cls.onnx`],
	},
	{
		file: "rec.onnx",
		urls: [`${RELEASE_BASE}/rec.onnx`],
	},
	{
		file: "dict.txt",
		urls: [`${RELEASE_BASE}/dict.txt`],
	},
];

async function exists(filePath) {
	try {
		const s = await stat(filePath);
		return s.isFile() && s.size > 0;
	} catch {
		return false;
	}
}

const MAX_ATTEMPTS = 6;
// HuggingFace rate-limits (429) parallel CI builds; Gitea may briefly 502.
const RETRYABLE_STATUS = new Set([408, 425, 429, 500, 502, 503, 504]);

// The openscreen repo (and therefore its releases) is private: release asset
// downloads redirect to the login page unless authenticated. Prefer a token,
// then fall back to git's credential store for this host (the same credential
// `git clone` would use). The store helper never opens a GUI prompt.
async function releaseAuthHeader() {
	const token = process.env.OPENSCREEN_RELEASES_TOKEN || process.env.GITEA_TOKEN;
	if (token) {
		console.log("  (authenticating release download with token)");
		return { authorization: `token ${token}` };
	}
	try {
		const { execFileSync } = await import("node:child_process");
		const out = execFileSync(
			"git",
			["-c", "credential.helper=", "-c", "credential.helper=store", "credential", "fill"],
			{
				input: "protocol=https\nhost=gittea.softs.business\n",
				encoding: "utf8",
				timeout: 15_000,
				windowsHide: true,
			},
		);
		const user = /^username=(.*)$/m.exec(out)?.[1];
		const pass = /^password=(.*)$/m.exec(out)?.[1];
		if (user && pass) {
			console.log("  (authenticating release download with git credentials)");
			const basic = Buffer.from(
				`${decodeURIComponent(user)}:${decodeURIComponent(pass)}`,
			).toString("base64");
			return { authorization: `Basic ${basic}` };
		}
	} catch {
		// Anonymous access still works if the repo ever becomes public.
	}
	console.log("  (no release credentials found; trying anonymous access)");
	return {};
}

function sleep(ms) {
	return new Promise((resolve) => setTimeout(resolve, ms));
}

function backoffMs(attempt, retryAfter) {
	if (retryAfter) {
		const secs = Number(retryAfter);
		if (Number.isFinite(secs)) return Math.min(60_000, secs * 1000);
		const at = Date.parse(retryAfter);
		if (!Number.isNaN(at)) return Math.min(60_000, Math.max(0, at - Date.now()));
	}
	return Math.min(60_000, 2000 * 2 ** (attempt - 1)) + Math.floor(Math.random() * 1000);
}

async function download(urls, dest) {
	if (await exists(dest)) {
		console.log(`  ✓ cached  ${path.relative(OUT, dest)}`);
		return;
	}
	await mkdir(path.dirname(dest), { recursive: true });
	let lastErr;
	for (const url of urls) {
		try {
			const auth = url.startsWith(RELEASE_BASE) ? await releaseAuthHeader() : {};
			const res = await fetchWithRetry(url, auth);
			const tmp = `${dest}.partial`;
			await pipeline(Readable.fromWeb(res.body), createWriteStream(tmp));
			await rename(tmp, dest);
			const mb = ((await stat(dest)).size / 1_000_000).toFixed(1);
			console.log(`  ↓ ${path.relative(OUT, dest)} (${mb} MB)`);
			return;
		} catch (err) {
			lastErr = err;
			console.log(`  … ${url} failed: ${err.message}`);
		}
	}
	throw lastErr ?? new Error(`All sources failed for ${dest}`);
}

async function fetchWithRetry(url, auth = {}) {
	let lastErr;
	for (let attempt = 1; attempt <= MAX_ATTEMPTS; attempt++) {
		try {
			const res = await fetch(url, {
				headers: { "user-agent": "openscreen-build", ...auth },
				redirect: "follow",
			});
			if (res.ok && res.body) {
				// An auth redirect can land on the HTML login page with HTTP 200.
				const contentType = res.headers.get("content-type") ?? "";
				if (contentType.includes("text/html")) {
					throw new Error(`Received HTML instead of a file (missing credentials?) for ${url}`);
				}
				return res;
			}
			if (RETRYABLE_STATUS.has(res.status) && attempt < MAX_ATTEMPTS) {
				const wait = backoffMs(attempt, res.headers.get("retry-after"));
				console.log(
					`  … HTTP ${res.status}, retry ${attempt}/${MAX_ATTEMPTS - 1} in ${Math.round(wait / 1000)}s`,
				);
				await sleep(wait);
				continue;
			}
			throw new Error(`Failed to download ${url}: HTTP ${res.status} ${res.statusText}`);
		} catch (err) {
			lastErr = err;
			const isHttp = err instanceof Error && err.message.startsWith("Failed to download");
			if (isHttp || attempt >= MAX_ATTEMPTS) throw err;
			const wait = backoffMs(attempt, null);
			console.log(
				`  … ${err.message}, retry ${attempt}/${MAX_ATTEMPTS - 1} in ${Math.round(wait / 1000)}s`,
			);
			await sleep(wait);
		}
	}
	throw lastErr;
}

async function main() {
	console.log(`Fetching ONNX OCR assets → ${path.relative(ROOT, OUT)}/`);
	for (const entry of MODEL_FILES) {
		await download(entry.urls, path.join(OUT, entry.file));
	}
	console.log("ONNX OCR assets ready.");
}

main().catch((err) => {
	console.error(`\nfetch-onnx-ocr-models failed: ${err.message}`);
	process.exit(1);
});
