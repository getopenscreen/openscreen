#!/usr/bin/env node
// Static SSOT architecture anti-regression gate for OpenScreen V3 native apps:
// enforces Preview == Export SSOT compositing, zero-copy GPU preview bridges,
// live Off-Menu `shader_effects` + `depthOfField`, UI-to-Core schema parity,
// and registered 3-OS pixel-parity CI tests.
// Zero external dependencies; Node 22+ ESM.
//
// Usage:
//   node scripts/verify-ssot-architecture.mjs
//   node scripts/verify-ssot-architecture.mjs --json
//   node scripts/verify-ssot-architecture.mjs --strict
//   node scripts/verify-ssot-architecture.mjs --platform=all|core|macos|windows|linux
//   node scripts/verify-ssot-architecture.mjs --root=/path/to/repo

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import process from "node:process";

const DEFAULT_ROOT = resolve(import.meta.dirname, "..");

const CORE_SCENE_REL = "crates/openscreen-core/src/scene.rs";
const CORE_DOCUMENT_REL = "crates/openscreen-core/src/document.rs";
const CORE_CAPTIONS_REL = "crates/openscreen-core/src/captions.rs";
const CORE_AUDIO_LIVE_REL = "crates/openscreen-core/src/audio_live.rs";
const APP_SCENE_ASSETS_REL = "crates/openscreen-app/src/scene_assets.rs";
const APP_MCP_RUNTIME_REL = "crates/openscreen-app/src/mcp_runtime.rs";

const MACOS_BRIDGE_HEADER_REL =
	"native/macos/OpenScreenCoreBridge/Sources/COpenScreenApp/mac_bridge.h";
const MACOS_BRIDGE_SWIFT_DIR = "native/macos/OpenScreenCoreBridge/Sources/OpenScreenCoreBridge";
const MACOS_PREVIEW_DIR = "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Preview";
const MACOS_APP_SOURCES_DIR = "native/macos/OpenScreenApp/Sources/OpenScreenAppKit";
const MACOS_APP_TESTS_DIR = "native/macos/OpenScreenApp/Tests";
const MACOS_BRIDGE_TESTS_DIR = "native/macos/OpenScreenCoreBridge/Tests";
const MACOS_RUST_BRIDGE_REL = "crates/openscreen-win/src/mac_bridge.rs";

const LINUX_SRC_DIR = "native/linux/openscreen-linux/src";
const LINUX_TESTS_DIR = "native/linux/openscreen-linux/tests";
const LINUX_LIB_REL = "native/linux/openscreen-linux/src/lib.rs";
const LINUX_BRIDGE_REL = "native/linux/openscreen-linux/src/compositor_bridge.rs";
const LINUX_GPU_SURFACE_REL = "native/linux/openscreen-linux/src/gpu_surface.rs";
const LINUX_APP_WIDGET_REL = "native/linux/openscreen-linux/src/widgets/app.rs";

const WINDOWS_SRC_DIR = "crates/openscreen-win/src";
const WINDOWS_TESTS_DIR = "crates/openscreen-win/tests";
const WINDOWS_BRIDGE_REL = "crates/openscreen-win/src/compositor_bridge.rs";
const WINDOWS_PACKAGE_PS1_REL = "crates/openscreen-win/scripts/package-windows-native.ps1";
const LINUX_PACKAGE_SH_REL = "native/linux/scripts/package-linux-native.sh";
const BUNDLED_CUTOUT_MODEL_REL =
	"public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx";

// Non-rendering project metadata keys legitimately stored inside `doc.legacy_editor`
// (STT vocabulary, TTS voice/provider preferences). Every rendering/effect key MUST
// be read directly by Core (`scene.rs`, `captions.rs`, `audio_live.rs`, `scene_assets.rs`).
const NON_RENDER_METADATA_KEYS = new Set(["sttVocabulary", "autoClonedVoiceId", "ttsProvider"]);

const FORBIDDEN_MACOS_PREVIEW_CPU_APIS = new Set([
	"AVAssetImageGenerator",
	"copyCGImage",
	"makePausedCGImage",
]);

const FORBIDDEN_MACOS_MSL_COMPOSITE_RE =
	/(background|wallpaper|webcam|cursor|annotation|vogel|motion_?blur|zoom|3d|prism|sculpt|nv12|device_?frame|shadow)/i;

const FORBIDDEN_LINUX_CAIRO_PREVIEW_IDENTS = new Set([
	"CURSOR_SURF_CACHE",
	"resolve_cursor_sprite_entries",
	"sample_cursor_detailed_at",
	"draw_rich_annotation",
	"draw_phone_foreground_details",
]);

const REQUIRED_WINDOWS_PUBLIC_SUBDIRS = ["wallpapers", "cursors", "fonts", "sounds", "mediapipe"];

const PIXEL_PARITY_NAME_RE =
	/(preview.*export|export.*preview|ssot.*pixel|pixel.*parity|preview_export_parity)/i;

const textCache = new Map();
const rustCache = new Map();
const swiftCache = new Map();

function readCached(fullPath) {
	let src = textCache.get(fullPath);
	if (src === undefined) {
		src = readFileSync(fullPath, "utf8");
		textCache.set(fullPath, src);
	}
	return src;
}

function getParsedRust(fullPath) {
	let parsed = rustCache.get(fullPath);
	if (!parsed) {
		const source = readCached(fullPath);
		const lineIdx = buildLineIndex(source);
		const { tokens, matchPair, parentOpen } = tokenizeRust(source);
		const testMask = buildRustTestTokenMask(tokens, matchPair);
		parsed = { source, lineIdx, tokens, matchPair, parentOpen, testMask };
		rustCache.set(fullPath, parsed);
	}
	return parsed;
}

function getParsedSwift(fullPath) {
	let parsed = swiftCache.get(fullPath);
	if (!parsed) {
		const source = readCached(fullPath);
		const lineIdx = buildLineIndex(source);
		const { tokens, matchPair, parentOpen } = tokenizeSwift(source);
		parsed = { source, lineIdx, tokens, matchPair, parentOpen };
		swiftCache.set(fullPath, parsed);
	}
	return parsed;
}

// ---------------------------------------------------------------------------
// File & Line Utilities
// ---------------------------------------------------------------------------

function toPosix(p) {
	return p.replace(/\\/g, "/");
}

function walkFiles(dir, ext) {
	if (!existsSync(dir)) return [];
	const out = [];
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		const full = join(dir, entry.name);
		if (entry.isDirectory()) {
			out.push(...walkFiles(full, ext));
		} else if (entry.name.endsWith(ext)) {
			out.push(full);
		}
	}
	out.sort();
	return out;
}

function buildLineIndex(source) {
	const lines = source.split("\n");
	return {
		lines,
		isIgnored(lineNum, ruleId) {
			const checkLine = (idx) => {
				if (idx < 0 || idx >= lines.length) return false;
				const m = lines[idx].match(/verify-ssot-architecture-ignore:\s*([a-z0-9,-]+)/i);
				if (!m) return false;
				return m[1]
					.split(",")
					.map((s) => s.trim())
					.includes(ruleId);
			};
			return checkLine(lineNum - 1) || checkLine(lineNum - 2);
		},
	};
}

function buildBracketMaps(tokens) {
	const matchPair = new Int32Array(tokens.length).fill(-1);
	const parentOpen = new Int32Array(tokens.length).fill(-1);
	const stack = [];
	const openToClose = { "(": ")", "{": "}", "[": "]" };
	const closes = new Set([")", "}", "]"]);

	for (let i = 0; i < tokens.length; i++) {
		parentOpen[i] = stack.length > 0 ? stack[stack.length - 1].idx : -1;
		const t = tokens[i];
		if (t.type !== "punct") continue;
		if (openToClose[t.value]) {
			stack.push({ idx: i, expected: openToClose[t.value] });
		} else if (closes.has(t.value)) {
			while (stack.length > 0) {
				const top = stack.pop();
				if (top.expected === t.value) {
					matchPair[top.idx] = i;
					matchPair[i] = top.idx;
					parentOpen[i] = stack.length > 0 ? stack[stack.length - 1].idx : -1;
					break;
				}
			}
		}
	}
	return { matchPair, parentOpen };
}

function lineNumberAtOffset(source, offset) {
	let line = 1;
	for (let i = 0; i < offset && i < source.length; i++) {
		if (source[i] === "\n") line++;
	}
	return line;
}

function stripCComments(source) {
	let out = "";
	let i = 0;
	while (i < source.length) {
		if (source[i] === "/" && source[i + 1] === "/") {
			while (i < source.length && source[i] !== "\n") {
				out += " ";
				i++;
			}
		} else if (source[i] === "/" && source[i + 1] === "*") {
			out += "  ";
			i += 2;
			while (i < source.length && !(source[i] === "*" && source[i + 1] === "/")) {
				out += source[i] === "\n" ? "\n" : " ";
				i++;
			}
			if (i < source.length) {
				out += "  ";
				i += 2;
			}
		} else {
			out += source[i];
			i++;
		}
	}
	return out;
}

function stripPowerShellComments(source) {
	let out = "";
	let i = 0;
	let inSingle = false;
	let inDouble = false;
	while (i < source.length) {
		const ch = source[i];
		if (!inSingle && !inDouble) {
			if (ch === "<" && source[i + 1] === "#") {
				out += "  ";
				i += 2;
				while (i < source.length && !(source[i] === "#" && source[i + 1] === ">")) {
					out += source[i] === "\n" ? "\n" : " ";
					i++;
				}
				if (i < source.length) {
					out += "  ";
					i += 2;
				}
				continue;
			}
			if (ch === "#") {
				while (i < source.length && source[i] !== "\n") {
					out += " ";
					i++;
				}
				continue;
			}
			if (ch === "'") {
				inSingle = true;
				out += ch;
				i++;
				continue;
			}
			if (ch === '"') {
				inDouble = true;
				out += ch;
				i++;
				continue;
			}
		} else if (inSingle) {
			if (ch === "'") inSingle = false;
		} else if (inDouble) {
			if (ch === "`" && i + 1 < source.length) {
				out += ch + source[i + 1];
				i += 2;
				continue;
			}
			if (ch === '"') inDouble = false;
		}
		out += ch;
		i++;
	}
	return out;
}

// ---------------------------------------------------------------------------
// Rust Tokenizer & Test-Scope Filter
// ---------------------------------------------------------------------------

function tokenizeRust(source) {
	const tokens = [];
	const len = source.length;
	let i = 0;
	let line = 1;

	const advance = (n = 1) => {
		for (let k = 0; k < n; k++) {
			if (source[i] === "\n") line++;
			i++;
		}
	};

	while (i < len) {
		const ch = source[i];

		if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
			advance();
			continue;
		}

		// Line comment
		if (ch === "/" && source[i + 1] === "/") {
			while (i < len && source[i] !== "\n") advance();
			continue;
		}

		// Nested block comment
		if (ch === "/" && source[i + 1] === "*") {
			advance(2);
			let depth = 1;
			while (i < len && depth > 0) {
				if (source[i] === "/" && source[i + 1] === "*") {
					depth++;
					advance(2);
				} else if (source[i] === "*" && source[i + 1] === "/") {
					depth--;
					advance(2);
				} else {
					advance();
				}
			}
			continue;
		}

		// Raw string r"..." / r#"..."# / br#"..."# / cr#"..."#
		if (
			ch === "r" ||
			(ch === "b" && source[i + 1] === "r") ||
			(ch === "c" && source[i + 1] === "r")
		) {
			const prefixLen = ch === "r" ? 1 : 2;
			let h = 0;
			while (source[i + prefixLen + h] === "#") h++;
			if (source[i + prefixLen + h] === '"') {
				const startLine = line;
				const start = i;
				advance(prefixLen + h + 1);
				const contentStart = i;
				while (i < len) {
					if (source[i] === '"') {
						let closing = 0;
						while (closing < h && source[i + 1 + closing] === "#") closing++;
						if (closing === h) {
							const val = source.slice(contentStart, i);
							advance(1 + h);
							tokens.push({ type: "string", value: val, line: startLine, start, end: i });
							break;
						}
					}
					advance();
				}
				continue;
			}
		}

		// Byte / C string b"..." / c"..."
		if ((ch === "b" || ch === "c") && source[i + 1] === '"') {
			const startLine = line;
			const start = i;
			advance(2);
			let val = "";
			while (i < len && source[i] !== '"') {
				if (source[i] === "\\" && i + 1 < len) {
					val += source[i + 1];
					advance(2);
				} else {
					val += source[i];
					advance();
				}
			}
			if (i < len) advance();
			tokens.push({ type: "string", value: val, line: startLine, start, end: i });
			continue;
		}

		// Regular string literal
		if (ch === '"') {
			const startLine = line;
			const start = i;
			advance();
			let val = "";
			while (i < len && source[i] !== '"') {
				if (source[i] === "\\" && i + 1 < len) {
					val += source[i + 1];
					advance(2);
				} else {
					val += source[i];
					advance();
				}
			}
			if (i < len) advance();
			tokens.push({ type: "string", value: val, line: startLine, start, end: i });
			continue;
		}

		// Char literal vs lifetime
		if (ch === "'") {
			const startLine = line;
			const start = i;
			if (source[i + 1] === "\\") {
				advance(2);
				while (i < len && source[i] !== "'" && source[i] !== "\n") advance();
				if (source[i] === "'") advance();
				tokens.push({
					type: "char",
					value: source.slice(start, i),
					line: startLine,
					start,
					end: i,
				});
				continue;
			}
			if (i + 2 < len && source[i + 2] === "'") {
				const val = source.slice(i, i + 3);
				advance(3);
				tokens.push({ type: "char", value: val, line: startLine, start, end: i });
				continue;
			}
			advance();
			while (i < len && /[A-Za-z0-9_]/.test(source[i])) advance();
			tokens.push({
				type: "lifetime",
				value: source.slice(start, i),
				line: startLine,
				start,
				end: i,
			});
			continue;
		}

		// Identifier
		if (/[A-Za-z_]/.test(ch)) {
			const startLine = line;
			const start = i;
			while (i < len && /[A-Za-z0-9_]/.test(source[i])) advance();
			tokens.push({
				type: "ident",
				value: source.slice(start, i),
				line: startLine,
				start,
				end: i,
			});
			continue;
		}

		// Number
		if (/[0-9]/.test(ch)) {
			const startLine = line;
			const start = i;
			while (i < len && /[0-9A-Fa-f_xXoObB.]/.test(source[i])) {
				if (source[i] === "." && !/[0-9]/.test(source[i + 1] ?? "")) break;
				advance();
			}
			tokens.push({
				type: "number",
				value: source.slice(start, i),
				line: startLine,
				start,
				end: i,
			});
			continue;
		}

		// Two-char punctuation
		const startLine = line;
		const start = i;
		const two = source.slice(i, i + 2);
		if (two === "::" || two === "->" || two === "==" || two === "!=" || two === "=>") {
			advance(2);
			tokens.push({ type: "punct", value: two, line: startLine, start, end: i });
			continue;
		}

		advance();
		tokens.push({ type: "punct", value: ch, line: startLine, start, end: i });
	}

	const { matchPair, parentOpen } = buildBracketMaps(tokens);
	return { tokens, matchPair, parentOpen };
}

/**
 * Returns a Uint8Array mask marking every token index inside a `#[cfg(test)]`
 * item (`mod tests { ... }`, `fn ... { ... }`, etc.) so production checks skip tests.
 */
function buildRustTestTokenMask(tokens, matchPair) {
	const mask = new Uint8Array(tokens.length);
	for (let i = 0; i + 5 < tokens.length; i++) {
		if (
			tokens[i].type === "punct" &&
			tokens[i].value === "#" &&
			tokens[i + 1].type === "punct" &&
			tokens[i + 1].value === "["
		) {
			const attrClose = matchPair[i + 1];
			if (attrClose === -1) continue;
			// Check if attribute contains `cfg(test)`
			let isCfgTest = false;
			for (let k = i + 2; k + 2 < attrClose; k++) {
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "cfg" &&
					tokens[k + 1].type === "punct" &&
					tokens[k + 1].value === "("
				) {
					const cfgClose = matchPair[k + 1];
					if (cfgClose !== -1 && cfgClose < attrClose) {
						for (let m = k + 2; m < cfgClose; m++) {
							if (tokens[m].type === "ident" && tokens[m].value === "test") {
								isCfgTest = true;
								break;
							}
						}
					}
				}
			}
			if (!isCfgTest) continue;
			// Walk past any stacked attributes to the attached item's `{ ... }` or `;`
			let p = attrClose + 1;
			while (
				p + 1 < tokens.length &&
				tokens[p].type === "punct" &&
				tokens[p].value === "#" &&
				tokens[p + 1].type === "punct" &&
				tokens[p + 1].value === "["
			) {
				const nextClose = matchPair[p + 1];
				if (nextClose === -1) break;
				p = nextClose + 1;
			}
			while (p < tokens.length) {
				if (tokens[p].type === "punct" && tokens[p].value === "{") {
					const bodyClose = matchPair[p];
					if (bodyClose !== -1) {
						for (let m = i; m <= bodyClose; m++) mask[m] = 1;
						i = bodyClose;
					}
					break;
				}
				if (tokens[p].type === "punct" && tokens[p].value === ";") {
					for (let m = i; m <= p; m++) mask[m] = 1;
					i = p;
					break;
				}
				p++;
			}
		}
	}
	return mask;
}

// ---------------------------------------------------------------------------
// Swift Tokenizer
// ---------------------------------------------------------------------------

function tokenizeSwift(source) {
	const tokens = [];
	const len = source.length;
	let i = 0;
	let line = 1;

	const advance = (n = 1) => {
		for (let k = 0; k < n; k++) {
			if (source[i] === "\n") line++;
			i++;
		}
	};

	const skipSwiftString = (hashes) => {
		const startLine = line;
		const start = i;
		const isMulti = source.startsWith('"""', i);
		advance(isMulti ? 3 : 1);
		let rawContent = "";

		while (i < len) {
			if (isMulti && source.startsWith('"""', i)) {
				let h = 0;
				while (h < hashes && source[i + 3 + h] === "#") h++;
				if (h === hashes) {
					advance(3 + hashes);
					tokens.push({
						type: "string",
						value: rawContent,
						line: startLine,
						start,
						end: i,
					});
					return;
				}
			} else if (!isMulti && source[i] === '"') {
				let h = 0;
				while (h < hashes && source[i + 1 + h] === "#") h++;
				if (h === hashes) {
					advance(1 + hashes);
					tokens.push({
						type: "string",
						value: rawContent,
						line: startLine,
						start,
						end: i,
					});
					return;
				}
			}

			if (source[i] === "\\") {
				let h = 0;
				while (h < hashes && source[i + 1 + h] === "#") h++;
				if (h === hashes && i + 1 + hashes < len) {
					const nextCh = source[i + 1 + hashes];
					if (nextCh === "(") {
						advance(2 + hashes);
						let depth = 1;
						while (i < len && depth > 0) {
							if (source[i] === "(") {
								depth++;
								advance();
							} else if (source[i] === ")") {
								depth--;
								advance();
							} else if (source[i] === '"') {
								advance();
								while (i < len && source[i] !== '"') {
									if (source[i] === "\\" && i + 1 < len) advance(2);
									else advance();
								}
								if (i < len) advance();
							} else {
								advance();
							}
						}
						rawContent += "<interp>";
						continue;
					}
					rawContent += nextCh;
					advance(2 + hashes);
					continue;
				}
			}
			rawContent += source[i];
			advance();
		}
		tokens.push({ type: "string", value: rawContent, line: startLine, start, end: i });
	};

	while (i < len) {
		const ch = source[i];

		if (ch === " " || ch === "\t" || ch === "\r" || ch === "\n") {
			advance();
			continue;
		}

		if (ch === "/" && source[i + 1] === "/") {
			while (i < len && source[i] !== "\n") advance();
			continue;
		}

		if (ch === "/" && source[i + 1] === "*") {
			advance(2);
			let depth = 1;
			while (i < len && depth > 0) {
				if (source[i] === "/" && source[i + 1] === "*") {
					depth++;
					advance(2);
				} else if (source[i] === "*" && source[i + 1] === "/") {
					depth--;
					advance(2);
				} else {
					advance();
				}
			}
			continue;
		}

		if (ch === "#") {
			let h = 0;
			while (source[i + h] === "#") h++;
			if (source[i + h] === '"') {
				advance(h);
				skipSwiftString(h);
				continue;
			}
			const startLine = line;
			const start = i;
			advance();
			tokens.push({ type: "punct", value: "#", line: startLine, start, end: i });
			continue;
		}

		if (ch === '"') {
			skipSwiftString(0);
			continue;
		}

		if (ch === "`") {
			const startLine = line;
			const start = i;
			advance();
			let val = "";
			while (i < len && source[i] !== "`" && source[i] !== "\n") {
				val += source[i];
				advance();
			}
			if (source[i] === "`") advance();
			tokens.push({ type: "ident", value: val, line: startLine, start, end: i });
			continue;
		}

		if (/[A-Za-z_$]/.test(ch)) {
			const startLine = line;
			const start = i;
			while (i < len && /[A-Za-z0-9_$]/.test(source[i])) advance();
			tokens.push({
				type: "ident",
				value: source.slice(start, i),
				line: startLine,
				start,
				end: i,
			});
			continue;
		}

		if (/[0-9]/.test(ch)) {
			const startLine = line;
			const start = i;
			while (i < len && /[0-9A-Fa-f_xXoObBpP.]/.test(source[i])) {
				if (source[i] === "." && !/[0-9]/.test(source[i + 1] ?? "")) break;
				advance();
			}
			tokens.push({
				type: "number",
				value: source.slice(start, i),
				line: startLine,
				start,
				end: i,
			});
			continue;
		}

		const startLine = line;
		const start = i;
		const two = source.slice(i, i + 2);
		if (two === "->" || two === "==" || two === "!=" || two === "??") {
			advance(2);
			tokens.push({ type: "punct", value: two, line: startLine, start, end: i });
			continue;
		}

		advance();
		tokens.push({ type: "punct", value: ch, line: startLine, start, end: i });
	}

	const { matchPair, parentOpen } = buildBracketMaps(tokens);
	return { tokens, matchPair, parentOpen };
}

// ---------------------------------------------------------------------------
// Core Schema Extraction (Rule 5 foundation)
// ---------------------------------------------------------------------------

function camelToKebab(name) {
	return name.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase();
}

/**
 * Parses a Rust `pub enum <Name> { ... }` with `#[serde(rename_all = "...")]`
 * from `document.rs` and returns the set of valid serialized string values.
 */
function parseRustSerdeEnum(fullPath, enumName) {
	const { tokens, matchPair, testMask } = getParsedRust(fullPath);
	const values = new Set();

	for (let i = 0; i + 2 < tokens.length; i++) {
		if (testMask[i]) continue;
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "enum" &&
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === enumName
		) {
			// Detect serde rename_all attribute immediately preceding `pub enum`
			let renameAll = "none";
			const scanStart = Math.max(0, i - 35);
			for (let k = scanStart; k < i; k++) {
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "rename_all" &&
					tokens[k + 1]?.value === "=" &&
					tokens[k + 2]?.type === "string"
				) {
					renameAll = tokens[k + 2].value;
				}
			}

			let brace = i + 2;
			while (brace < tokens.length && tokens[brace].value !== "{") brace++;
			const close = matchPair[brace];
			if (close === -1) break;

			let pendingRename = null;
			for (let p = brace + 1; p < close; p++) {
				if (tokens[p].type === "punct" && tokens[p].value === "#") {
					const attrOpen = p + 1;
					const attrClose = tokens[attrOpen]?.value === "[" ? matchPair[attrOpen] : -1;
					if (attrClose !== -1) {
						for (let a = attrOpen + 1; a + 2 < attrClose; a++) {
							if (
								tokens[a].type === "ident" &&
								tokens[a].value === "rename" &&
								tokens[a + 1].value === "=" &&
								tokens[a + 2].type === "string"
							) {
								pendingRename = tokens[a + 2].value;
							}
						}
						p = attrClose;
						continue;
					}
				}
				if (tokens[p].type === "ident" && /^[A-Z]/.test(tokens[p].value)) {
					const raw = tokens[p].value;
					let wire = pendingRename;
					if (!wire) {
						if (renameAll === "lowercase") wire = raw.toLowerCase();
						else if (renameAll === "kebab-case") wire = camelToKebab(raw);
						else wire = raw;
					}
					values.add(wire);
					pendingRename = null;
					// Skip any payload `(...)` or `{...}` until comma
					while (p + 1 < close && tokens[p + 1].value !== ",") {
						if (tokens[p + 1].value === "(" || tokens[p + 1].value === "{") {
							const endPayload = matchPair[p + 1];
							if (endPayload !== -1) {
								p = endPayload;
								continue;
							}
						}
						p++;
					}
				}
			}
			break;
		}
	}
	return values;
}

/**
 * Collects all `legacy_editor` keys read by Shared Core & App (`scene.rs`,
 * `captions.rs`, `audio_live.rs`, `document.rs`, `scene_assets.rs`, `mcp_runtime.rs`)
 * plus valid serialized enum sets for `BlurType` and `TextAnimationKind`.
 */
function loadCoreSchema(root, scannedSet, reportMissing) {
	const readKeys = new Set(NON_RENDER_METADATA_KEYS);

	const readerFiles = [
		CORE_SCENE_REL,
		CORE_CAPTIONS_REL,
		CORE_AUDIO_LIVE_REL,
		APP_SCENE_ASSETS_REL,
		APP_MCP_RUNTIME_REL,
	];

	for (const rel of readerFiles) {
		const full = join(root, rel);
		if (!existsSync(full)) {
			reportMissing(rel);
			continue;
		}
		scannedSet.add(rel);
		const { tokens, testMask } = getParsedRust(full);

		for (let i = 0; i < tokens.length; i++) {
			if (testMask[i]) continue;
			const t = tokens[i];
			// Collect identifier-shaped string literals referenced in Core/App readers
			// (covers both `.get("key")` and helper calls like `legacy_bool(legacy, "key")`).
			if (t.type === "string" && /^[a-z][A-Za-z0-9_]*$/.test(t.value)) {
				readKeys.add(t.value);
			}
		}
	}

	// Also extract `.get("...")` / `.remove("...")` keys from `document.rs` (e.g. `cameraFullscreenRegions`)
	let blurTypes = new Set(["blur", "mosaic"]);
	let textAnimations = new Set([
		"none",
		"fade",
		"rise",
		"pop",
		"slide-left",
		"typewriter",
		"pulse",
	]);
	const docFull = join(root, CORE_DOCUMENT_REL);
	if (existsSync(docFull)) {
		scannedSet.add(CORE_DOCUMENT_REL);
		const { tokens, testMask } = getParsedRust(docFull);
		for (let i = 0; i + 3 < tokens.length; i++) {
			if (testMask[i]) continue;
			if (
				tokens[i].type === "punct" &&
				tokens[i].value === "." &&
				tokens[i + 1].type === "ident" &&
				(tokens[i + 1].value === "get" || tokens[i + 1].value === "remove") &&
				tokens[i + 2].value === "(" &&
				tokens[i + 3].type === "string"
			) {
				readKeys.add(tokens[i + 3].value);
			}
		}
		const parsedBlur = parseRustSerdeEnum(docFull, "BlurType");
		if (parsedBlur.size > 0) blurTypes = parsedBlur;
		const parsedAnim = parseRustSerdeEnum(docFull, "TextAnimationKind");
		if (parsedAnim.size > 0) textAnimations = parsedAnim;
	} else {
		reportMissing(CORE_DOCUMENT_REL);
	}

	return { readKeys, blurTypes, textAnimations };
}

// ---------------------------------------------------------------------------
// Rule 1: core-offmenu-shader-effects-live
// ---------------------------------------------------------------------------

function checkCoreInvariants(root, scannedSet, findings) {
	const full = join(root, CORE_SCENE_REL);
	if (!existsSync(full)) {
		findings.push({
			rule: "core-offmenu-shader-effects-live",
			platform: "core",
			severity: "error",
			file: CORE_SCENE_REL,
			line: 1,
			message: `Required Core SSOT scene builder is missing: ${CORE_SCENE_REL}`,
		});
		return;
	}

	scannedSet.add(CORE_SCENE_REL);
	const { lineIdx, tokens, matchPair, testMask } = getParsedRust(full);

	const report = (line, message) => {
		if (lineIdx.isIgnored(line, "core-offmenu-shader-effects-live")) return;
		findings.push({
			rule: "core-offmenu-shader-effects-live",
			platform: "core",
			severity: "error",
			file: CORE_SCENE_REL,
			line,
			message,
		});
	};

	// Locate `pub fn build_scene_description(...) { ... }`
	let bodyOpen = -1;
	let bodyClose = -1;
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (testMask[i]) continue;
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "fn" &&
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === "build_scene_description"
		) {
			let p = i + 2;
			while (p < tokens.length && tokens[p].value !== "{") p++;
			if (p < tokens.length && matchPair[p] !== -1) {
				bodyOpen = p;
				bodyClose = matchPair[p];
			}
			break;
		}
	}

	if (bodyOpen === -1) {
		report(
			1,
			"`build_scene_description` function not found in `crates/openscreen-core/src/scene.rs`.",
		);
		return;
	}

	for (let i = bodyOpen + 1; i < bodyClose; i++) {
		if (testMask[i]) continue;

		// Forbid hardcoded `shader_effects: Vec::new()`, `vec![]`, or `Default::default()`
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "shader_effects" &&
			tokens[i + 1]?.type === "punct" &&
			tokens[i + 1].value === ":"
		) {
			const isVecNew =
				tokens[i + 2]?.value === "Vec" &&
				tokens[i + 3]?.value === "::" &&
				tokens[i + 4]?.value === "new" &&
				tokens[i + 5]?.value === "(" &&
				tokens[i + 6]?.value === ")";
			const isVecMacroEmpty =
				tokens[i + 2]?.value === "vec" &&
				tokens[i + 3]?.value === "!" &&
				tokens[i + 4]?.value === "[" &&
				tokens[i + 5]?.value === "]";
			const isDefaultEmpty =
				tokens[i + 2]?.value === "Default" &&
				tokens[i + 3]?.value === "::" &&
				tokens[i + 4]?.value === "default" &&
				tokens[i + 5]?.value === "(" &&
				tokens[i + 6]?.value === ")";
			if (isVecNew || isVecMacroEmpty || isDefaultEmpty) {
				report(
					tokens[i].line,
					"Hardcoded empty `shader_effects` in `build_scene_description` drops all Off-Menu runtime shader effects; compile `doc.shader_effects` / `doc.shader_effect_ranges` into `SceneDescription.shader_effects`.",
				);
			}
		}

		// Forbid hardcoded literal `depth_of_field: true` or `depth_of_field: false`
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "depth_of_field" &&
			tokens[i + 1]?.type === "punct" &&
			tokens[i + 1].value === ":" &&
			tokens[i + 2]?.type === "ident" &&
			(tokens[i + 2].value === "true" || tokens[i + 2].value === "false")
		) {
			report(
				tokens[i].line,
				`Hardcoded \`depth_of_field: ${tokens[i + 2].value}\` in \`build_scene_description\` ignores \`legacy_editor["depthOfField"]\`.`,
			);
		}
	}

	// Verify non-test `scene.rs` actually reads `"depthOfField"` and accesses `.shader_effects` / `shader_effect_ranges`
	let readsDepthOfField = false;
	let readsDocShaderEffects = false;
	for (let i = 0; i < tokens.length; i++) {
		if (testMask[i]) continue;
		if (tokens[i].type === "string" && tokens[i].value === "depthOfField") {
			readsDepthOfField = true;
		}
		if (
			tokens[i].type === "punct" &&
			tokens[i].value === "." &&
			tokens[i + 1]?.type === "ident" &&
			(tokens[i + 1].value === "shader_effects" || tokens[i + 1].value === "shader_effect_ranges")
		) {
			readsDocShaderEffects = true;
		}
	}

	if (!readsDepthOfField) {
		report(
			tokens[bodyOpen].line,
			'`scene.rs` never reads `legacy_editor["depthOfField"]`; wire real `depthOfField` preference into `SceneEffects.depth_of_field`.',
		);
	}
	if (!readsDocShaderEffects) {
		report(
			tokens[bodyOpen].line,
			"`scene.rs` never reads `doc.shader_effects` / `doc.shader_effect_ranges`; wire Off-Menu shader effects into `SceneDescription.shader_effects`.",
		);
	}
}

// ---------------------------------------------------------------------------
// Rule 2: macos-preview-uses-compositor-ssot
// ---------------------------------------------------------------------------

function checkMacOsInvariants(root, scannedSet, findings) {
	const rule = "macos-preview-uses-compositor-ssot";

	const report = (relFile, line, message, lineIdx = null) => {
		if (lineIdx?.isIgnored(line, rule)) return;
		findings.push({ rule, platform: "macos", severity: "error", file: relFile, line, message });
	};

	// 1. Verify C-ABI header declares `os_mac_preview_*` zero-copy compositor hooks
	const headerFull = join(root, MACOS_BRIDGE_HEADER_REL);
	if (!existsSync(headerFull)) {
		report(
			MACOS_BRIDGE_HEADER_REL,
			1,
			`Missing macOS C-ABI bridge header: ${MACOS_BRIDGE_HEADER_REL}`,
		);
	} else {
		scannedSet.add(MACOS_BRIDGE_HEADER_REL);
		const raw = readCached(headerFull);
		const stripped = stripCComments(raw);
		const requiredHeaderSymbols = [
			"os_mac_preview_create",
			"os_mac_preview_compose",
			"os_mac_preview_destroy",
		];
		for (const sym of requiredHeaderSymbols) {
			if (!new RegExp(`\\b${sym}\\b`).test(stripped)) {
				report(
					MACOS_BRIDGE_HEADER_REL,
					1,
					`macOS C-ABI header must declare \`${sym}\` to route live preview through \`compositor_macos::Compositor\`.`,
				);
			}
		}
		if (!/\bos_mac_preview_[a-z0-9_]*texture[a-z0-9_]*\b/.test(stripped)) {
			report(
				MACOS_BRIDGE_HEADER_REL,
				1,
				"macOS C-ABI header must expose zero-copy `os_mac_preview_rt_texture_ptr` (`MTLTexture` -> `CAMetalLayer`).",
			);
		}
	}

	// 2. Verify Rust `crates/openscreen-win/src/mac_bridge.rs` exports `os_mac_preview_*`
	const rustBridgeFull = join(root, MACOS_RUST_BRIDGE_REL);
	if (!existsSync(rustBridgeFull)) {
		report(MACOS_RUST_BRIDGE_REL, 1, `Missing Rust macOS bridge: ${MACOS_RUST_BRIDGE_REL}`);
	} else {
		scannedSet.add(MACOS_RUST_BRIDGE_REL);
		const { tokens, testMask } = getParsedRust(rustBridgeFull);
		const idents = new Set();
		for (let i = 0; i < tokens.length; i++) {
			if (!testMask[i] && tokens[i].type === "ident") idents.add(tokens[i].value);
		}
		if (!idents.has("os_mac_preview_create") || !idents.has("os_mac_preview_compose")) {
			report(
				MACOS_RUST_BRIDGE_REL,
				1,
				"`mac_bridge.rs` must export `os_mac_preview_create` and `os_mac_preview_compose` backed by `compositor_macos::Compositor`.",
			);
		}
		if (!idents.has("rt_texture_ptr")) {
			report(
				MACOS_RUST_BRIDGE_REL,
				1,
				"`mac_bridge.rs` must expose `Compositor::rt_texture_ptr()` for zero-copy VRAM->VRAM `CAMetalLayer` presentation.",
			);
		}
	}

	// 3. Verify Swift `OpenScreenCoreBridge` invokes `os_mac_preview_*` AND has no duplicated multi-pass MSL compositing shaders
	const bridgeSwiftFiles = walkFiles(join(root, MACOS_BRIDGE_SWIFT_DIR), ".swift");
	let bridgeCallsOsMacPreview = false;
	let bridgeUsesMetalLayer = false;

	for (const full of bridgeSwiftFiles) {
		const rel = toPosix(relative(root, full));
		scannedSet.add(rel);
		const { lineIdx, tokens } = getParsedSwift(full);

		for (const t of tokens) {
			if (t.type === "ident") {
				if (t.value.startsWith("os_mac_preview_")) bridgeCallsOsMacPreview = true;
				if (t.value === "CAMetalLayer" || t.value === "MTLTexture") bridgeUsesMetalLayer = true;
				if (FORBIDDEN_MACOS_PREVIEW_CPU_APIS.has(t.value)) {
					report(
						rel,
						t.line,
						`Forbidden CPU-copy preview API \`${t.value}\` in \`OpenScreenCoreBridge\`; macOS live preview must stay zero-copy VRAM->VRAM.`,
						lineIdx,
					);
				}
			} else if (t.type === "string" && /#include\s*<metal_stdlib>/.test(t.value)) {
				checkEmbeddedMslString(rel, t.value, t.line, lineIdx, report);
			}
		}
	}

	if (!bridgeCallsOsMacPreview) {
		report(
			MACOS_BRIDGE_SWIFT_DIR,
			1,
			"`native/macos/OpenScreenCoreBridge/` does not call `os_mac_preview_*`; main live preview must route through `compositor_macos::Compositor`.",
		);
	}
	if (!bridgeUsesMetalLayer) {
		report(
			MACOS_BRIDGE_SWIFT_DIR,
			1,
			"`native/macos/OpenScreenCoreBridge/` must present zero-copy `MTLTexture` frames to `CAMetalLayer`.",
		);
	}

	// 4. Scan `Preview/` for forbidden CPU-copy preview APIs and duplicated MSL compositing shaders
	const previewSwiftFiles = walkFiles(join(root, MACOS_PREVIEW_DIR), ".swift");
	for (const full of previewSwiftFiles) {
		const rel = toPosix(relative(root, full));
		scannedSet.add(rel);
		const { lineIdx, tokens } = getParsedSwift(full);

		for (const t of tokens) {
			if (t.type === "ident" && FORBIDDEN_MACOS_PREVIEW_CPU_APIS.has(t.value)) {
				report(
					rel,
					t.line,
					`Forbidden CPU-copy preview API \`${t.value}\` in \`Preview/\`; live preview must remain zero-copy via \`os_mac_preview_*\` + \`CAMetalLayer\`.`,
					lineIdx,
				);
			} else if (t.type === "string" && /#include\s*<metal_stdlib>/.test(t.value)) {
				checkEmbeddedMslString(rel, t.value, t.line, lineIdx, report);
			}
		}
	}

	// Also reject standalone `.metal` files under `native/macos/` containing duplicated compositing shaders
	for (const full of walkFiles(join(root, "native/macos"), ".metal")) {
		const rel = toPosix(relative(root, full));
		scannedSet.add(rel);
		const src = readCached(full);
		const lineIdx = buildLineIndex(src);
		checkEmbeddedMslString(rel, src, 1, lineIdx, report);
	}
}

function checkEmbeddedMslString(relPath, mslSource, baseLine, lineIdx, report) {
	const cleaned = stripCComments(mslSource);

	if (/\bOS_VOGEL_TAPS\b/.test(cleaned)) {
		const idx = cleaned.indexOf("OS_VOGEL_TAPS");
		const line = baseLine + lineNumberAtOffset(cleaned, idx) - 1;
		report(
			relPath,
			line,
			"Duplicated `OS_VOGEL_TAPS` webcam blur shader in macOS preview MSL; all effects must execute inside `crates/compositor/src/compositor_macos.rs`.",
			lineIdx,
		);
	}

	const entryRe = /\b(fragment|kernel)\s+[A-Za-z0-9_<>\s*]+\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(/g;
	const fragmentNames = [];
	for (const m of cleaned.matchAll(entryRe)) {
		const kind = m[1];
		const fnName = m[2];
		const line = baseLine + lineNumberAtOffset(cleaned, m.index) - 1;
		if (kind === "fragment") fragmentNames.push({ fnName, line });

		if (FORBIDDEN_MACOS_MSL_COMPOSITE_RE.test(fnName)) {
			report(
				relPath,
				line,
				`Duplicated video-compositing MSL ${kind} shader \`${fnName}\` outside thin fullscreen \`rt\` blit pass; move all compositing to \`compositor_macos::Compositor\`.`,
				lineIdx,
			);
		}
	}

	if (fragmentNames.length > 1) {
		report(
			relPath,
			fragmentNames[1].line,
			`macOS preview host defines ${fragmentNames.length} MSL fragment shaders (${fragmentNames.map((f) => f.fnName).join(", ")}); only a single thin fullscreen \`rt\` blit fragment pass is permitted.`,
			lineIdx,
		);
	}
}

// ---------------------------------------------------------------------------
// Rule 3: linux-preview-uses-compositor-ssot
// ---------------------------------------------------------------------------

function checkLinuxInvariants(root, scannedSet, findings) {
	const rule = "linux-preview-uses-compositor-ssot";

	const report = (relFile, line, message, lineIdx = null) => {
		if (lineIdx?.isIgnored(line, rule)) return;
		findings.push({ rule, platform: "linux", severity: "error", file: relFile, line, message });
	};

	// 1. Verify `compositor_bridge.rs` exists and uses `openscreen_compositor::Compositor`
	const bridgeFull = join(root, LINUX_BRIDGE_REL);
	if (!existsSync(bridgeFull)) {
		report(
			LINUX_BRIDGE_REL,
			1,
			`Missing Linux SSOT compositor preview bridge \`${LINUX_BRIDGE_REL}\`; main live preview must route through \`openscreen_compositor::Compositor\`.`,
		);
	} else {
		scannedSet.add(LINUX_BRIDGE_REL);
		const { lineIdx, tokens, testMask } = getParsedRust(bridgeFull);

		let hasCompositorCrate = false;
		let hasCompositorType = false;
		let hasComposeFrame = false;
		for (let i = 0; i < tokens.length; i++) {
			if (testMask[i]) continue;
			if (tokens[i].type === "ident") {
				if (tokens[i].value === "openscreen_compositor") hasCompositorCrate = true;
				if (tokens[i].value === "Compositor") hasCompositorType = true;
				if (tokens[i].value === "compose_frame") hasComposeFrame = true;
				if (
					tokens[i].value === "Command" &&
					tokens[i + 1]?.value === "::" &&
					tokens[i + 2]?.value === "new"
				) {
					report(
						LINUX_BRIDGE_REL,
						tokens[i].line,
						"Linux `compositor_bridge.rs` must not spawn `Command::new(...)` CLI subprocesses (e.g. `ffmpeg`); decode in-process via `pipeline_linux::Decoder` + `Compositor`.",
						lineIdx,
					);
				}
			}
		}
		if (!hasCompositorCrate || !hasCompositorType || !hasComposeFrame) {
			report(
				LINUX_BRIDGE_REL,
				1,
				"Linux `compositor_bridge.rs` must drive `openscreen_compositor::Compositor::compose_frame` for SSOT live preview.",
				lineIdx,
			);
		}
	}

	// 2. Verify `lib.rs` declares `mod compositor_bridge;`
	const libFull = join(root, LINUX_LIB_REL);
	if (existsSync(libFull)) {
		scannedSet.add(LINUX_LIB_REL);
		const { tokens, testMask } = getParsedRust(libFull);
		let declared = false;
		for (let i = 0; i + 1 < tokens.length; i++) {
			if (testMask[i]) continue;
			if (
				tokens[i].type === "ident" &&
				tokens[i].value === "mod" &&
				tokens[i + 1].type === "ident" &&
				tokens[i + 1].value === "compositor_bridge"
			) {
				declared = true;
				break;
			}
		}
		if (!declared) {
			report(
				LINUX_LIB_REL,
				1,
				"`native/linux/openscreen-linux/src/lib.rs` must expose `mod compositor_bridge;`.",
			);
		}
	}

	// 3. Verify `gpu_surface.rs` uses `compositor_bridge` + `DmabufTextureBuilder` + `MemoryTexture`,
	//    never spawns `ffmpeg` subprocesses, and never paints Cairo cursor sprites or annotations.
	const gpuFull = join(root, LINUX_GPU_SURFACE_REL);
	if (!existsSync(gpuFull)) {
		report(LINUX_GPU_SURFACE_REL, 1, `Missing Linux GPU surface file: ${LINUX_GPU_SURFACE_REL}`);
	} else {
		scannedSet.add(LINUX_GPU_SURFACE_REL);
		const { lineIdx, tokens, testMask } = getParsedRust(gpuFull);

		let hasDmabufBuilder = false;
		let hasMemoryTexture = false;
		let hasCompositedBridge = false;

		for (let i = 0; i < tokens.length; i++) {
			if (testMask[i]) continue;
			const t = tokens[i];
			if (t.type !== "ident") continue;

			if (t.value === "DmabufTextureBuilder") hasDmabufBuilder = true;
			if (t.value === "MemoryTexture") hasMemoryTexture = true;
			if (
				t.value === "compositor_bridge" ||
				t.value === "CompositedFrame" ||
				t.value === "present_composited_frame"
			) {
				hasCompositedBridge = true;
			}

			if (
				t.value === "Command" &&
				tokens[i + 1]?.value === "::" &&
				tokens[i + 2]?.value === "new"
			) {
				report(
					LINUX_GPU_SURFACE_REL,
					t.line,
					"Forbidden subprocess spawn `Command::new(...)` inside `gpu_surface.rs` (`StageGpuPaintable`); route live preview through `compositor_bridge.rs`.",
					lineIdx,
				);
			}

			if (FORBIDDEN_LINUX_CAIRO_PREVIEW_IDENTS.has(t.value)) {
				report(
					LINUX_GPU_SURFACE_REL,
					t.line,
					`Forbidden Cairo main-preview renderer \`${t.value}\` in \`gpu_surface.rs\`; \`openscreen_compositor::Compositor\` owns 100% of cursor/annotation/device-frame pixels and \`overlay_canvas\` draws interactive gizmos only.`,
					lineIdx,
				);
			}
		}

		if (!hasCompositedBridge) {
			report(
				LINUX_GPU_SURFACE_REL,
				1,
				"`gpu_surface.rs` must present composited frames from `compositor_bridge` (`CompositedFrame` / `present_composited_frame`).",
				lineIdx,
			);
		}
		if (!hasDmabufBuilder) {
			report(
				LINUX_GPU_SURFACE_REL,
				1,
				"`gpu_surface.rs` must support zero-copy DMA-BUF presentation via `DmabufTextureBuilder`.",
				lineIdx,
			);
		}
		if (!hasMemoryTexture) {
			report(
				LINUX_GPU_SURFACE_REL,
				1,
				"`gpu_surface.rs` must support `gdk::MemoryTexture` fallback for `llvmpipe`/Xvfb hosts.",
				lineIdx,
			);
		}
	}

	// 4. Verify `widgets/app.rs` routes main preview through `compositor_bridge`
	const appFull = join(root, LINUX_APP_WIDGET_REL);
	if (existsSync(appFull)) {
		scannedSet.add(LINUX_APP_WIDGET_REL);
		const { lineIdx, tokens, testMask } = getParsedRust(appFull);
		let wired = false;
		for (let i = 0; i < tokens.length; i++) {
			if (testMask[i]) continue;
			if (
				tokens[i].type === "ident" &&
				(tokens[i].value === "compositor_bridge" || tokens[i].value === "AsyncCompositorWorker")
			) {
				wired = true;
				break;
			}
		}
		if (!wired) {
			report(
				LINUX_APP_WIDGET_REL,
				1,
				"`widgets/app.rs` must drive main stage live preview via `compositor_bridge::AsyncCompositorWorker` instead of `ffmpeg` CLI decoding.",
				lineIdx,
			);
		}
	}

	// 5. Verify Linux UI never writes raw `0..100` percentages into `backgroundBlur` / `motionBlurAmount`
	for (const full of walkFiles(join(root, LINUX_SRC_DIR), ".rs")) {
		const rel = toPosix(relative(root, full));
		scannedSet.add(rel);
		const src = readCached(full);
		if (!src.includes("backgroundBlur") && !src.includes("motionBlurAmount")) continue;
		const { lineIdx, tokens, matchPair, parentOpen, testMask } = getParsedRust(full);
		checkLinuxBlurUnitWrites(rel, tokens, matchPair, parentOpen, testMask, lineIdx, report);
	}

	// 6. Verify `package-linux-native.sh` stages the bundled pro webcam cutout model
	const linuxPkgFull = join(root, LINUX_PACKAGE_SH_REL);
	if (existsSync(linuxPkgFull)) {
		scannedSet.add(LINUX_PACKAGE_SH_REL);
		const raw = readCached(linuxPkgFull);
		const lineIdx = buildLineIndex(raw);
		if (!raw.includes("pp_humansegv2_lite_320x192.onnx")) {
			report(
				LINUX_PACKAGE_SH_REL,
				1,
				"`package-linux-native.sh` must stage `public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx` so packaged Linux builds ship bundled offline webcam cutout.",
				lineIdx,
			);
		}
	}
}

/**
 * Checks every write to `"backgroundBlur"` or `"motionBlurAmount"` in Linux Rust code
 * (`set_legacy_editor_field` or `.insert`) to ensure values are normalized to canonical `0.0..1.0`
 * rather than raw `0..100` percentages.
 */
function checkLinuxBlurUnitWrites(
	relPath,
	tokens,
	matchPair,
	parentOpen,
	testMask,
	lineIdx,
	report,
) {
	const BLUR_KEYS = new Set(["backgroundBlur", "motionBlurAmount"]);

	for (let i = 0; i + 4 < tokens.length; i++) {
		if (testMask[i]) continue;

		let keyTok = null;
		let valStart = -1;
		let valEnd = -1;

		// Pattern A: set_legacy_editor_field(<doc>, "backgroundBlur"|"motionBlurAmount", <value>)
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "set_legacy_editor_field" &&
			tokens[i + 1].value === "("
		) {
			const callClose = matchPair[i + 1];
			if (callClose === -1) continue;
			const args = splitTopLevelArgs(tokens, matchPair, i + 1, callClose);
			if (args.length >= 3 && args[1].length === 1 && tokens[args[1][0]].type === "string") {
				const k = tokens[args[1][0]].value;
				if (BLUR_KEYS.has(k)) {
					keyTok = tokens[args[1][0]];
					valStart = args[2][0];
					valEnd = args[2][args[2].length - 1];
				}
			}
		}

		// Pattern B: .insert("backgroundBlur"|"motionBlurAmount"..., <value>)
		if (
			!keyTok &&
			tokens[i].type === "punct" &&
			tokens[i].value === "." &&
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === "insert" &&
			tokens[i + 2].value === "("
		) {
			const callClose = matchPair[i + 2];
			if (callClose === -1) continue;
			const args = splitTopLevelArgs(tokens, matchPair, i + 2, callClose);
			if (args.length >= 2 && tokens[args[0][0]]?.type === "string") {
				const k = tokens[args[0][0]].value;
				if (BLUR_KEYS.has(k)) {
					keyTok = tokens[args[0][0]];
					valStart = args[1][0];
					valEnd = args[1][args[1].length - 1];
				}
			}
		}

		if (!keyTok || valStart === -1) continue;

		// Inspect the value expression tokens `[valStart..valEnd]`
		const exprHasNormalization = exprNormalizesPercent(tokens, valStart, valEnd);
		if (exprHasNormalization) continue;

		// Check 1: raw `*_pct` identifier written without `/ 100.0` or `* 0.01`
		for (let k = valStart; k <= valEnd; k++) {
			if (tokens[k].type === "ident" && /_pct$/i.test(tokens[k].value)) {
				report(
					relPath,
					keyTok.line,
					`Raw 0..100 percentage field \`${tokens[k].value}\` written to \`${keyTok.value}\` without normalizing to canonical \`0.0..1.0\` (\`/ 100.0\`).`,
					lineIdx,
				);
				break;
			}
		}

		// Check 2: standalone numeric literal > 1.0 written directly (excluding divisors after `/`)
		for (let k = valStart; k <= valEnd; k++) {
			if (tokens[k].type === "number") {
				const prev = tokens[k - 1];
				if (prev?.type === "punct" && prev.value === "/") continue;
				const num = Number.parseFloat(tokens[k].value.replace(/_/g, ""));
				if (Number.isFinite(num) && num > 1.0) {
					report(
						relPath,
						keyTok.line,
						`Out-of-range numeric literal \`${tokens[k].value}\` written to \`${keyTok.value}\`; canonical schema expects \`0.0..1.0\`.`,
						lineIdx,
					);
					break;
				}
			}
		}

		// Check 3: inside a `connect_value_changed` callback, local variable assigned raw `s.value()`
		// without `/ 100.0`, `* 0.01`, or `.clamp(0.0, 1.0)`.
		const valIdents = [];
		for (let k = valStart; k <= valEnd; k++) {
			if (
				tokens[k].type === "ident" &&
				tokens[k].value !== "serde_json" &&
				tokens[k].value !== "json"
			) {
				valIdents.push(tokens[k].value);
			}
		}
		if (valIdents.length === 1) {
			const varName = valIdents[0];
			// Walk enclosing blocks (up to 3 levels) looking for `let <varName> = <scale>.value();`
			let blk = parentOpen[i];
			for (let depth = 0; depth < 3 && blk !== -1; depth++) {
				const blkClose = matchPair[blk];
				if (blkClose !== -1) {
					let foundRawScaleValue = false;
					for (let k = blk + 1; k < i; k++) {
						if (
							tokens[k].type === "ident" &&
							tokens[k].value === "let" &&
							tokens[k + 1]?.type === "ident" &&
							tokens[k + 1].value === varName &&
							tokens[k + 2]?.value === "="
						) {
							let semi = k + 3;
							while (semi < i && tokens[semi].value !== ";") semi++;
							// Check if initializer calls `.value()` without normalizing
							let callsDotValue = false;
							for (let m = k + 3; m < semi; m++) {
								if (
									tokens[m].value === "." &&
									tokens[m + 1]?.value === "value" &&
									tokens[m + 2]?.value === "("
								) {
									callsDotValue = true;
									break;
								}
							}
							if (callsDotValue && !exprNormalizesPercent(tokens, k + 3, semi - 1)) {
								foundRawScaleValue = true;
							}
							break;
						}
					}
					if (foundRawScaleValue) {
						report(
							relPath,
							keyTok.line,
							`Unnormalized \`0..100\` slider \`value()\` variable \`${varName}\` written directly into \`${keyTok.value}\` (causes 100x Export corruption; divide by \`100.0\` and clamp to \`0.0..=1.0\`).`,
							lineIdx,
						);
						break;
					}
				}
				blk = parentOpen[blk];
			}
		}
	}
}

function exprNormalizesPercent(tokens, start, end) {
	for (let k = start; k <= end; k++) {
		const t = tokens[k];
		if (t.type === "punct" && t.value === "/" && tokens[k + 1]?.type === "number") {
			const denom = Number.parseFloat(tokens[k + 1].value.replace(/_/g, ""));
			if (denom >= 99.0 && denom <= 101.0) return true;
		}
		if (t.type === "punct" && t.value === "*" && tokens[k + 1]?.type === "number") {
			const factor = Number.parseFloat(tokens[k + 1].value.replace(/_/g, ""));
			if (factor > 0 && factor <= 0.02) return true;
		}
		if (t.type === "ident" && /(pct_to_unit|percent_to_unit|normalize_blur)/i.test(t.value)) {
			return true;
		}
	}
	return false;
}

function splitTopLevelArgs(tokens, matchPair, openParenIdx, closeParenIdx) {
	const args = [];
	let cur = [];
	let p = openParenIdx + 1;
	while (p < closeParenIdx) {
		const t = tokens[p];
		if (t.type === "punct" && t.value === ",") {
			args.push(cur);
			cur = [];
			p++;
			continue;
		}
		if (t.type === "punct" && (t.value === "(" || t.value === "{" || t.value === "[")) {
			const close = matchPair[p];
			if (close !== -1 && close < closeParenIdx) {
				for (let k = p; k <= close; k++) cur.push(k);
				p = close + 1;
				continue;
			}
		}
		cur.push(p);
		p++;
	}
	if (cur.length > 0) args.push(cur);
	return args;
}

// ---------------------------------------------------------------------------
// Rule 4: windows-preview-uses-compositor-ssot
// ---------------------------------------------------------------------------

function checkWindowsInvariants(root, scannedSet, findings) {
	const rule = "windows-preview-uses-compositor-ssot";

	const report = (relFile, line, message, lineIdx = null) => {
		if (lineIdx?.isIgnored(line, rule)) return;
		findings.push({ rule, platform: "windows", severity: "error", file: relFile, line, message });
	};

	// 1. Verify `compositor_bridge.rs` routes through `openscreen_compositor::Compositor`
	//    and NEVER calls `clear_cursor()` when `!cursorShow` / `!scene_cursor_show`.
	const bridgeFull = join(root, WINDOWS_BRIDGE_REL);
	if (!existsSync(bridgeFull)) {
		report(
			WINDOWS_BRIDGE_REL,
			1,
			`Missing Windows compositor preview bridge: ${WINDOWS_BRIDGE_REL}`,
		);
	} else {
		scannedSet.add(WINDOWS_BRIDGE_REL);
		const { lineIdx, tokens, matchPair, testMask } = getParsedRust(bridgeFull);

		let hasCompositorCrate = false;
		let hasCompositorType = false;
		let hasComposeFrame = false;

		for (let i = 0; i < tokens.length; i++) {
			if (testMask[i]) continue;
			const t = tokens[i];
			if (t.type === "ident") {
				if (t.value === "openscreen_compositor") hasCompositorCrate = true;
				if (t.value === "Compositor") hasCompositorType = true;
				if (t.value === "compose_frame") hasComposeFrame = true;
			}

			// Detect `if !scene_cursor_show { ... comp.clear_cursor() ... }`
			// (also catches `!cursor_show`, `!cursorShow`, `scene_cursor_show == false`)
			if (t.type === "ident" && t.value === "if") {
				let brace = i + 1;
				while (brace < tokens.length && tokens[brace].value !== "{") {
					if (tokens[brace].value === "(" || tokens[brace].value === "[") {
						const close = matchPair[brace];
						if (close !== -1) {
							brace = close + 1;
							continue;
						}
					}
					brace++;
				}
				if (brace >= tokens.length || matchPair[brace] === -1) continue;
				const thenClose = matchPair[brace];

				let negatesCursorShow = false;
				for (let k = i + 1; k < brace; k++) {
					const isCursorShowIdent = (tok) =>
						tok?.type === "ident" && /^(scene_)?cursor_?show$/i.test(tok.value);
					if (tokens[k].value === "!" && isCursorShowIdent(tokens[k + 1])) {
						negatesCursorShow = true;
						break;
					}
					if (
						isCursorShowIdent(tokens[k]) &&
						tokens[k + 1]?.value === "==" &&
						tokens[k + 2]?.value === "false"
					) {
						negatesCursorShow = true;
						break;
					}
				}
				if (!negatesCursorShow) continue;

				for (let k = brace + 1; k < thenClose; k++) {
					if (
						tokens[k].type === "ident" &&
						tokens[k].value === "clear_cursor" &&
						tokens[k + 1]?.value === "("
					) {
						report(
							WINDOWS_BRIDGE_REL,
							tokens[k].line,
							"`compositor_bridge.rs` calls `clear_cursor()` when `!cursorShow`; keep cursor telemetry loaded so Auto-Focus Zoom and 9:16 Follow-Cursor still work while cursor visual is hidden.",
							lineIdx,
						);
					}
				}
			}
		}

		if (!hasCompositorCrate || !hasCompositorType || !hasComposeFrame) {
			report(
				WINDOWS_BRIDGE_REL,
				1,
				"`crates/openscreen-win/src/compositor_bridge.rs` must route live preview through `openscreen_compositor::Compositor::compose_frame`.",
				lineIdx,
			);
		}
	}

	// 2. Verify `crates/openscreen-win/scripts/package-windows-native.ps1` copies `public/` assets
	const pkgFull = join(root, WINDOWS_PACKAGE_PS1_REL);
	if (!existsSync(pkgFull)) {
		report(
			WINDOWS_PACKAGE_PS1_REL,
			1,
			`Missing Windows native packaging script: ${WINDOWS_PACKAGE_PS1_REL}`,
		);
	} else {
		scannedSet.add(WINDOWS_PACKAGE_PS1_REL);
		const raw = readCached(pkgFull);
		const lineIdx = buildLineIndex(raw);
		const stripped = stripPowerShellComments(raw);
		const hasPublicRef = /["'\\/]public(?:["'\\/]|$)/i.test(stripped);
		const missingSubdirs = REQUIRED_WINDOWS_PUBLIC_SUBDIRS.filter(
			(dir) => !new RegExp(`["'\\\\/]${dir}(?:["'\\\\/]|$)`, "i").test(stripped),
		);
		const copiesWholePublicDir =
			/Copy-Item[^\n]*public/i.test(stripped) &&
			/Join-Path\s+\$RepoRoot\s+["']public["']/i.test(stripped) &&
			missingSubdirs.length === REQUIRED_WINDOWS_PUBLIC_SUBDIRS.length;

		if (!hasPublicRef) {
			report(
				WINDOWS_PACKAGE_PS1_REL,
				1,
				"`package-windows-native.ps1` does not stage `public/` assets (`wallpapers/`, `cursors/`, `fonts/`, `sounds/`, `mediapipe/`); packaged Windows builds will lose 2D/3D cursors, wallpapers, ONNX cutout, and click sounds.",
				lineIdx,
			);
		} else if (!copiesWholePublicDir && missingSubdirs.length > 0) {
			report(
				WINDOWS_PACKAGE_PS1_REL,
				1,
				`\`package-windows-native.ps1\` omits required \`public/\` asset directories: ${missingSubdirs.join(", ")}.`,
				lineIdx,
			);
		}
		if (!copiesWholePublicDir && !stripped.includes("pp_humansegv2_lite_320x192.onnx")) {
			report(
				WINDOWS_PACKAGE_PS1_REL,
				1,
				"`package-windows-native.ps1` must stage `public/mediapipe/selfie_segmentation/pp_humansegv2_lite_320x192.onnx` so packaged Windows builds ship bundled offline webcam cutout.",
				lineIdx,
			);
		}
		if (!existsSync(join(root, BUNDLED_CUTOUT_MODEL_REL))) {
			report(
				BUNDLED_CUTOUT_MODEL_REL,
				1,
				`Missing bundled Apache-2.0 webcam cutout model: ${BUNDLED_CUTOUT_MODEL_REL}`,
			);
		}
	}
}

// ---------------------------------------------------------------------------
// Rule 5: ui-schema-read-coverage
// ---------------------------------------------------------------------------

function checkUiSchemaReadCoverage(root, platform, schema, scannedSet, findings) {
	const rule = "ui-schema-read-coverage";

	const report = (plat, relFile, line, message, lineIdx = null) => {
		if (lineIdx?.isIgnored(line, rule)) return;
		findings.push({ rule, platform: plat, severity: "error", file: relFile, line, message });
	};

	const checkKey = (plat, relFile, key, line, lineIdx) => {
		if (schema.readKeys.has(key)) return;
		report(
			plat,
			relFile,
			line,
			`Frontend writes unrecognized/dead \`legacy_editor\` key \`"${key}"\` that Core (\`scene.rs\` / \`scene_assets.rs\` / \`captions.rs\`) never reads.`,
			lineIdx,
		);
	};

	// --- macOS Swift UI writes ---
	if (platform === "all" || platform === "macos") {
		for (const full of walkFiles(join(root, MACOS_APP_SOURCES_DIR), ".swift")) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (
				!src.includes("legacyEditor") &&
				!src.includes("textAnimation") &&
				!src.includes("blurData")
			) {
				continue;
			}
			const { lineIdx, tokens, matchPair, parentOpen } = getParsedSwift(full);

			checkSwiftLegacyEditorWrites(rel, tokens, matchPair, parentOpen, lineIdx, (k, line) =>
				checkKey("macos", rel, k, line, lineIdx),
			);
			checkSwiftDocumentEnums(rel, tokens, matchPair, parentOpen, schema, lineIdx, (line, msg) =>
				report("macos", rel, line, msg, lineIdx),
			);
		}
	}

	// --- Linux Rust UI writes ---
	if (platform === "all" || platform === "linux") {
		for (const full of walkFiles(join(root, LINUX_SRC_DIR), ".rs")) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (
				!src.includes("legacy_editor") &&
				!src.includes("set_legacy_editor_field") &&
				!src.includes("textAnimation")
			) {
				continue;
			}
			const { lineIdx, tokens, matchPair, testMask } = getParsedRust(full);

			checkRustLegacyEditorWrites(rel, tokens, matchPair, testMask, (k, line) =>
				checkKey("linux", rel, k, line, lineIdx),
			);
			checkRustDocumentEnums(tokens, testMask, schema, (line, msg) =>
				report("linux", rel, line, msg, lineIdx),
			);
		}
	}

	// --- Windows Rust UI writes ---
	if (platform === "all" || platform === "windows") {
		for (const full of walkFiles(join(root, WINDOWS_SRC_DIR), ".rs")) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (
				!src.includes("legacy_editor") &&
				!src.includes("set_legacy_editor_field") &&
				!src.includes("textAnimation")
			) {
				continue;
			}
			const { lineIdx, tokens, matchPair, testMask } = getParsedRust(full);

			checkRustLegacyEditorWrites(rel, tokens, matchPair, testMask, (k, line) =>
				checkKey("windows", rel, k, line, lineIdx),
			);
			checkRustDocumentEnums(tokens, testMask, schema, (line, msg) =>
				report("windows", rel, line, msg, lineIdx),
			);
		}
	}
}

function checkSwiftLegacyEditorWrites(_rel, tokens, matchPair, parentOpen, _lineIdx, onWriteKey) {
	// Track local variables bound to `*.legacyEditor` within their enclosing `{ ... }` block
	// (e.g. `var legacy = document.legacyEditor ?? [:]`), plus direct `.legacyEditor?["key"] = ...`.
	const scopedLegacyVars = new Map(); // blockOpenIdx -> Set<varName>

	for (let i = 0; i + 4 < tokens.length; i++) {
		// Pattern 1: `var <name> = ... .legacyEditor ...`
		if (
			tokens[i].type === "ident" &&
			(tokens[i].value === "var" || tokens[i].value === "let") &&
			tokens[i + 1].type === "ident" &&
			tokens[i + 2].value === "="
		) {
			const varName = tokens[i + 1].value;
			const scope = parentOpen[i];
			for (let k = i + 3; k < Math.min(tokens.length, i + 12); k++) {
				if (tokens[k].line !== tokens[i].line && tokens[k].value === "=") break;
				if (
					tokens[k].type === "punct" &&
					tokens[k].value === "." &&
					tokens[k + 1]?.type === "ident" &&
					tokens[k + 1].value === "legacyEditor"
				) {
					if (!scopedLegacyVars.has(scope)) scopedLegacyVars.set(scope, new Set());
					scopedLegacyVars.get(scope).add(varName);
					break;
				}
			}
		}

		// Pattern 2: `<legacyVar>["<key>"] = ...`
		if (
			tokens[i].type === "ident" &&
			tokens[i + 1]?.value === "[" &&
			tokens[i + 2]?.type === "string" &&
			tokens[i + 3]?.value === "]" &&
			tokens[i + 4]?.value === "="
		) {
			const ident = tokens[i].value;
			let isLegacyVar = ident === "legacyEditor";
			if (!isLegacyVar) {
				let cur = parentOpen[i];
				while (cur !== -1) {
					if (scopedLegacyVars.get(cur)?.has(ident)) {
						isLegacyVar = true;
						break;
					}
					cur = parentOpen[cur];
				}
			}
			if (isLegacyVar) {
				onWriteKey(tokens[i + 2].value, tokens[i + 2].line);
			}
		}

		// Pattern 3: `.legacyEditor?["<key>"] = ...`
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "legacyEditor" &&
			tokens[i + 1]?.value === "?" &&
			tokens[i + 2]?.value === "[" &&
			tokens[i + 3]?.type === "string" &&
			tokens[i + 4]?.value === "]" &&
			tokens[i + 5]?.value === "="
		) {
			onWriteKey(tokens[i + 3].value, tokens[i + 3].line);
		}
	}
	void matchPair;
}

/**
 * Checks Swift UI enum string literals written into `textAnimation` and `blurData.type`
 * against Core's canonical `TextAnimationKind` and `BlurType` serde variants.
 */
function checkSwiftDocumentEnums(_rel, tokens, matchPair, parentOpen, schema, _lineIdx, report) {
	// Helper: given an identifier written to `.textAnimation = <var>` or `.type = <var>` (in blurData),
	// walk enclosing `ForEach([("val", label), ...]) { <var>, ... in ... }` blocks and validate literals.
	const validateEnumAssign = (assignIdx, validSet, enumLabel) => {
		const rhs = tokens[assignIdx + 1];
		if (!rhs) return;

		if (rhs.type === "string") {
			if (!validSet.has(rhs.value)) {
				report(
					rhs.line,
					`Invalid ${enumLabel} string literal \`"${rhs.value}"\` (Core serde accepts: ${[...validSet].join(", ")}).`,
				);
			}
			return;
		}

		if (rhs.type !== "ident") return;
		const loopVar = rhs.value;

		// Walk up enclosing closure blocks looking for `ForEach([ ... ]) { <loopVar>, ... in`
		let blk = parentOpen[assignIdx];
		while (blk !== -1) {
			if (tokens[blk].value === "{") {
				// Check if closure params start with `<loopVar>`
				let hasParam = false;
				for (let p = blk + 1; p < Math.min(tokens.length, blk + 12); p++) {
					if (tokens[p].type === "ident" && tokens[p].value === "in") break;
					if (tokens[p].type === "ident" && tokens[p].value === loopVar) {
						hasParam = true;
						break;
					}
				}
				if (hasParam && tokens[blk - 1]?.value === ")") {
					const callOpen = matchPair[blk - 1];
					if (callOpen !== -1 && tokens[callOpen - 1]?.value === "ForEach") {
						// Find array `[ ... ]` inside ForEach(...)
						const arrOpen = callOpen + 1;
						const arrClose = tokens[arrOpen]?.value === "[" ? matchPair[arrOpen] : -1;
						if (arrClose !== -1) {
							let p = arrOpen + 1;
							while (p < arrClose) {
								if (tokens[p].value === "(" && tokens[p + 1]?.type === "string") {
									const lit = tokens[p + 1];
									if (!validSet.has(lit.value)) {
										report(
											lit.line,
											`Invalid ${enumLabel} option \`"${lit.value}"\` fed into \`${loopVar}\` (Core serde accepts: ${[...validSet].join(", ")}).`,
										);
									}
									const tupleClose = matchPair[p];
									if (tupleClose !== -1) {
										p = tupleClose + 1;
										continue;
									}
								} else if (tokens[p].type === "string" && parentOpen[p] === arrOpen) {
									const lit = tokens[p];
									if (!validSet.has(lit.value)) {
										report(
											lit.line,
											`Invalid ${enumLabel} option \`"${lit.value}"\` fed into \`${loopVar}\` (Core serde accepts: ${[...validSet].join(", ")}).`,
										);
									}
								}
								p++;
							}
						}
						return;
					}
				}
			}
			blk = parentOpen[blk];
		}
	};

	for (let i = 0; i + 2 < tokens.length; i++) {
		if (tokens[i].value !== ".") continue;

		// `.textAnimation = ...`
		if (
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === "textAnimation" &&
			tokens[i + 2].value === "="
		) {
			validateEnumAssign(i + 2, schema.textAnimations, "TextAnimationKind");
		}

		// `updated.type = ...` where enclosing block references `blurData` / `BlurDataModel`
		if (
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === "type" &&
			tokens[i + 2].value === "="
		) {
			const blk = parentOpen[i];
			const blkClose = blk !== -1 ? matchPair[blk] : -1;
			let isBlurBlock = false;
			if (blk !== -1 && blkClose !== -1) {
				for (let k = blk + 1; k < blkClose; k++) {
					if (
						tokens[k].type === "ident" &&
						(tokens[k].value === "blurData" || tokens[k].value === "BlurDataModel")
					) {
						isBlurBlock = true;
						break;
					}
				}
			}
			if (isBlurBlock) {
				validateEnumAssign(i + 2, schema.blurTypes, "BlurType");
			}
		}
	}
}

function checkRustLegacyEditorWrites(_rel, tokens, matchPair, testMask, onWriteKey) {
	// 1. Direct `set_legacy_editor_field(<doc>, "<key>", ...)` calls
	for (let i = 0; i + 3 < tokens.length; i++) {
		if (testMask[i]) continue;
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "set_legacy_editor_field" &&
			tokens[i + 1].value === "("
		) {
			const callClose = matchPair[i + 1];
			if (callClose === -1) continue;
			const args = splitTopLevelArgs(tokens, matchPair, i + 1, callClose);
			if (args.length >= 2 && args[1].length === 1 && tokens[args[1][0]].type === "string") {
				onWriteKey(tokens[args[1][0]].value, tokens[args[1][0]].line);
			}
		}
	}

	// 2. Direct `obj.insert("<key>".into(), ...)` inside `if let Some(obj) = <expr>.as_object_mut()`
	//    when the enclosing function writes to `legacy_editor`.
	for (let i = 0; i + 4 < tokens.length; i++) {
		if (testMask[i]) continue;
		if (tokens[i].type === "ident" && tokens[i].value === "fn") {
			let p = i + 1;
			while (p < tokens.length && tokens[p].value !== "{" && tokens[p].value !== ";") p++;
			if (p >= tokens.length || tokens[p].value !== "{") continue;
			const fnClose = matchPair[p];
			if (fnClose === -1) continue;

			// Track any variable bound from `.legacy_editor` -> `as_object_mut()` inside this fn
			const legacyMapVars = new Set();
			for (let k = p + 1; k + 3 < fnClose; k++) {
				if (testMask[k]) continue;
				// `let <var> = ... .legacy_editor`
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "let" &&
					(tokens[k + 1]?.type === "ident" ||
						(tokens[k + 1]?.value === "mut" && tokens[k + 2]?.type === "ident"))
				) {
					const varName = tokens[k + 1].value === "mut" ? tokens[k + 2].value : tokens[k + 1].value;
					let semi = k + 2;
					while (semi < fnClose && tokens[semi].value !== ";") semi++;
					for (let m = k + 2; m < semi; m++) {
						if (tokens[m].type === "ident" && tokens[m].value === "legacy_editor") {
							legacyMapVars.add(varName);
							break;
						}
					}
				}
				// `if let Some(<var>) = <legacyVar>.as_object_mut()`
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "Some" &&
					tokens[k + 1]?.value === "(" &&
					tokens[k + 2]?.type === "ident" &&
					tokens[k + 3]?.value === ")" &&
					tokens[k + 4]?.value === "="
				) {
					const mapVar = tokens[k + 2].value;
					let brace = k + 5;
					while (brace < fnClose && tokens[brace].value !== "{") brace++;
					let fromLegacy = false;
					let hasAsObjMut = false;
					for (let m = k + 5; m < brace; m++) {
						if (
							tokens[m].type === "ident" &&
							(tokens[m].value === "legacy_editor" || legacyMapVars.has(tokens[m].value))
						) {
							fromLegacy = true;
						}
						if (tokens[m].type === "ident" && tokens[m].value === "as_object_mut") {
							hasAsObjMut = true;
						}
					}
					if (fromLegacy && hasAsObjMut) legacyMapVars.add(mapVar);
				}
			}

			if (legacyMapVars.size === 0) continue;

			for (let k = p + 1; k + 4 < fnClose; k++) {
				if (testMask[k]) continue;
				if (
					tokens[k].type === "ident" &&
					legacyMapVars.has(tokens[k].value) &&
					tokens[k + 1]?.value === "." &&
					tokens[k + 2]?.value === "insert" &&
					tokens[k + 3]?.value === "("
				) {
					const callClose = matchPair[k + 3];
					if (callClose === -1) continue;
					const args = splitTopLevelArgs(tokens, matchPair, k + 3, callClose);
					if (args.length >= 2 && tokens[args[0][0]]?.type === "string") {
						onWriteKey(tokens[args[0][0]].value, tokens[args[0][0]].line);
					}
				}
			}
		}
	}
}

function checkRustDocumentEnums(tokens, testMask, schema, report) {
	// Catch stringly-typed JSON writes to `"textAnimation"` or `"blurData"` `"type"`
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (testMask[i]) continue;
		if (
			tokens[i].type === "string" &&
			tokens[i].value === "textAnimation" &&
			tokens[i + 1]?.value === ":" &&
			tokens[i + 2]?.type === "string"
		) {
			if (!schema.textAnimations.has(tokens[i + 2].value)) {
				report(
					tokens[i + 2].line,
					`Invalid \`textAnimation\` value \`"${tokens[i + 2].value}"\` (Core serde accepts: ${[...schema.textAnimations].join(", ")}).`,
				);
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Rule 6: pixel-parity-tests-present
// ---------------------------------------------------------------------------

function checkPixelParityTests(root, platform, scannedSet, findings) {
	const rule = "pixel-parity-tests-present";

	const report = (plat, file, message) => {
		findings.push({ rule, platform: plat, severity: "error", file, line: 1, message });
	};

	// --- macOS ---
	if (platform === "all" || platform === "macos") {
		const testFiles = [
			...walkFiles(join(root, MACOS_APP_TESTS_DIR), ".swift"),
			...walkFiles(join(root, MACOS_BRIDGE_TESTS_DIR), ".swift"),
		];
		let foundMacParity = false;
		for (const full of testFiles) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (!src.includes("func test")) continue;
			const fileNameMatches = PIXEL_PARITY_NAME_RE.test(rel);
			if (!fileNameMatches && !PIXEL_PARITY_NAME_RE.test(src)) continue;
			const { tokens, matchPair } = getParsedSwift(full);

			for (let i = 0; i + 1 < tokens.length; i++) {
				if (
					tokens[i].type === "ident" &&
					tokens[i].value === "func" &&
					tokens[i + 1].type === "ident" &&
					tokens[i + 1].value.startsWith("test")
				) {
					const fnName = tokens[i + 1].value;
					let brace = i + 2;
					while (brace < tokens.length && tokens[brace].value !== "{") brace++;
					const close = matchPair[brace];
					if (close === -1) continue;

					let refsBridge = false;
					let hasAssert = false;
					for (let k = brace + 1; k < close; k++) {
						if (tokens[k].type !== "ident") continue;
						const v = tokens[k].value;
						if (
							v.startsWith("os_mac_preview_") ||
							v.includes("CompositorPreview") ||
							v.includes("MacPreview")
						) {
							refsBridge = true;
						}
						if (v.startsWith("XCTAssert")) hasAssert = true;
					}
					if ((fileNameMatches || PIXEL_PARITY_NAME_RE.test(fnName)) && refsBridge && hasAssert) {
						foundMacParity = true;
						break;
					}
				}
			}
			if (foundMacParity) break;
		}
		if (!foundMacParity) {
			report(
				"macos",
				MACOS_APP_TESTS_DIR,
				"Missing registered macOS `Preview == Export` pixel-parity XCTest exercising `os_mac_preview_*` against `compositor_macos::Compositor` export.",
			);
		}
	}

	// --- Linux ---
	if (platform === "all" || platform === "linux") {
		const testFiles = [
			...walkFiles(join(root, LINUX_TESTS_DIR), ".rs"),
			...walkFiles(join(root, LINUX_SRC_DIR), ".rs"),
		];
		let foundLinuxParity = false;
		for (const full of testFiles) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (
				!src.includes("test") ||
				(!PIXEL_PARITY_NAME_RE.test(rel) && !PIXEL_PARITY_NAME_RE.test(src))
			) {
				continue;
			}
			if (
				hasRegisteredRustPixelParityTest(rel, full, [
					"compositor_bridge",
					"Compositor",
					"compose_frame",
				])
			) {
				foundLinuxParity = true;
				break;
			}
		}
		if (!foundLinuxParity) {
			report(
				"linux",
				LINUX_TESTS_DIR,
				"Missing registered non-ignored Linux `Preview == Export` pixel-parity `#[test]` exercising `compositor_bridge` / `Compositor::compose_frame`.",
			);
		}
	}

	// --- Windows ---
	if (platform === "all" || platform === "windows") {
		const testFiles = [
			...walkFiles(join(root, WINDOWS_TESTS_DIR), ".rs"),
			...walkFiles(join(root, WINDOWS_SRC_DIR), ".rs"),
		];
		let foundWinParity = false;
		for (const full of testFiles) {
			const rel = toPosix(relative(root, full));
			scannedSet.add(rel);
			const src = readCached(full);
			if (
				!src.includes("test") ||
				(!PIXEL_PARITY_NAME_RE.test(rel) && !PIXEL_PARITY_NAME_RE.test(src))
			) {
				continue;
			}
			if (
				hasRegisteredRustPixelParityTest(rel, full, [
					"Compositor",
					"compose_frame",
					"compositor_bridge",
				])
			) {
				foundWinParity = true;
				break;
			}
		}
		if (!foundWinParity) {
			report(
				"windows",
				WINDOWS_BRIDGE_REL,
				"Missing registered non-ignored Windows `Preview == Export` pixel-parity `#[test]` exercising `compositor_bridge` / `Compositor::compose_frame`.",
			);
		}
	}
}

function hasRegisteredRustPixelParityTest(relPath, fullPath, requiredHints) {
	const { tokens, matchPair } = getParsedRust(fullPath);
	const fileMatches = PIXEL_PARITY_NAME_RE.test(relPath);

	for (let i = 0; i + 3 < tokens.length; i++) {
		if (tokens[i].value !== "#" || tokens[i + 1].value !== "[") continue;
		const attrClose = matchPair[i + 1];
		if (attrClose === -1) continue;

		// Check whether this attribute is `#[test]` (or `#[tokio::test]`)
		let isTestAttr = false;
		for (let a = i + 2; a < attrClose; a++) {
			if (tokens[a].type === "ident" && tokens[a].value === "test") {
				isTestAttr = true;
				break;
			}
		}
		if (!isTestAttr) continue;

		// Walk stacked attributes after `#[test]` and reject `#[ignore]`
		let p = attrClose + 1;
		let isIgnored = false;
		// Also check attribute immediately before `#[test]`
		for (let b = Math.max(0, i - 6); b < i; b++) {
			if (tokens[b].type === "ident" && tokens[b].value === "ignore") isIgnored = true;
		}
		while (p + 1 < tokens.length && tokens[p].value === "#" && tokens[p + 1].value === "[") {
			const nextClose = matchPair[p + 1];
			if (nextClose === -1) break;
			for (let a = p + 2; a < nextClose; a++) {
				if (tokens[a].type === "ident" && tokens[a].value === "ignore") isIgnored = true;
			}
			p = nextClose + 1;
		}
		if (isIgnored) continue;

		// Find `fn <name>`
		while (p < tokens.length && tokens[p].value !== "fn" && tokens[p].value !== ";") p++;
		if (p + 1 >= tokens.length || tokens[p].value !== "fn") continue;
		const fnName = tokens[p + 1].value;
		if (!fileMatches && !PIXEL_PARITY_NAME_RE.test(fnName)) continue;

		let brace = p + 2;
		while (brace < tokens.length && tokens[brace].value !== "{") brace++;
		const bodyClose = matchPair[brace];
		if (bodyClose === -1) continue;

		let hasCompositorHint = false;
		let hasAssert = false;
		for (let k = brace + 1; k < bodyClose; k++) {
			if (tokens[k].type !== "ident") continue;
			if (requiredHints.includes(tokens[k].value)) hasCompositorHint = true;
			if (
				tokens[k].value === "assert" ||
				tokens[k].value === "assert_eq" ||
				tokens[k].value === "assert_ne"
			) {
				hasAssert = true;
			}
		}
		if (hasCompositorHint && hasAssert) return true;
	}
	return false;
}

// ---------------------------------------------------------------------------
// Audit Rule 7: direct-ui-doc-mutation (report-only unless --check-audit)
// ---------------------------------------------------------------------------

const MUTATED_DOC_FIELDS_RUST = new Set([
	"zoom_ranges",
	"annotations",
	"layout_regions",
	"speed_ranges",
	"trim_ranges",
]);

const MUTATING_METHODS_RUST = new Set([
	"push",
	"pop",
	"insert",
	"remove",
	"swap_remove",
	"retain",
	"clear",
	"truncate",
	"drain",
	"append",
	"extend",
	"sort",
	"sort_by",
	"sort_by_key",
]);

const MUTATED_DOC_FIELDS_SWIFT = new Set([
	"zoomRanges",
	"annotations",
	"layoutRegions",
	"speedRanges",
	"trimRanges",
]);

const MUTATING_METHODS_SWIFT = new Set([
	"append",
	"insert",
	"remove",
	"removeAll",
	"removeFirst",
	"removeLast",
	"sort",
	"replaceSubrange",
]);

function isTestOnlyPath(rel) {
	return (
		/(?:^|\/)tests\.rs$/.test(rel) ||
		/_tests?\.rs$/.test(rel) ||
		/\/tests\//.test(rel) ||
		/Tests\.swift$/.test(rel)
	);
}

function checkDirectUiDocMutations(root, platform, scannedSet, auditFindings) {
	const rule = "direct-ui-doc-mutation";
	const targets = [];

	if (platform === "all" || platform === "windows") {
		for (const full of walkFiles(join(root, WINDOWS_SRC_DIR), ".rs")) {
			const rel = toPosix(relative(root, full));
			if (isTestOnlyPath(rel)) continue;
			targets.push({ plat: "windows", lang: "rust", full, rel });
		}
	}
	if (platform === "all" || platform === "linux") {
		for (const full of walkFiles(join(root, LINUX_SRC_DIR, "widgets"), ".rs")) {
			const rel = toPosix(relative(root, full));
			if (isTestOnlyPath(rel)) continue;
			targets.push({ plat: "linux", lang: "rust", full, rel });
		}
	}
	if (platform === "all" || platform === "macos") {
		for (const full of walkFiles(join(root, MACOS_APP_SOURCES_DIR), ".swift")) {
			const rel = toPosix(relative(root, full));
			if (isTestOnlyPath(rel)) continue;
			targets.push({ plat: "macos", lang: "swift", full, rel });
		}
	}

	for (const t of targets) {
		scannedSet.add(t.rel);
		if (t.lang === "rust") {
			const { tokens, matchPair, testMask, lineIdx } = getParsedRust(t.full);
			for (let i = 0; i + 3 < tokens.length; i++) {
				if (testMask[i]) continue;
				if (
					tokens[i].type === "punct" &&
					tokens[i].value === "." &&
					tokens[i + 1].type === "ident" &&
					MUTATED_DOC_FIELDS_RUST.has(tokens[i + 1].value)
				) {
					const field = tokens[i + 1].value;
					const line = tokens[i + 1].line;
					if (lineIdx.isIgnored(line, rule)) continue;

					// Pattern A: `.<field>.<mutatingMethod>(...)`
					if (
						tokens[i + 2].type === "punct" &&
						tokens[i + 2].value === "." &&
						tokens[i + 3].type === "ident" &&
						MUTATING_METHODS_RUST.has(tokens[i + 3].value) &&
						tokens[i + 4]?.value === "("
					) {
						auditFindings.push({
							rule,
							platform: t.plat,
							severity: "info",
							file: t.rel,
							line,
							message: `Direct UI-layer mutation \`.${field}.${tokens[i + 3].value}(...)\` bypasses \`openscreen-core\` commands/pills helpers.`,
						});
						continue;
					}

					// Pattern B: `.<field>[idx] = ...` or `.<field>[idx].sub = ...`
					if (tokens[i + 2].type === "punct" && tokens[i + 2].value === "[") {
						const closeIdx = matchPair[i + 2];
						if (closeIdx !== -1) {
							let p = closeIdx + 1;
							while (
								p + 1 < tokens.length &&
								tokens[p].value === "." &&
								tokens[p + 1].type === "ident"
							) {
								p += 2;
							}
							if (
								tokens[p]?.type === "punct" &&
								tokens[p].value === "=" &&
								tokens[p + 1]?.value !== "="
							) {
								auditFindings.push({
									rule,
									platform: t.plat,
									severity: "info",
									file: t.rel,
									line,
									message: `Direct UI-layer indexed write \`.${field}[...] = ...\` bypasses \`openscreen-core\` commands/pills helpers.`,
								});
							}
						}
					}
				}
			}
		} else {
			const { tokens, matchPair, lineIdx } = getParsedSwift(t.full);
			for (let i = 0; i + 3 < tokens.length; i++) {
				if (
					tokens[i].type === "punct" &&
					tokens[i].value === "." &&
					tokens[i + 1].type === "ident" &&
					MUTATED_DOC_FIELDS_SWIFT.has(tokens[i + 1].value)
				) {
					const field = tokens[i + 1].value;
					const line = tokens[i + 1].line;
					if (lineIdx.isIgnored(line, rule)) continue;

					// Pattern A: `.<field>.<mutatingMethod>(...)`
					if (
						tokens[i + 2].type === "punct" &&
						tokens[i + 2].value === "." &&
						tokens[i + 3].type === "ident" &&
						MUTATING_METHODS_SWIFT.has(tokens[i + 3].value) &&
						(tokens[i + 4]?.value === "(" || tokens[i + 4]?.value === "{")
					) {
						auditFindings.push({
							rule,
							platform: t.plat,
							severity: "info",
							file: t.rel,
							line,
							message: `Direct Swift UI-layer mutation \`.${field}.${tokens[i + 3].value}(...)\` bypasses \`openscreen-core\` command helpers.`,
						});
						continue;
					}

					// Pattern B: `.<field>[idx] = ...` or `.<field>[idx].sub = ...`
					if (tokens[i + 2].type === "punct" && tokens[i + 2].value === "[") {
						const closeIdx = matchPair[i + 2];
						if (closeIdx !== -1) {
							let p = closeIdx + 1;
							while (
								p + 1 < tokens.length &&
								tokens[p].value === "." &&
								tokens[p + 1].type === "ident"
							) {
								p += 2;
							}
							if (
								tokens[p]?.type === "punct" &&
								tokens[p].value === "=" &&
								tokens[p + 1]?.value !== "="
							) {
								auditFindings.push({
									rule,
									platform: t.plat,
									severity: "info",
									file: t.rel,
									line,
									message: `Direct Swift UI-layer indexed write \`.${field}[...] = ...\` bypasses \`openscreen-core\` command helpers.`,
								});
							}
						}
					}
				}
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Audit Rule 8: orphaned-file (report-only unless --check-audit)
// ---------------------------------------------------------------------------

function resolveRustCrateRoots(root, crateDir) {
	const roots = [];
	const srcDir = join(root, crateDir, "src");
	for (const entry of ["lib.rs", "main.rs"]) {
		const candidate = join(srcDir, entry);
		if (existsSync(candidate)) roots.push(candidate);
	}
	const cargoPath = join(root, crateDir, "Cargo.toml");
	if (existsSync(cargoPath)) {
		const cargo = readCached(cargoPath);
		for (const m of cargo.matchAll(/^\s*path\s*=\s*"([^"]+\.rs)"/gm)) {
			const candidate = resolve(join(root, crateDir), m[1]);
			if (existsSync(candidate) && !roots.includes(candidate)) roots.push(candidate);
		}
	}
	return roots;
}

function collectReachableRustFiles(root, crateDir) {
	const srcDir = join(root, crateDir, "src");
	if (!existsSync(srcDir)) return { all: [], orphans: [] };
	const all = walkFiles(srcDir, ".rs");
	const visited = new Set();
	const queue = resolveRustCrateRoots(root, crateDir);

	while (queue.length > 0) {
		const current = resolve(queue.shift());
		if (visited.has(current) || !existsSync(current)) continue;
		visited.add(current);

		const src = readCached(current);
		const isModRs =
			current.endsWith(`${join("", "mod.rs")}`) ||
			current.endsWith("lib.rs") ||
			current.endsWith("main.rs");
		const curDir = resolve(current, "..");
		const stem = relative(curDir, current).replace(/\.rs$/, "");
		const childDir = isModRs ? curDir : join(curDir, stem);

		// Parse `#[path = "..."] mod foo;` and plain `[pub[(...)]] mod foo;` (skip inline `{ ... }`)
		const modRe =
			/(?:#\[\s*path\s*=\s*"([^"]+)"\s*\]\s*(?:#\[[^\]]*\]\s*)*)?\b(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*([;{])/g;
		for (const m of src.matchAll(modRe)) {
			if (m[3] === "{") continue;
			const explicitPath = m[1];
			const modName = m[2];
			const candidates = [];
			if (explicitPath) {
				candidates.push(resolve(curDir, explicitPath));
				candidates.push(resolve(childDir, explicitPath));
			} else {
				candidates.push(join(childDir, `${modName}.rs`));
				candidates.push(join(childDir, modName, "mod.rs"));
				// Also allow sibling lookup for submodules
				if (!isModRs) {
					candidates.push(join(curDir, `${modName}.rs`));
					candidates.push(join(curDir, modName, "mod.rs"));
				}
			}
			for (const c of candidates) {
				if (existsSync(c) && !visited.has(resolve(c))) {
					queue.push(resolve(c));
					break;
				}
			}
		}
	}

	const orphans = all.filter((f) => !visited.has(resolve(f)));
	return { all, orphans };
}

function checkOrphanedFiles(root, platform, scannedSet, auditFindings) {
	const rule = "orphaned-file";
	const rustCrates = [];
	if (platform === "all" || platform === "core") {
		rustCrates.push(
			{ plat: "core", dir: "crates/openscreen-core" },
			{ plat: "core", dir: "crates/openscreen-app" },
		);
	}
	if (platform === "all" || platform === "windows") {
		rustCrates.push({ plat: "windows", dir: "crates/openscreen-win" });
	}
	if (platform === "all" || platform === "linux") {
		rustCrates.push({ plat: "linux", dir: "native/linux/openscreen-linux" });
	}

	for (const crate of rustCrates) {
		const { all, orphans } = collectReachableRustFiles(root, crate.dir);
		for (const f of all) scannedSet.add(toPosix(relative(root, f)));
		for (const orphan of orphans) {
			const rel = toPosix(relative(root, orphan));
			auditFindings.push({
				rule,
				platform: crate.plat,
				severity: "info",
				file: rel,
				line: 1,
				message: `Orphaned Rust file: not reachable via \`mod\` / \`#[path]\` / \`Cargo.toml\` from crate entry points.`,
			});
		}
	}

	if (platform === "all" || platform === "macos") {
		const swiftDirs = [MACOS_APP_SOURCES_DIR, MACOS_BRIDGE_SWIFT_DIR];
		const macEntryDir = "native/macos/OpenScreenApp/Sources/OpenScreenApp";
		const allSwift = [
			...swiftDirs.flatMap((d) => walkFiles(join(root, d), ".swift")),
			...walkFiles(join(root, macEntryDir), ".swift"),
			...walkFiles(join(root, MACOS_APP_TESTS_DIR), ".swift"),
			...walkFiles(join(root, MACOS_BRIDGE_TESTS_DIR), ".swift"),
		];
		const contentsByFile = new Map();
		for (const f of allSwift) {
			contentsByFile.set(f, stripCComments(readCached(f)));
		}

		for (const dir of swiftDirs) {
			for (const f of walkFiles(join(root, dir), ".swift")) {
				const rel = toPosix(relative(root, f));
				scannedSet.add(rel);
				const src = contentsByFile.get(f);
				if (/@main\b|NSApplicationMain/.test(src)) continue;

				const declNames = [];
				// Match top-level types even when preceded by stacked attributes (`@MainActor`, `@objc`, etc.)
				// or access/final modifiers in any order (`public final class Foo`, `public actor Bar`).
				for (const m of src.matchAll(
					/^(?:(?:@[A-Za-z_][A-Za-z0-9_]*(?:\([^)]*\))?|\b(?:public|internal|open|fileprivate|private|final|nonisolated|indirect)\b)\s+)*(?:struct|class|enum|protocol|actor|typealias)\s+([A-Za-z_][A-Za-z0-9_]*)\b/gm,
				)) {
					declNames.push(m[1]);
				}
				// Files with only extensions/free functions: skip if no top-level types
				if (declNames.length === 0) continue;

				let referencedElsewhere = false;
				for (const name of declNames) {
					const re = new RegExp(`\\b${name}\\b`);
					for (const [otherPath, otherSrc] of contentsByFile.entries()) {
						if (otherPath === f) continue;
						if (re.test(otherSrc)) {
							referencedElsewhere = true;
							break;
						}
					}
					if (referencedElsewhere) break;
				}
				if (!referencedElsewhere) {
					auditFindings.push({
						rule,
						platform: "macos",
						severity: "info",
						file: rel,
						line: 1,
						message: `Potentially orphaned Swift file: none of top-level type(s) [${declNames.slice(0, 5).join(", ")}] are referenced in any other Swift file.`,
					});
				}
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Runner & CLI
// ---------------------------------------------------------------------------

function parseArgs(argv) {
	const opts = {
		json: false,
		strict: false,
		report: false,
		checkAudit: false,
		platform: "all",
		root: DEFAULT_ROOT,
		help: false,
	};
	for (const arg of argv) {
		if (arg === "--json") opts.json = true;
		else if (arg === "--strict") opts.strict = true;
		else if (arg === "--report") opts.report = true;
		else if (arg === "--check-audit") opts.checkAudit = true;
		else if (arg === "--help" || arg === "-h") opts.help = true;
		else if (arg.startsWith("--platform=")) opts.platform = arg.slice("--platform=".length);
		else if (arg.startsWith("--root=")) opts.root = resolve(arg.slice("--root=".length));
		else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	if (!["all", "core", "macos", "windows", "linux"].includes(opts.platform)) {
		console.error(
			`Invalid --platform value: ${opts.platform} (expected all|core|macos|windows|linux)`,
		);
		process.exit(2);
	}
	return opts;
}

function main() {
	const opts = parseArgs(process.argv.slice(2));
	if (opts.help) {
		console.log(
			[
				"Usage: node scripts/verify-ssot-architecture.mjs [options]",
				"",
				"Options:",
				"  --json                                   Emit machine-readable JSON report",
				"  --strict                                 Fail on warnings as well as errors",
				"  --report                                 Print full findings including audit checks; always exit 0",
				"  --check-audit                            Promote audit rules (direct-ui-doc-mutation, orphaned-file) to warnings",
				"  --platform=all|core|macos|windows|linux  Limit scan to one slice (default: all)",
				"  --root=<path>                            Override repository root directory",
			].join("\n"),
		);
		process.exit(0);
	}

	const t0 = performance.now();
	const findings = [];
	const auditFindings = [];
	const scannedSet = new Set();

	if (opts.platform === "all" || opts.platform === "core") {
		checkCoreInvariants(opts.root, scannedSet, findings);
	}

	if (opts.platform === "all" || opts.platform === "macos") {
		checkMacOsInvariants(opts.root, scannedSet, findings);
	}

	if (opts.platform === "all" || opts.platform === "linux") {
		checkLinuxInvariants(opts.root, scannedSet, findings);
	}

	if (opts.platform === "all" || opts.platform === "windows") {
		checkWindowsInvariants(opts.root, scannedSet, findings);
	}

	if (opts.platform !== "core") {
		const schema = loadCoreSchema(opts.root, scannedSet, (missingRel) => {
			findings.push({
				rule: "ui-schema-read-coverage",
				platform: "core",
				severity: "error",
				file: missingRel,
				line: 1,
				message: `Core schema source missing: ${missingRel}`,
			});
		});
		checkUiSchemaReadCoverage(opts.root, opts.platform, schema, scannedSet, findings);
		checkPixelParityTests(opts.root, opts.platform, scannedSet, findings);
	}

	// Non-breaking audit checks (report-only by default so existing CI `--strict` stays green).
	checkDirectUiDocMutations(opts.root, opts.platform, scannedSet, auditFindings);
	checkOrphanedFiles(opts.root, opts.platform, scannedSet, auditFindings);

	if (opts.checkAudit) {
		for (const af of auditFindings) {
			findings.push({ ...af, severity: "warning" });
		}
	}

	const filesScanned = scannedSet.size;

	const sortFn = (a, b) =>
		a.platform.localeCompare(b.platform) ||
		a.file.localeCompare(b.file) ||
		a.line - b.line ||
		a.rule.localeCompare(b.rule);
	findings.sort(sortFn);
	auditFindings.sort(sortFn);

	const errors = findings.filter((f) => f.severity === "error");
	const warnings = findings.filter((f) => f.severity === "warning");
	const byRule = {};
	for (const f of findings) {
		byRule[f.rule] = (byRule[f.rule] ?? 0) + 1;
	}
	const auditByRule = {};
	const auditByPlatform = { core: 0, windows: 0, linux: 0, macos: 0 };
	for (const af of auditFindings) {
		auditByRule[af.rule] = (auditByRule[af.rule] ?? 0) + 1;
		auditByPlatform[af.platform] = (auditByPlatform[af.platform] ?? 0) + 1;
	}
	const durationMs = Math.round(performance.now() - t0);
	const ok = opts.report || (errors.length === 0 && (!opts.strict || warnings.length === 0));

	if (opts.json) {
		console.log(
			JSON.stringify(
				{
					ok,
					summary: {
						filesScanned,
						errors: errors.length,
						warnings: warnings.length,
						byRule,
						durationMs,
					},
					auditSummary: {
						total: auditFindings.length,
						byRule: auditByRule,
						byPlatform: auditByPlatform,
						enforced: opts.checkAudit,
					},
					violations: errors,
					warnings,
					auditFindings,
				},
				null,
				2,
			),
		);
	} else {
		for (const f of findings) {
			const tag = f.severity === "error" ? "ERROR" : "WARN ";
			console.log(`${tag} [${f.rule}] ${f.file}:${f.line} — ${f.message}`);
		}
		if (opts.report && !opts.checkAudit) {
			for (const af of auditFindings) {
				console.log(`AUDIT [${af.rule}] ${af.file}:${af.line} — ${af.message}`);
			}
		}
		if (findings.length > 0 || (opts.report && auditFindings.length > 0)) console.log("");
		const ruleSummary = Object.entries(byRule)
			.sort(([a], [b]) => a.localeCompare(b))
			.map(([k, v]) => `${k}=${v}`)
			.join(", ");
		const auditSummary = Object.entries(auditByRule)
			.sort(([a], [b]) => a.localeCompare(b))
			.map(([k, v]) => `${k}=${v}`)
			.join(", ");
		console.log(
			`verify-ssot-architecture: scanned ${filesScanned} files in ${durationMs}ms — ${errors.length} error(s), ${warnings.length} warning(s)${ruleSummary ? ` (${ruleSummary})` : ""}${!opts.checkAudit && auditSummary ? ` | audit: ${auditSummary}` : ""}`,
		);
	}

	process.exit(ok ? 0 : 1);
}

main();
