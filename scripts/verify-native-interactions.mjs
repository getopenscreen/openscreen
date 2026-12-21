#!/usr/bin/env node
// Static interaction anti-regression linter for native macOS (SwiftUI/AppKit),
// Linux (GTK4/Rust), and Windows (Win32/Direct2D/Rust) UI code.
// Zero external dependencies; Node 22+ ESM.
//
// Usage:
//   node scripts/verify-native-interactions.mjs
//   node scripts/verify-native-interactions.mjs --json
//   node scripts/verify-native-interactions.mjs --strict
//   node scripts/verify-native-interactions.mjs --platform=macos|linux|windows|all
//   node scripts/verify-native-interactions.mjs --root=/path/to/repo

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import process from "node:process";

const DEFAULT_ROOT = resolve(import.meta.dirname, "..");

const MACOS_REL_DIR = "native/macos/OpenScreenApp/Sources/OpenScreenAppKit";
const LINUX_REL_DIR = "native/linux/openscreen-linux/src";
const WINDOWS_REL_DIR = "crates/openscreen-win/src";

const SWIFT_RAW_BUTTON_STYLE_ALLOWLIST = new Set([
	`${MACOS_REL_DIR}/Theme/CursorStyle.swift`,
	`${MACOS_REL_DIR}/HUD/FloatingHUDController.swift`,
]);

const SWIFT_NSCURSOR_PUSH_ALLOWLIST = new Set([
	`${MACOS_REL_DIR}/Theme/CursorStyle.swift`,
	`${MACOS_REL_DIR}/HUD/FloatingHUDController.swift`,
	`${MACOS_REL_DIR}/Editor/NarrationCanvas.swift`,
]);

// Balanced AppKit drag NSView subclasses outside the dedicated cursor helper files
// (pairs `NSCursor.closedHand.push()` with `mouseUp` + `viewWillMove(toWindow: nil)` pop).
const SWIFT_NSCURSOR_PUSH_CLASS_ALLOWLIST = new Map([
	[`${MACOS_REL_DIR}/HUD/SourceSelectorAndOverlays.swift`, new Set(["CameraBubbleDragNSView"])],
]);

const SWIFT_GESTURE_MODIFIERS = new Set([
	"gesture",
	"onTapGesture",
	"highPriorityGesture",
	"simultaneousGesture",
]);

const SWIFT_POSITION_MODIFIERS = new Set(["offset", "position"]);

const SWIFT_DEAD_ACTION_SYMBOLS = new Set([
	"questionmark.circle",
	"questionmark.circle.fill",
	"pencil",
	"trash",
	"trash.fill",
]);

const SWIFT_INTERACTIVE_CONTAINERS = new Set(["Button", "Menu", "Link", "Toggle", "Picker"]);

const SWIFT_RAW_BUTTON_STYLES = new Map([
	[".plain", ".osPlain"],
	[".bordered", ".osBordered"],
	[".borderedProminent", ".osBorderedProminent"],
	[".borderless", ".osBorderless"],
	["PlainButtonStyle()", ".osPlain"],
	["BorderedButtonStyle()", ".osBordered"],
	["BorderedProminentButtonStyle()", ".osBorderedProminent"],
	["BorderlessButtonStyle()", ".osBorderless"],
]);

const SWIFT_DECL_KEYWORDS = new Set([
	"struct",
	"class",
	"enum",
	"protocol",
	"typealias",
	"func",
	"var",
	"let",
	"case",
	"extension",
	"actor",
]);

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
				const text = lines[idx];
				const m = text.match(/verify-native-interactions-ignore:\s*([a-z0-9,-]+)/i);
				if (!m) return false;
				const rules = m[1].split(",").map((s) => s.trim());
				return rules.includes(ruleId);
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

			// Escape sequence or string interpolation \(...) / \#(...)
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
								// Nested string inside interpolation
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

		// Whitespace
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

		// Raw string #"..."# or #"""..."""#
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

		// String literal
		if (ch === '"') {
			skipSwiftString(0);
			continue;
		}

		// Backtick-escaped identifier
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

		// Identifier / keyword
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

		// Number literal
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

		// Multi-char operators relevant to parsing
		const startLine = line;
		const start = i;
		if (ch === "-" && source[i + 1] === ">") {
			advance(2);
			tokens.push({ type: "punct", value: "->", line: startLine, start, end: i });
			continue;
		}
		if (ch === "=" && source[i + 1] === "=") {
			advance(2);
			tokens.push({ type: "punct", value: "==", line: startLine, start, end: i });
			continue;
		}
		if (ch === "!" && source[i + 1] === "=") {
			advance(2);
			tokens.push({ type: "punct", value: "!=", line: startLine, start, end: i });
			continue;
		}

		advance();
		tokens.push({ type: "punct", value: ch, line: startLine, start, end: i });
	}

	const { matchPair, parentOpen } = buildBracketMaps(tokens);
	return { tokens, matchPair, parentOpen };
}

// ---------------------------------------------------------------------------
// Rust Tokenizer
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

		// Raw string r"..." / r#"..."# / br#"..."# / c"..."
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

		// Char literal vs lifetime ('a vs 'x' / '\n' / '\x7f' / '\u{...}')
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
			// Lifetime like 'static or 'a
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

// ---------------------------------------------------------------------------
// Swift Helpers
// ---------------------------------------------------------------------------

/**
 * Given the index of `.` starting a Swift modifier (`.name(...) { ... }`),
 * advances past this single modifier and returns `{ name, nameIdx, nextIdx }`,
 * or `null` if `idx` is not `.ident`.
 */
function parseSwiftModifier(tokens, matchPair, idx) {
	if (idx < 0 || idx + 1 >= tokens.length) return null;
	if (tokens[idx].type !== "punct" || tokens[idx].value !== ".") return null;
	if (tokens[idx + 1].type !== "ident") return null;

	const nameIdx = idx + 1;
	const name = tokens[nameIdx].value;
	let p = nameIdx + 1;
	let hasCallOrClosure = false;

	if (p < tokens.length && tokens[p].type === "punct" && tokens[p].value === "(") {
		const close = matchPair[p];
		if (close === -1) return null;
		hasCallOrClosure = true;
		p = close + 1;
	}

	// Trailing closure(s): `{ ... }` and/or `label: { ... }`
	while (p < tokens.length) {
		if (tokens[p].type === "punct" && tokens[p].value === "{") {
			const close = matchPair[p];
			if (close === -1) break;
			hasCallOrClosure = true;
			p = close + 1;
		} else if (
			tokens[p].type === "ident" &&
			p + 2 < tokens.length &&
			tokens[p + 1].type === "punct" &&
			tokens[p + 1].value === ":" &&
			tokens[p + 2].type === "punct" &&
			tokens[p + 2].value === "{"
		) {
			const close = matchPair[p + 2];
			if (close === -1) break;
			hasCallOrClosure = true;
			p = close + 1;
		} else {
			break;
		}
	}

	return { name, nameIdx, dotIdx: idx, nextIdx: p, hasCallOrClosure };
}

/**
 * Collects all chained modifiers starting at `startIdx` (the first `.` after a view).
 */
function collectSwiftModifierChain(tokens, matchPair, startIdx) {
	const chain = [];
	let p = startIdx;
	while (p < tokens.length && tokens[p].type === "punct" && tokens[p].value === ".") {
		const mod = parseSwiftModifier(tokens, matchPair, p);
		if (!mod) break;
		chain.push(mod);
		p = mod.nextIdx;
	}
	return chain;
}

/**
 * Given the opening `{` of a closure block, resolves the introducing call identifier
 * (e.g., `Button`, `Menu`, `HStack`, `.contextMenu`, `.overlay`, etc.) by walking back
 * past labeled trailing closures (`label: { ... }`), preceding `{ ... }`, and `(...)`.
 */
function resolveSwiftClosureOwner(tokens, matchPair, openBraceIdx) {
	let p = openBraceIdx - 1;
	let labelName = null;

	// If preceded by `label:`, remember the label and step back past earlier closures
	if (
		p >= 1 &&
		tokens[p].type === "punct" &&
		tokens[p].value === ":" &&
		tokens[p - 1].type === "ident"
	) {
		labelName = tokens[p - 1].value;
		p -= 2;
	}

	while (p >= 0) {
		const t = tokens[p];
		if (t.type === "punct" && (t.value === "}" || t.value === ")")) {
			const open = matchPair[p];
			if (open === -1) return { name: null, isMethod: false, labelName };
			p = open - 1;
			// Handle chained trailing closures like `Button { ... } label: { ... }`
			if (
				p >= 1 &&
				tokens[p].type === "punct" &&
				tokens[p].value === ":" &&
				tokens[p - 1].type === "ident"
			) {
				p -= 2;
			}
			continue;
		}
		if (t.type === "ident") {
			const isMethod = p > 0 && tokens[p - 1].type === "punct" && tokens[p - 1].value === ".";
			return { name: t.value, nameIdx: p, isMethod, labelName };
		}
		return { name: null, isMethod: false, labelName };
	}
	return { name: null, isMethod: false, labelName };
}

function isDeclarationBrace(tokens, openBraceIdx) {
	// Walk backward on the same statement to check if this `{` opens a func/var/struct/class/enum/extension
	let p = openBraceIdx - 1;
	let steps = 0;
	while (p >= 0 && steps < 40) {
		const t = tokens[p];
		if (t.type === "punct" && (t.value === ";" || t.value === "{" || t.value === "}")) {
			return false;
		}
		if (t.type === "ident" && SWIFT_DECL_KEYWORDS.has(t.value)) {
			// Distinguish `if let x = ... {` and `guard let ...` from `let` declarations
			if (t.value === "let" || t.value === "var") {
				const prev = p > 0 ? tokens[p - 1] : null;
				if (
					prev &&
					prev.type === "ident" &&
					(prev.value === "if" || prev.value === "guard" || prev.value === "case")
				) {
					return false;
				}
			}
			return true;
		}
		p--;
		steps++;
	}
	return false;
}

// ---------------------------------------------------------------------------
// macOS SwiftUI / AppKit Rules
// ---------------------------------------------------------------------------

function checkSwiftFile(relPath, source, findings) {
	const lineIdx = buildLineIndex(source);
	const { tokens, matchPair, parentOpen } = tokenizeSwift(source);

	const report = (rule, line, message, severity = "error") => {
		if (lineIdx.isIgnored(line, rule)) return;
		findings.push({ rule, platform: "macos", severity, file: relPath, line, message });
	};

	// Rule 1: swiftui-offset-before-gesture
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (
			tokens[i].type === "punct" &&
			tokens[i].value === "." &&
			tokens[i + 1].type === "ident" &&
			SWIFT_POSITION_MODIFIERS.has(tokens[i + 1].value) &&
			tokens[i + 2].type === "punct" &&
			tokens[i + 2].value === "("
		) {
			const posMod = parseSwiftModifier(tokens, matchPair, i);
			if (!posMod) continue;
			const rest = collectSwiftModifierChain(tokens, matchPair, posMod.nextIdx);
			const badGesture = rest.find(
				(m) => SWIFT_GESTURE_MODIFIERS.has(m.name) && m.hasCallOrClosure,
			);
			if (badGesture) {
				report(
					"swiftui-offset-before-gesture",
					tokens[i + 1].line,
					`\`.${posMod.name}(...)\` appears before \`.${badGesture.name}\` (line ${tokens[badGesture.nameIdx].line}) on the same view chain; apply gestures BEFORE positioning so hit-testing and drag coordinates do not drift or swallow sibling hits.`,
				);
			}
		}
	}

	// Rule 2: swiftui-dead-action-icon
	for (let i = 0; i + 5 < tokens.length; i++) {
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "Image" &&
			tokens[i + 1].type === "punct" &&
			tokens[i + 1].value === "(" &&
			tokens[i + 2].type === "ident" &&
			tokens[i + 2].value === "systemName" &&
			tokens[i + 3].type === "punct" &&
			tokens[i + 3].value === ":" &&
			tokens[i + 4].type === "string" &&
			SWIFT_DEAD_ACTION_SYMBOLS.has(tokens[i + 4].value)
		) {
			const closeParen = matchPair[i + 1];
			if (closeParen === -1) continue;
			const symbolName = tokens[i + 4].value;

			// 1. Own modifier chain has an interactive gesture?
			const ownChain = collectSwiftModifierChain(tokens, matchPair, closeParen + 1);
			if (ownChain.some((m) => SWIFT_GESTURE_MODIFIERS.has(m.name) && m.hasCallOrClosure)) {
				continue;
			}

			// 2. Walk up enclosing blocks to see if inside Button/Menu/Link/Toggle/Picker or gesture container
			let interactive = false;
			let cur = parentOpen[i];
			while (cur !== -1) {
				const openTok = tokens[cur];
				if (openTok.value === "{") {
					if (isDeclarationBrace(tokens, cur)) {
						break;
					}
					const owner = resolveSwiftClosureOwner(tokens, matchPair, cur);
					if (owner.name && !owner.isMethod && SWIFT_INTERACTIVE_CONTAINERS.has(owner.name)) {
						interactive = true;
						break;
					}
					const closeBrace = matchPair[cur];
					if (closeBrace !== -1) {
						const blockChain = collectSwiftModifierChain(tokens, matchPair, closeBrace + 1);
						if (blockChain.some((m) => SWIFT_GESTURE_MODIFIERS.has(m.name) && m.hasCallOrClosure)) {
							interactive = true;
							break;
						}
					}
				} else if (openTok.value === "(") {
					const prev = cur > 0 ? tokens[cur - 1] : null;
					if (prev && prev.type === "ident" && SWIFT_INTERACTIVE_CONTAINERS.has(prev.value)) {
						interactive = true;
						break;
					}
				}
				cur = parentOpen[cur];
			}

			if (!interactive) {
				report(
					"swiftui-dead-action-icon",
					tokens[i].line,
					`Static \`Image(systemName: "${symbolName}")\` is not inside a Button/Menu/Link or interactive gesture container.`,
				);
			}
		}
	}

	// Rule 3: swiftui-raw-button-style
	if (!SWIFT_RAW_BUTTON_STYLE_ALLOWLIST.has(relPath)) {
		for (let i = 0; i + 2 < tokens.length; i++) {
			if (
				tokens[i].type === "punct" &&
				tokens[i].value === "." &&
				tokens[i + 1].type === "ident" &&
				tokens[i + 1].value === "buttonStyle" &&
				tokens[i + 2].type === "punct" &&
				tokens[i + 2].value === "("
			) {
				const close = matchPair[i + 2];
				if (close === -1) continue;
				const argStr = tokens
					.slice(i + 3, close)
					.map((t) => t.value)
					.join("");
				const suggested = SWIFT_RAW_BUTTON_STYLES.get(argStr);
				if (suggested) {
					report(
						"swiftui-raw-button-style",
						tokens[i + 1].line,
						`Raw \`.buttonStyle(${argStr})\` bypasses app-wide pointing-hand cursor policy; use \`.buttonStyle(${suggested})\` instead.`,
					);
				}
			}
		}
	}

	// Rule 4: swiftui-icon-button-tooltip
	for (let i = 0; i < tokens.length; i++) {
		if (tokens[i].type !== "ident" || tokens[i].value !== "Button") continue;
		const prev = i > 0 ? tokens[i - 1] : null;
		if (
			prev &&
			((prev.type === "punct" &&
				(prev.value === "." || prev.value === ":" || prev.value === "->")) ||
				(prev.type === "ident" && SWIFT_DECL_KEYWORDS.has(prev.value)))
		) {
			continue;
		}

		// Skip Buttons inside Menu { ... } or .contextMenu { ... } (menu items do not take .help tooltips)
		let insideMenuItems = false;
		let cur = parentOpen[i];
		while (cur !== -1) {
			if (tokens[cur].value === "{") {
				if (isDeclarationBrace(tokens, cur)) break;
				const owner = resolveSwiftClosureOwner(tokens, matchPair, cur);
				if (
					(owner.isMethod && owner.name === "contextMenu") ||
					(!owner.isMethod && owner.name === "Menu" && owner.labelName !== "label")
				) {
					insideMenuItems = true;
					break;
				}
			}
			cur = parentOpen[cur];
		}
		if (insideMenuItems) continue;

		// Parse Button arguments & trailing closures to locate label range + end of Button expr
		let p = i + 1;
		let hasUnlabeledTextArg = false;
		let labelStart = -1;
		let labelEnd = -1;

		if (p < tokens.length && tokens[p].type === "punct" && tokens[p].value === "(") {
			const close = matchPair[p];
			if (close === -1) continue;
			// Inspect top-level arguments inside (...)
			const args = [];
			let argStart = p + 1;
			let depth = 0;
			for (let k = p + 1; k <= close; k++) {
				const tk = tokens[k];
				if (k === close || (depth === 0 && tk.type === "punct" && tk.value === ",")) {
					if (k > argStart) args.push([argStart, k]);
					argStart = k + 1;
				} else if (
					tk.type === "punct" &&
					(tk.value === "(" || tk.value === "{" || tk.value === "[")
				) {
					depth++;
				} else if (
					tk.type === "punct" &&
					(tk.value === ")" || tk.value === "}" || tk.value === "]")
				) {
					depth--;
				}
			}

			if (args.length > 0) {
				const [a0s, a0e] = args[0];
				const isLabeled =
					a0s + 1 < a0e &&
					tokens[a0s].type === "ident" &&
					tokens[a0s + 1].type === "punct" &&
					tokens[a0s + 1].value === ":";
				if (!isLabeled) {
					// e.g. Button("Save") { ... }, Button(title) { ... }, Button(configuration)
					hasUnlabeledTextArg = true;
				}
				for (const [as, ae] of args) {
					if (
						as + 1 < ae &&
						tokens[as].type === "ident" &&
						tokens[as].value === "label" &&
						tokens[as + 1].type === "punct" &&
						tokens[as + 1].value === ":"
					) {
						labelStart = as + 2;
						labelEnd = ae;
					}
				}
			}
			p = close + 1;
		}

		if (hasUnlabeledTextArg) continue;

		// Trailing closures:
		//   Button { action } label: { labelBody }
		//   Button(action: ...) { labelBody }
		//   Button(role: ..., action: ...) { labelBody }
		//   Button(role: .destructive) { action } label: { labelBody }
		if (p < tokens.length && tokens[p].type === "punct" && tokens[p].value === "{") {
			const c1End = matchPair[p];
			if (c1End === -1) continue;
			const afterC1 = c1End + 1;
			if (
				afterC1 + 2 < tokens.length &&
				tokens[afterC1].type === "ident" &&
				tokens[afterC1].value === "label" &&
				tokens[afterC1 + 1].type === "punct" &&
				tokens[afterC1 + 1].value === ":" &&
				tokens[afterC1 + 2].type === "punct" &&
				tokens[afterC1 + 2].value === "{"
			) {
				const c2End = matchPair[afterC1 + 2];
				if (c2End === -1) continue;
				labelStart = afterC1 + 3;
				labelEnd = c2End;
				p = c2End + 1;
			} else {
				if (labelStart === -1) {
					labelStart = p + 1;
					labelEnd = c1End;
				}
				p = afterC1;
			}
		}

		if (labelStart === -1 || labelEnd <= labelStart) continue;

		// Check if label is icon-only: contains Image(systemName: ...) and NO Text( or Label(
		let hasSystemImage = false;
		let hasTextOrLabel = false;
		for (let k = labelStart; k < labelEnd; k++) {
			const tk = tokens[k];
			if (tk.type !== "ident") continue;
			if (
				tk.value === "Image" &&
				k + 3 < labelEnd &&
				tokens[k + 1].value === "(" &&
				tokens[k + 2].type === "ident" &&
				tokens[k + 2].value === "systemName" &&
				tokens[k + 3].value === ":"
			) {
				hasSystemImage = true;
			}
			if (
				(tk.value === "Text" || tk.value === "Label") &&
				k + 1 < labelEnd &&
				tokens[k + 1].type === "punct" &&
				tokens[k + 1].value === "("
			) {
				hasTextOrLabel = true;
			}
		}

		if (!hasSystemImage || hasTextOrLabel) continue;

		// Check modifier chain on Button (and immediate wrapping Group/AnyView if any) for .help(...)
		const btnChain = collectSwiftModifierChain(tokens, matchPair, p);
		let hasHelp = btnChain.some((m) => m.name === "help" && m.hasCallOrClosure);

		if (!hasHelp) {
			// Also allow an immediately enclosing single-button wrapper (e.g., if/else or Group) that attaches .help(...)
			let anc = parentOpen[i];
			let hops = 0;
			while (anc !== -1 && hops < 2) {
				if (tokens[anc].value === "{") {
					if (isDeclarationBrace(tokens, anc)) break;
					const closeAnc = matchPair[anc];
					if (closeAnc !== -1) {
						const ancChain = collectSwiftModifierChain(tokens, matchPair, closeAnc + 1);
						if (ancChain.some((m) => m.name === "help" && m.hasCallOrClosure)) {
							hasHelp = true;
							break;
						}
					}
					hops++;
				}
				anc = parentOpen[anc];
			}
		}

		if (!hasHelp) {
			report(
				"swiftui-icon-button-tooltip",
				tokens[i].line,
				"Icon-only `Button` using `Image(systemName: ...)` with no visible `Text(...)` label is missing `.help(...)` tooltip.",
			);
		}
	}

	// Rule 5: swiftui-unbalanced-nscursor-push
	if (!SWIFT_NSCURSOR_PUSH_ALLOWLIST.has(relPath)) {
		const allowedClasses = SWIFT_NSCURSOR_PUSH_CLASS_ALLOWLIST.get(relPath);
		const isInsideAllowedClass = (tokIdx) => {
			if (!allowedClasses) return false;
			let cur = parentOpen[tokIdx];
			while (cur !== -1) {
				if (tokens[cur].value === "{") {
					let p = cur - 1;
					let steps = 0;
					while (p >= 0 && steps < 25) {
						const tk = tokens[p];
						if (tk.value === ";" || tk.value === "{" || tk.value === "}") break;
						if (
							tk.type === "ident" &&
							tk.value === "class" &&
							tokens[p + 1]?.type === "ident" &&
							allowedClasses.has(tokens[p + 1].value)
						) {
							return true;
						}
						p--;
						steps++;
					}
				}
				cur = parentOpen[cur];
			}
			return false;
		};

		for (let i = 0; i + 5 < tokens.length; i++) {
			if (
				tokens[i].type === "ident" &&
				tokens[i].value === "NSCursor" &&
				tokens[i + 1].type === "punct" &&
				tokens[i + 1].value === "." &&
				tokens[i + 2].type === "ident" &&
				tokens[i + 3].type === "punct" &&
				tokens[i + 3].value === "." &&
				tokens[i + 4].type === "ident" &&
				tokens[i + 4].value === "push" &&
				tokens[i + 5].type === "punct" &&
				tokens[i + 5].value === "("
			) {
				if (isInsideAllowedClass(i)) continue;
				report(
					"swiftui-unbalanced-nscursor-push",
					tokens[i].line,
					`Direct \`NSCursor.${tokens[i + 2].value}.push()\` outside dedicated safe cursor helpers (CursorStyle.swift, FloatingHUDController.swift, NarrationCanvas.swift) risks stuck-cursor leaks; use \`.osInteractiveCursor()\` / \`.osCursor(...)\` or a shared safe helper.`,
				);
			}
		}
	}

	// Rule 6: appkit-tooltips-inactive
	// 6a: Subclasses of NSWindow / NSPanel must set allowsToolTipsWhenApplicationIsInactive = true
	for (let i = 0; i < tokens.length; i++) {
		if (tokens[i].type === "ident" && tokens[i].value === "class" && i + 3 < tokens.length) {
			const className = tokens[i + 1].type === "ident" ? tokens[i + 1].value : null;
			if (!className) continue;
			// Scan inheritance list up to `{`
			let j = i + 2;
			let inheritsWindow = false;
			while (j < tokens.length && !(tokens[j].type === "punct" && tokens[j].value === "{")) {
				if (
					tokens[j].type === "ident" &&
					(tokens[j].value === "NSWindow" || tokens[j].value === "NSPanel")
				) {
					inheritsWindow = true;
				}
				j++;
			}
			if (inheritsWindow && j < tokens.length && tokens[j].value === "{") {
				const close = matchPair[j];
				if (close === -1) continue;
				let setsInactiveTooltips = false;
				let ignoresMouse = false;
				for (let k = j + 1; k < close - 2; k++) {
					if (
						tokens[k].type === "ident" &&
						tokens[k].value === "allowsToolTipsWhenApplicationIsInactive" &&
						tokens[k + 1].value === "=" &&
						tokens[k + 2].value === "true"
					) {
						setsInactiveTooltips = true;
					}
					if (
						tokens[k].type === "ident" &&
						tokens[k].value === "ignoresMouseEvents" &&
						tokens[k + 1].value === "=" &&
						tokens[k + 2].value === "true"
					) {
						ignoresMouse = true;
					}
				}
				if (!setsInactiveTooltips && !ignoresMouse) {
					report(
						"appkit-tooltips-inactive",
						tokens[i].line,
						`NSWindow/NSPanel subclass \`${className}\` does not set \`allowsToolTipsWhenApplicationIsInactive = true\`.`,
					);
				}
			}
		}
	}

	// 6b: Direct NSWindow(...) / NSPanel(...) instantiations must set allowsToolTipsWhenApplicationIsInactive = true
	//     unless the window is explicitly non-interactive (`ignoresMouseEvents = true`).
	for (let i = 0; i + 1 < tokens.length; i++) {
		if (
			tokens[i].type === "ident" &&
			(tokens[i].value === "NSWindow" || tokens[i].value === "NSPanel") &&
			tokens[i + 1].type === "punct" &&
			tokens[i + 1].value === "("
		) {
			const prev = i > 0 ? tokens[i - 1] : null;
			if (prev && prev.type === "punct" && prev.value === ".") continue;
			if (prev && prev.type === "ident" && prev.value === "is") continue;

			// Determine variable name if `let/var x = NSWindow(...)` or `x = NSWindow(...)`
			let varName = null;
			if (i >= 2 && tokens[i - 1].value === "=" && tokens[i - 2].type === "ident") {
				varName = tokens[i - 2].value;
			}

			// Find enclosing function/closure body
			const scopeOpen = parentOpen[i];
			const scopeClose = scopeOpen !== -1 ? matchPair[scopeOpen] : tokens.length - 1;
			if (scopeClose === -1) continue;

			let setsTooltips = false;
			let ignoresMouse = false;
			for (let k = i + 2; k < scopeClose - 2; k++) {
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "allowsToolTipsWhenApplicationIsInactive" &&
					tokens[k + 1].value === "=" &&
					tokens[k + 2].value === "true"
				) {
					if (
						!varName ||
						(k >= 2 && tokens[k - 1].value === "." && tokens[k - 2].value === varName)
					) {
						setsTooltips = true;
					}
				}
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "ignoresMouseEvents" &&
					tokens[k + 1].value === "=" &&
					tokens[k + 2].value === "true"
				) {
					if (
						!varName ||
						(k >= 2 && tokens[k - 1].value === "." && tokens[k - 2].value === varName)
					) {
						ignoresMouse = true;
					}
				}
			}

			if (!setsTooltips && !ignoresMouse) {
				report(
					"appkit-tooltips-inactive",
					tokens[i].line,
					`Interactive \`${tokens[i].value}(...)\`${varName ? ` (\`${varName}\`)` : ""} is missing \`allowsToolTipsWhenApplicationIsInactive = true\`.`,
				);
			}
		}
	}

	// Rule 6b: swiftui-button-outer-frame (warning until Step 4 clears existing Swift hits)
	// Detects `Button("...") { ... }` (or `Button(titleVar) { ... }`) without a `label:` closure
	// where `.frame` / `.padding` / `.background` is applied *outside* the Button rather than
	// inside its `label:` closure (shrinks the clickable hit area to just the inner text label).
	const OUTER_HIT_AREA_MODIFIERS = new Set(["frame", "padding", "background"]);
	for (let i = 0; i + 3 < tokens.length; i++) {
		if (tokens[i].type !== "ident" || tokens[i].value !== "Button") continue;
		if (i > 0 && tokens[i - 1].type === "punct" && tokens[i - 1].value === ".") continue;
		if (tokens[i + 1].type !== "punct" || tokens[i + 1].value !== "(") continue;
		const parenClose = matchPair[i + 1];
		if (parenClose === -1) continue;

		// Skip `Button(action: { ... }) { ... }` or `Button(..., label: { ... })`
		let hasActionOrLabelArg = false;
		for (let k = i + 2; k + 1 < parenClose; k++) {
			if (
				tokens[k].type === "ident" &&
				(tokens[k].value === "action" || tokens[k].value === "label") &&
				tokens[k + 1].type === "punct" &&
				tokens[k + 1].value === ":"
			) {
				hasActionOrLabelArg = true;
				break;
			}
		}
		if (hasActionOrLabelArg) continue;

		// Require a trailing action closure `{ ... }` immediately after `)`
		const braceOpen = parenClose + 1;
		if (
			braceOpen >= tokens.length ||
			tokens[braceOpen].type !== "punct" ||
			tokens[braceOpen].value !== "{"
		) {
			continue;
		}
		const braceClose = matchPair[braceOpen];
		if (braceClose === -1) continue;

		// Skip if followed by a `label: { ... }` trailing closure
		if (
			tokens[braceClose + 1]?.type === "ident" &&
			tokens[braceClose + 1]?.value === "label" &&
			tokens[braceClose + 2]?.type === "punct" &&
			tokens[braceClose + 2]?.value === ":"
		) {
			continue;
		}

		const outerChain = collectSwiftModifierChain(tokens, matchPair, braceClose + 1);
		const badMods = outerChain.filter((m) => OUTER_HIT_AREA_MODIFIERS.has(m.name));
		if (badMods.length > 0) {
			const modList = [...new Set(badMods.map((m) => `.${m.name}`))].join(", ");
			report(
				"swiftui-button-outer-frame",
				tokens[i].line,
				`\`Button(...) { ... }\` places ${modList} outside the button instead of inside a \`label: { ... }\` closure (causes inner-text-only hit area).`,
				"warning",
			);
		}
	}
}

// ---------------------------------------------------------------------------
// Linux GTK4 / Rust Rules
// ---------------------------------------------------------------------------

/**
 * Computes a boolean mask marking tokens inside `#[cfg(test)]` items (modules/functions)
 * so mock widgets in unit tests do not trigger production widget lint rules.
 */
function markRustTestTokens(tokens, matchPair) {
	const inTest = new Uint8Array(tokens.length);
	for (let i = 0; i + 5 < tokens.length; i++) {
		if (
			tokens[i].type === "punct" &&
			tokens[i].value === "#" &&
			tokens[i + 1].value === "[" &&
			tokens[i + 2].type === "ident" &&
			tokens[i + 2].value === "cfg" &&
			tokens[i + 3].value === "("
		) {
			const cfgClose = matchPair[i + 3];
			if (cfgClose === -1) continue;
			// Match `#[cfg(test)]` or `#[cfg(all(test, ...))]` (but NOT `#[cfg(any(..., test))]`)
			let isTestOnlyCfg = false;
			if (cfgClose === i + 5 && tokens[i + 4].type === "ident" && tokens[i + 4].value === "test") {
				isTestOnlyCfg = true;
			} else if (
				tokens[i + 4].type === "ident" &&
				tokens[i + 4].value === "all" &&
				tokens[i + 5]?.value === "("
			) {
				const allClose = matchPair[i + 5];
				if (allClose !== -1 && allClose < cfgClose) {
					let depth = 0;
					for (let k = i + 6; k < allClose; k++) {
						if (tokens[k].value === "(") depth++;
						else if (tokens[k].value === ")") depth--;
						else if (depth === 0 && tokens[k].type === "ident" && tokens[k].value === "test") {
							isTestOnlyCfg = true;
							break;
						}
					}
				}
			}
			if (!isTestOnlyCfg) continue;

			const attrClose = matchPair[i + 1];
			if (attrClose === -1) continue;
			// Advance past additional attributes #[...] to the item `{ ... }`
			let p = attrClose + 1;
			while (p < tokens.length && tokens[p].value === "#" && tokens[p + 1]?.value === "[") {
				const ac = matchPair[p + 1];
				if (ac === -1) break;
				p = ac + 1;
			}
			while (p < tokens.length && tokens[p].value !== "{" && tokens[p].value !== ";") p++;
			if (p < tokens.length && tokens[p].value === "{") {
				const close = matchPair[p];
				if (close !== -1) {
					for (let k = i; k <= close; k++) inTest[k] = 1;
					i = close;
				}
			}
		}
	}
	return inTest;
}

/**
 * Finds the enclosing `fn ... { ... }` body `[openIdx, closeIdx]` for token `idx`.
 */
function findRustEnclosingFn(tokens, matchPair, parentOpen, idx) {
	let cur = parentOpen[idx];
	let lastBlock = null;
	while (cur !== -1) {
		if (tokens[cur].value === "{") {
			const close = matchPair[cur];
			if (close !== -1) {
				lastBlock = [cur, close];
				// Check if preceded by `fn` signature (walking back over params/return type/where)
				let p = cur - 1;
				let steps = 0;
				while (p >= 0 && steps < 80) {
					const t = tokens[p];
					if (t.type === "punct" && (t.value === ";" || t.value === "{" || t.value === "}")) {
						break;
					}
					if (t.type === "punct" && t.value === ")") {
						const op = matchPair[p];
						if (op !== -1) {
							p = op - 1;
							continue;
						}
					}
					if (t.type === "ident" && t.value === "fn") {
						return [cur, close];
					}
					p--;
					steps++;
				}
			}
		}
		cur = parentOpen[cur];
	}
	return lastBlock ?? [0, tokens.length - 1];
}

function findRustAliases(tokens, start, end, varName) {
	const aliases = new Set([varName]);
	for (let k = start; k + 4 < end; k++) {
		// let [mut] alias = varName.clone()
		if (tokens[k].type === "ident" && tokens[k].value === "let") {
			let p = k + 1;
			if (tokens[p]?.value === "mut") p++;
			if (
				tokens[p]?.type === "ident" &&
				tokens[p + 1]?.value === "=" &&
				tokens[p + 2]?.type === "ident" &&
				aliases.has(tokens[p + 2].value) &&
				tokens[p + 3]?.value === "." &&
				tokens[p + 4]?.value === "clone"
			) {
				aliases.add(tokens[p].value);
			}
		}
	}
	return aliases;
}

function isGtkWidgetCursorHelperName(name) {
	return (
		name === "set_cursor_from_name" ||
		name === "set_cursor" ||
		/^(?:set|apply|bind|wire|install)_(?:interactive|pointer|hand|text|resize|grab|default|widget|button|tree|window)_cursors?(?:_from_name)?$/i.test(
			name,
		)
	);
}

function hasCursorCallInRange(tokens, start, end, varAliases) {
	for (let k = start; k + 2 < end; k++) {
		// alias.set_cursor_from_name(...) or alias.set_cursor(...)
		if (
			tokens[k].type === "ident" &&
			varAliases.has(tokens[k].value) &&
			tokens[k + 1].value === "." &&
			tokens[k + 2].type === "ident" &&
			(tokens[k + 2].value === "set_cursor_from_name" || tokens[k + 2].value === "set_cursor")
		) {
			return true;
		}
		// Helper call like set_interactive_cursor(&alias) / set_pointer_cursor(&alias) / apply_widget_cursors(&alias)
		if (
			tokens[k].type === "ident" &&
			isGtkWidgetCursorHelperName(tokens[k].value) &&
			tokens[k + 1]?.value === "("
		) {
			// Scan call arguments for any alias
			let p = k + 2;
			let depth = 1;
			while (p < end && depth > 0) {
				if (tokens[p].value === "(") depth++;
				else if (tokens[p].value === ")") depth--;
				else if (tokens[p].type === "ident" && varAliases.has(tokens[p].value)) return true;
				p++;
			}
		}
	}
	return false;
}

function hasTooltipCallInRange(allTokens, fnStart, fnEnd, varAliases) {
	const fileTokensLen = allTokens.length;
	// 1. Direct method calls in enclosing fn: alias.set_tooltip_text(...) / .set_tooltip_markup(...)
	for (let k = fnStart; k + 2 < fnEnd; k++) {
		if (
			allTokens[k].type === "ident" &&
			varAliases.has(allTokens[k].value) &&
			allTokens[k + 1].value === "." &&
			allTokens[k + 2].type === "ident" &&
			(allTokens[k + 2].value === "set_tooltip_text" ||
				allTokens[k + 2].value === "set_tooltip_markup")
		) {
			return true;
		}
		// locale_reg.bind_tooltip(&alias, ...)
		if (
			allTokens[k].type === "ident" &&
			/tooltip/i.test(allTokens[k].value) &&
			allTokens[k + 1]?.value === "("
		) {
			let p = k + 2;
			let depth = 1;
			while (p < fnEnd && depth > 0) {
				if (allTokens[p].value === "(") depth++;
				else if (allTokens[p].value === ")") depth--;
				else if (allTokens[p].type === "ident" && varAliases.has(allTokens[p].value)) return true;
				p++;
			}
		}
	}

	// 2. Stored as struct field `self.<var>` or `p.<var>` and tooltip set elsewhere in file
	//    (e.g. `transcript.rs` retranslate() loop: `(&p.preferences, ...)` -> `button.set_tooltip_text(...)`)
	const fileHasSetTooltip = allTokens.some(
		(t, idx) =>
			t.type === "ident" &&
			(t.value === "set_tooltip_text" || t.value === "set_tooltip_markup") &&
			idx > 0 &&
			allTokens[idx - 1].value === ".",
	);
	if (fileHasSetTooltip) {
		for (let k = 0; k + 2 < fileTokensLen; k++) {
			// `.varName.set_tooltip_text(`
			if (
				allTokens[k].value === "." &&
				allTokens[k + 1].type === "ident" &&
				varAliases.has(allTokens[k + 1].value) &&
				allTokens[k + 2].value === "." &&
				allTokens[k + 3]?.type === "ident" &&
				(allTokens[k + 3].value === "set_tooltip_text" ||
					allTokens[k + 3].value === "set_tooltip_markup")
			) {
				return true;
			}
			// `(&p.varName, ...)` inside a tooltip assignment table (within 100 tokens of `set_tooltip_text`)
			if (
				allTokens[k].value === "&" &&
				allTokens[k + 1]?.type === "ident" &&
				allTokens[k + 2]?.value === "." &&
				allTokens[k + 3]?.type === "ident" &&
				varAliases.has(allTokens[k + 3].value)
			) {
				const lookEnd = Math.min(fileTokensLen, k + 260);
				for (let m = k + 4; m < lookEnd; m++) {
					if (
						allTokens[m].type === "ident" &&
						(allTokens[m].value === "set_tooltip_text" ||
							allTokens[m].value === "set_tooltip_markup")
					) {
						return true;
					}
				}
			}
		}
	}

	return false;
}

function checkRustFile(relPath, source, findings) {
	const lineIdx = buildLineIndex(source);
	const { tokens, matchPair, parentOpen } = tokenizeRust(source);
	const inTest = markRustTestTokens(tokens, matchPair);

	const report = (rule, line, message, severity = "error") => {
		if (lineIdx.isIgnored(line, rule)) return;
		findings.push({ rule, platform: "linux", severity, file: relPath, line, message });
	};

	// Pre-scan helper functions in this file that attach interactive controllers to a `&gtk4::DrawingArea` param
	const drawingAreaInteractiveHelpers = new Map(); // fnName -> { setsCursor: bool }
	for (let i = 0; i + 4 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (tokens[i].type === "ident" && tokens[i].value === "fn" && tokens[i + 1].type === "ident") {
			const fnName = tokens[i + 1].value;
			let p = i + 2;
			while (p < tokens.length && tokens[p].value !== "(" && tokens[p].value !== "{") p++;
			if (tokens[p]?.value !== "(") continue;
			const paramsClose = matchPair[p];
			if (paramsClose === -1) continue;
			// Find any param typed `&gtk4::DrawingArea` or `gtk4::DrawingArea`
			const daParams = [];
			for (let k = p + 1; k + 2 < paramsClose; k++) {
				if (tokens[k].type === "ident" && tokens[k + 1].value === ":") {
					let scan = k + 2;
					while (scan < paramsClose && tokens[scan].value !== ",") {
						if (tokens[scan].type === "ident" && tokens[scan].value === "DrawingArea") {
							daParams.push(tokens[k].value);
							break;
						}
						scan++;
					}
				}
			}
			if (daParams.length === 0) continue;
			let bodyOpen = paramsClose + 1;
			while (
				bodyOpen < tokens.length &&
				tokens[bodyOpen].value !== "{" &&
				tokens[bodyOpen].value !== ";"
			) {
				bodyOpen++;
			}
			if (tokens[bodyOpen]?.value !== "{") continue;
			const bodyClose = matchPair[bodyOpen];
			if (bodyClose === -1) continue;
			for (const param of daParams) {
				const aliases = findRustAliases(tokens, bodyOpen, bodyClose, param);
				let attachesInteractive = false;
				for (let k = bodyOpen; k + 3 < bodyClose; k++) {
					if (
						tokens[k].type === "ident" &&
						aliases.has(tokens[k].value) &&
						tokens[k + 1].value === "." &&
						tokens[k + 2].value === "add_controller"
					) {
						attachesInteractive = true;
						break;
					}
				}
				if (attachesInteractive) {
					drawingAreaInteractiveHelpers.set(fnName, {
						setsCursor: hasCursorCallInRange(tokens, bodyOpen, bodyClose, aliases),
					});
				}
			}
		}
	}

	// -------------------------------------------------------------------------
	// Rule 7: gtk-cursor-consistency
	//   Part A: Every interactive DrawingArea (attaching GestureClick, GestureDrag,
	//           DragSource, or DropTarget) must wire a cursor (`set_cursor_from_name`,
	//           `set_cursor`, or a `*cursor*` helper).
	//   Part B: Widget files with icon/header/rail buttons must wire pointer cursors.
	// -------------------------------------------------------------------------
	const pointerControllerTypes = new Set([
		"GestureClick",
		"GestureDrag",
		"DragSource",
		"DropTarget",
	]);

	// Track per-function controller vars so both Rule 7A and Rule 9 share exact types
	const fnScopes = new Map(); // key = `${fnStart}:${fnEnd}` -> scope data
	const getFnScope = (fnStart, fnEnd) => {
		const key = `${fnStart}:${fnEnd}`;
		let sc = fnScopes.get(key);
		if (!sc) {
			sc = {
				fnStart,
				fnEnd,
				controllers: new Map(), // varName -> { kind, line, isSecondaryButton }
				widgetControllers: new Map(), // widgetVar -> [{ kind, ctrlVar, line, isSecondaryButton }]
				groupedPairs: new Set(), // "a|b"
			};
			fnScopes.set(key, sc);

			// Populate controllers declared in [fnStart, fnEnd]
			for (let k = fnStart; k + 5 < fnEnd; k++) {
				if (inTest[k]) continue;
				if (tokens[k].type === "ident" && tokens[k].value === "let") {
					let p = k + 1;
					if (tokens[p]?.value === "mut") p++;
					if (tokens[p]?.type !== "ident") continue;
					const varName = tokens[p].value;
					const varLine = tokens[p].line;
					// Skip optional type annotation up to `=`
					let eq = p + 1;
					while (eq < fnEnd && tokens[eq].value !== "=" && tokens[eq].value !== ";") eq++;
					if (tokens[eq]?.value !== "=") continue;
					// Inspect RHS up to `;` for controller type
					let semi = eq + 1;
					let depth = 0;
					let foundKind = null;
					let isSecondary = false;
					while (semi < fnEnd) {
						const tk = tokens[semi];
						if (depth === 0 && tk.value === ";") break;
						if (tk.value === "(" || tk.value === "{" || tk.value === "[") depth++;
						else if (tk.value === ")" || tk.value === "}" || tk.value === "]") depth--;
						if (tk.type === "ident" && pointerControllerTypes.has(tk.value) && !foundKind) {
							foundKind = tk.value;
						}
						if (
							tk.type === "ident" &&
							tk.value === "button" &&
							tokens[semi + 1]?.value === "(" &&
							(tokens[semi + 2]?.value === "3" || tokens[semi + 2]?.value === "BUTTON_SECONDARY")
						) {
							isSecondary = true;
						}
						semi++;
					}
					if (foundKind) {
						sc.controllers.set(varName, {
							kind: foundKind,
							line: varLine,
							isSecondaryButton: isSecondary,
						});
					}
				}
			}

			// Detect `.set_button(3)` / `.set_button(gdk::BUTTON_SECONDARY)` and `.group_with(&other)`
			for (let k = fnStart; k + 4 < fnEnd; k++) {
				if (inTest[k]) continue;
				if (tokens[k].type === "ident" && tokens[k + 1].value === ".") {
					const recv = tokens[k].value;
					const method = tokens[k + 2].value;
					if (method === "set_button" && tokens[k + 3].value === "(") {
						const close = matchPair[k + 3];
						if (close !== -1) {
							const argTxt = tokens
								.slice(k + 4, close)
								.map((t) => t.value)
								.join("");
							if (argTxt === "3" || argTxt.includes("BUTTON_SECONDARY")) {
								const info = sc.controllers.get(recv);
								if (info) info.isSecondaryButton = true;
							}
						}
					} else if (method === "group_with" && tokens[k + 3].value === "(") {
						const close = matchPair[k + 3];
						if (close !== -1) {
							for (let m = k + 4; m < close; m++) {
								if (tokens[m].type === "ident" && sc.controllers.has(tokens[m].value)) {
									const other = tokens[m].value;
									sc.groupedPairs.add(`${recv}|${other}`);
									sc.groupedPairs.add(`${other}|${recv}`);
								}
							}
						}
					} else if (method === "add_controller" && tokens[k + 3].value === "(") {
						const close = matchPair[k + 3];
						if (close !== -1) {
							const argIdx = k + 4;
							const ctrlVar = tokens[argIdx]?.type === "ident" ? tokens[argIdx].value : null;
							const info = ctrlVar ? sc.controllers.get(ctrlVar) : null;
							if (info) {
								if (!sc.widgetControllers.has(recv)) sc.widgetControllers.set(recv, []);
								sc.widgetControllers.get(recv).push({
									kind: info.kind,
									ctrlVar,
									line: tokens[k].line,
									isSecondaryButton: info.isSecondaryButton,
								});
							}
						}
					}
				}
			}
		}
		return sc;
	};

	// Scan for DrawingAreas (Rule 7A)
	for (let i = 0; i + 5 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (tokens[i].type === "ident" && tokens[i].value === "let") {
			let p = i + 1;
			if (tokens[p]?.value === "mut") p++;
			if (tokens[p]?.type !== "ident") continue;
			const varName = tokens[p].value;
			const varLine = tokens[p].line;
			let eq = p + 1;
			while (eq < tokens.length && tokens[eq].value !== "=" && tokens[eq].value !== ";") eq++;
			if (tokens[eq]?.value !== "=") continue;

			// Check if RHS constructs DrawingArea
			let semi = eq + 1;
			let isDrawingArea = false;
			while (semi < tokens.length && tokens[semi].value !== ";") {
				if (
					tokens[semi].type === "ident" &&
					tokens[semi].value === "DrawingArea" &&
					tokens[semi + 1]?.value === "::" &&
					(tokens[semi + 2]?.value === "new" || tokens[semi + 2]?.value === "builder")
				) {
					isDrawingArea = true;
					break;
				}
				semi++;
			}
			if (!isDrawingArea) continue;

			const [fnStart, fnEnd] = findRustEnclosingFn(tokens, matchPair, parentOpen, i);
			const sc = getFnScope(fnStart, fnEnd);
			const aliases = findRustAliases(tokens, fnStart, fnEnd, varName);

			// Skip non-targetable decorative canvases (`set_can_target(false)`)
			let canTargetFalse = false;
			for (let k = fnStart; k + 4 < fnEnd; k++) {
				if (
					tokens[k].type === "ident" &&
					aliases.has(tokens[k].value) &&
					tokens[k + 1].value === "." &&
					tokens[k + 2].value === "set_can_target" &&
					tokens[k + 3].value === "(" &&
					tokens[k + 4].value === "false"
				) {
					canTargetFalse = true;
					break;
				}
			}
			if (canTargetFalse) continue;

			// Check if interactive via direct pointer controllers OR helper function taking `&varName`
			let isInteractive = false;
			let helperSetsCursor = false;
			for (const alias of aliases) {
				const ctrls = sc.widgetControllers.get(alias);
				if (ctrls && ctrls.length > 0) {
					isInteractive = true;
					break;
				}
			}
			if (!isInteractive && drawingAreaInteractiveHelpers.size > 0) {
				for (let k = fnStart; k + 2 < fnEnd; k++) {
					if (
						tokens[k].type === "ident" &&
						drawingAreaInteractiveHelpers.has(tokens[k].value) &&
						tokens[k + 1].value === "("
					) {
						const close = matchPair[k + 1];
						if (close !== -1) {
							for (let m = k + 2; m < close; m++) {
								if (tokens[m].type === "ident" && aliases.has(tokens[m].value)) {
									isInteractive = true;
									if (drawingAreaInteractiveHelpers.get(tokens[k].value).setsCursor) {
										helperSetsCursor = true;
									}
								}
							}
						}
					}
				}
			}
			if (!isInteractive) continue;

			const hasCursor = helperSetsCursor || hasCursorCallInRange(tokens, fnStart, fnEnd, aliases);
			if (!hasCursor) {
				report(
					"gtk-cursor-consistency",
					varLine,
					`Interactive \`DrawingArea\` (\`${varName}\`) attaches pointer gesture/drag controllers without setting a cursor (\`set_cursor_from_name\` / cursor helper).`,
				);
			}
		}
	}

	// Rule 7B: Interactive widget modules with header/rail/toolbar/HUD/dialog buttons should wire pointer cursors
	const isWidgetUiFile =
		relPath.startsWith(`${LINUX_REL_DIR}/widgets/`) && !relPath.endsWith("/mod.rs");
	if (isWidgetUiFile) {
		let firstButtonLine = -1;
		let buttonCount = 0;
		let hasAnyCursorWiring = false;
		for (let i = 0; i + 2 < tokens.length; i++) {
			if (inTest[i]) continue;
			if (
				tokens[i].type === "ident" &&
				(tokens[i].value === "Button" ||
					tokens[i].value === "ToggleButton" ||
					tokens[i].value === "MenuButton") &&
				tokens[i + 1].value === "::"
			) {
				buttonCount++;
				if (firstButtonLine === -1) firstButtonLine = tokens[i].line;
			}
			if (tokens[i].type === "ident" && isGtkWidgetCursorHelperName(tokens[i].value)) {
				hasAnyCursorWiring = true;
			}
		}
		if (buttonCount > 0 && !hasAnyCursorWiring) {
			report(
				"gtk-cursor-consistency",
				firstButtonLine,
				`GTK4 widget module defines ${buttonCount} interactive button(s) without any \`set_cursor_from_name\` or pointer cursor helper wiring.`,
			);
		}
	}

	// -------------------------------------------------------------------------
	// Rule 8: gtk-icon-button-tooltip
	//   Check icon-only Button / ToggleButton / MenuButton (from_icon_name,
	//   set_icon_name, builder().icon_name(...), or set_child(Some(&lucide_image(...))))
	//   with no text label wires `set_tooltip_text` / `bind_tooltip`.
	// -------------------------------------------------------------------------
	for (let i = 0; i + 4 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (tokens[i].type !== "ident" || tokens[i].value !== "let") continue;
		let p = i + 1;
		if (tokens[p]?.value === "mut") p++;
		if (tokens[p]?.type !== "ident") continue;
		const varName = tokens[p].value;
		const varLine = tokens[p].line;
		let eq = p + 1;
		while (eq < tokens.length && tokens[eq].value !== "=" && tokens[eq].value !== ";") eq++;
		if (tokens[eq]?.value !== "=") continue;

		// Inspect initializer up to `;`
		let semi = eq + 1;
		let depth = 0;
		let isButtonCtor = false;
		let isIconOnlyByCtor = false;
		let hasLabelInCtor = false;
		let hasTooltipInCtor = false;

		while (semi < tokens.length) {
			const tk = tokens[semi];
			if (depth === 0 && tk.value === ";") break;
			if (tk.value === "(" || tk.value === "{" || tk.value === "[") depth++;
			else if (tk.value === ")" || tk.value === "}" || tk.value === "]") depth--;

			if (
				tk.type === "ident" &&
				(tk.value === "Button" || tk.value === "ToggleButton" || tk.value === "MenuButton") &&
				tokens[semi + 1]?.value === "::"
			) {
				isButtonCtor = true;
				const ctor = tokens[semi + 2]?.value;
				if (ctor === "from_icon_name") {
					isIconOnlyByCtor = true;
				} else if (ctor === "with_label" || ctor === "with_mnemonic") {
					hasLabelInCtor = true;
				}
			}
			// Check helper `button("")` in transcript.rs
			if (
				tk.type === "ident" &&
				tk.value === "button" &&
				tokens[semi + 1]?.value === "(" &&
				tokens[semi + 2]?.type === "string" &&
				tokens[semi + 2].value === ""
			) {
				isButtonCtor = true;
			}
			if (tk.type === "ident" && tk.value === "icon_name" && tokens[semi + 1]?.value === "(") {
				isIconOnlyByCtor = true;
			}
			if (tk.type === "ident" && tk.value === "label" && tokens[semi + 1]?.value === "(") {
				hasLabelInCtor = true;
			}
			if (
				tk.type === "ident" &&
				(tk.value === "tooltip_text" || tk.value === "tooltip_markup") &&
				tokens[semi + 1]?.value === "("
			) {
				hasTooltipInCtor = true;
			}
			semi++;
		}

		if (!isButtonCtor || hasLabelInCtor || hasTooltipInCtor) continue;

		const [fnStart, fnEnd] = findRustEnclosingFn(tokens, matchPair, parentOpen, i);
		const aliases = findRustAliases(tokens, fnStart, fnEnd, varName);

		// Also check post-construction calls: `var.set_icon_name(...)`, `var.set_child(Some(&lucide_image(...)))`, `var.set_label(...)`
		let isIconOnly = isIconOnlyByCtor;
		let getsTextLabelLater = false;
		for (let k = semi + 1; k + 3 < fnEnd; k++) {
			if (inTest[k]) continue;
			if (
				tokens[k].type === "ident" &&
				aliases.has(tokens[k].value) &&
				tokens[k + 1].value === "."
			) {
				const method = tokens[k + 2].value;
				if (method === "set_icon_name") {
					isIconOnly = true;
				} else if (method === "set_label") {
					getsTextLabelLater = true;
				} else if (method === "set_child" && tokens[k + 3].value === "(") {
					const close = matchPair[k + 3];
					if (close !== -1) {
						const slice = tokens.slice(k + 4, close);
						const directIcon = slice.some(
							(t) => t.type === "ident" && (t.value === "lucide_image" || t.value === "Image"),
						);
						if (directIcon) isIconOnly = true;
					}
				}
			}
		}

		if (!isIconOnly || getsTextLabelLater) continue;

		if (!hasTooltipCallInRange(tokens, fnStart, fnEnd, aliases)) {
			report(
				"gtk-icon-button-tooltip",
				varLine,
				`Icon-only GTK4 button \`${varName}\` has no text label and is missing \`set_tooltip_text\` / \`bind_tooltip\`.`,
			);
		}
	}

	// -------------------------------------------------------------------------
	// Rule 9: gtk-gesture-grouping
	//   Any widget attaching BOTH primary GestureClick and GestureDrag must call
	//   `group_with` so drag and click recognizers do not compete.
	// -------------------------------------------------------------------------
	// Ensure every function containing GestureClick/GestureDrag is scanned
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (
			tokens[i].type === "ident" &&
			(tokens[i].value === "GestureClick" || tokens[i].value === "GestureDrag")
		) {
			const [fnStart, fnEnd] = findRustEnclosingFn(tokens, matchPair, parentOpen, i);
			getFnScope(fnStart, fnEnd);
		}
	}

	for (const sc of fnScopes.values()) {
		for (const [widgetVar, ctrls] of sc.widgetControllers.entries()) {
			const primaryClicks = ctrls.filter((c) => c.kind === "GestureClick" && !c.isSecondaryButton);
			const drags = ctrls.filter((c) => c.kind === "GestureDrag");
			if (primaryClicks.length === 0 || drags.length === 0) continue;

			let anyGrouped = false;
			for (const c of primaryClicks) {
				for (const d of drags) {
					if (sc.groupedPairs.has(`${c.ctrlVar}|${d.ctrlVar}`)) {
						anyGrouped = true;
						break;
					}
				}
				if (anyGrouped) break;
			}

			if (!anyGrouped) {
				const firstDrag = drags[0];
				const firstClick = primaryClicks[0];
				report(
					"gtk-gesture-grouping",
					firstDrag.line,
					`Widget \`${widgetVar}\` attaches both \`GestureClick\` (\`${firstClick.ctrlVar}\`, line ${firstClick.line}) and \`GestureDrag\` (\`${firstDrag.ctrlVar}\`) without calling \`${firstDrag.ctrlVar}.group_with(&${firstClick.ctrlVar})\`.`,
				);
			}
		}
	}
}

// ---------------------------------------------------------------------------
// Windows Win32 / Direct2D / Rust Rules (`crates/openscreen-win/src/`)
// ---------------------------------------------------------------------------

const WIN_REQUIRED_EDITOR_ICON_BUTTONS = [
	"chat_toggle_btn",
	"undo_btn",
	"redo_btn",
	"chat_summarize_btn",
	"chat_settings_btn",
	"chat_history_btn",
	"chat_new_btn",
	"chat_send_btn",
	"rail_edit_clip_btn",
	"inspector_settings_btn",
	"inspector_help_btn",
	"inspector_collapse_btn",
	"inspector_header_action_btn",
	"transport_play_btn",
	"inspector_facet_btns",
	"timeline_tools",
];

function indexRustFunctions(tokens, matchPair, inTest) {
	const list = [];
	const byName = new Map();
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (tokens[i].type !== "ident" || tokens[i].value !== "fn") continue;
		if (tokens[i + 1].type !== "ident") continue;
		const name = tokens[i + 1].value;
		const line = tokens[i].line;
		let p = i + 2;
		// Skip optional generics `<...>`
		if (tokens[p]?.value === "<") {
			let gDepth = 1;
			p++;
			while (p < tokens.length && gDepth > 0) {
				if (tokens[p].value === "<") gDepth++;
				else if (tokens[p].value === ">") gDepth--;
				p++;
			}
		}
		if (tokens[p]?.value !== "(") continue;
		const paramsOpen = p;
		const paramsClose = matchPair[paramsOpen];
		if (paramsClose === -1) continue;
		let q = paramsClose + 1;
		while (q < tokens.length && tokens[q].value !== "{" && tokens[q].value !== ";") {
			if (tokens[q].value === "(" || tokens[q].value === "[") {
				const cl = matchPair[q];
				if (cl !== -1) {
					q = cl + 1;
					continue;
				}
			}
			q++;
		}
		if (tokens[q]?.value !== "{") continue;
		const bodyOpen = q;
		const bodyClose = matchPair[bodyOpen];
		if (bodyClose === -1) continue;
		const fnInfo = { name, line, fnTok: i, paramsOpen, paramsClose, bodyOpen, bodyClose };
		list.push(fnInfo);
		if (!byName.has(name)) byName.set(name, []);
		byName.get(name).push(fnInfo);
	}
	return { list, byName };
}

function indexRustEnums(tokens, matchPair, inTest) {
	const byName = new Map();
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (tokens[i].type !== "ident" || tokens[i].value !== "enum") continue;
		if (tokens[i + 1].type !== "ident") continue;
		const name = tokens[i + 1].value;
		let p = i + 2;
		while (p < tokens.length && tokens[p].value !== "{" && tokens[p].value !== ";") p++;
		if (tokens[p]?.value !== "{") continue;
		const open = p;
		const close = matchPair[open];
		if (close === -1) continue;
		const variants = [];
		let k = open + 1;
		while (k < close) {
			// Skip outer attributes #[...]
			if (tokens[k].value === "#" && tokens[k + 1]?.value === "[") {
				const ac = matchPair[k + 1];
				k = ac !== -1 ? ac + 1 : k + 1;
				continue;
			}
			if (tokens[k].type === "ident") {
				variants.push({ name: tokens[k].value, line: tokens[k].line });
				k++;
				// Skip payload `( ... )` / `{ ... }` / `= ...` until top-level `,`
				let depth = 0;
				while (k < close) {
					const v = tokens[k].value;
					if (v === "(" || v === "{" || v === "[") depth++;
					else if (v === ")" || v === "}" || v === "]") depth--;
					else if (depth === 0 && v === ",") {
						k++;
						break;
					}
					k++;
				}
				continue;
			}
			k++;
		}
		byName.set(name, { name, line: tokens[i].line, variants });
	}
	return byName;
}

function indexRustStructFieldLines(tokens, matchPair, inTest, structName) {
	const fields = new Map();
	for (let i = 0; i + 2 < tokens.length; i++) {
		if (inTest[i]) continue;
		if (
			tokens[i].type === "ident" &&
			tokens[i].value === "struct" &&
			tokens[i + 1].type === "ident" &&
			tokens[i + 1].value === structName
		) {
			let p = i + 2;
			while (p < tokens.length && tokens[p].value !== "{" && tokens[p].value !== ";") p++;
			if (tokens[p]?.value !== "{") continue;
			const close = matchPair[p];
			if (close === -1) continue;
			let k = p + 1;
			let depth = 0;
			while (k < close) {
				const tk = tokens[k];
				if (tk.value === "(" || tk.value === "{" || tk.value === "[") {
					depth++;
					k++;
					continue;
				}
				if (tk.value === ")" || tk.value === "}" || tk.value === "]") {
					depth--;
					k++;
					continue;
				}
				if (depth === 0 && tk.type === "ident" && tokens[k + 1]?.value === ":") {
					fields.set(tk.value, tk.line);
				}
				k++;
			}
			return fields;
		}
	}
	return fields;
}

function parseRustStructLiteralFields(tokens, matchPair, openBrace, closeBrace) {
	const fields = new Map();
	let k = openBrace + 1;
	while (k < closeBrace) {
		if (tokens[k].type === "ident" && tokens[k + 1]?.value === ":") {
			const fieldName = tokens[k].value;
			const fieldLine = tokens[k].line;
			const valStart = k + 2;
			let p = valStart;
			let depth = 0;
			while (p < closeBrace) {
				const v = tokens[p].value;
				if (v === "(" || v === "{" || v === "[") depth++;
				else if (v === ")" || v === "}" || v === "]") depth--;
				else if (depth === 0 && v === ",") break;
				p++;
			}
			fields.set(fieldName, { start: valStart, end: p, line: fieldLine });
			k = p + 1;
			continue;
		}
		k++;
	}
	return fields;
}

function sliceHasIdent(tokens, start, end, ident) {
	for (let k = start; k < end; k++) {
		if (tokens[k].type === "ident" && tokens[k].value === ident) return true;
	}
	return false;
}

function sliceHasString(tokens, start, end, text) {
	for (let k = start; k < end; k++) {
		if (tokens[k].type === "string" && tokens[k].value === text) return true;
	}
	return false;
}

function sliceHasStringPrefix(tokens, start, end, prefix) {
	for (let k = start; k < end; k++) {
		if (tokens[k].type === "string" && tokens[k].value.includes(prefix)) return true;
	}
	return false;
}

function extractActionVariantName(tokens, start, end) {
	for (let k = start; k + 2 < end; k++) {
		if (
			tokens[k].type === "ident" &&
			(tokens[k].value === "InspectorControlAction" || tokens[k].value === "Hit") &&
			tokens[k + 1].value === "::" &&
			tokens[k + 2].type === "ident"
		) {
			return tokens[k + 2].value;
		}
	}
	return null;
}

function extractPanelControlIdHint(tokens, start, end) {
	// Matches `"dlg.closeX".into()` or `format!("tr.restore.{block_num}.{}", ...)`
	for (let k = start; k < end; k++) {
		if (tokens[k].type === "string") {
			const raw = tokens[k].value;
			const bracePos = raw.indexOf("{");
			return bracePos === -1 ? raw : raw.slice(0, bracePos);
		}
	}
	return null;
}

function isSimpleStringLiteral(tokens, start, end, expected) {
	// Matches `"×".into()` or `"×".to_string()` or `"×"`
	let firstStr = null;
	for (let k = start; k < end; k++) {
		if (tokens[k].type === "string") {
			if (firstStr !== null) return false;
			firstStr = tokens[k].value;
		} else if (
			tokens[k].type === "ident" &&
			tokens[k].value !== "into" &&
			tokens[k].value !== "to_string" &&
			tokens[k].value !== "to_owned" &&
			tokens[k].value !== "String" &&
			tokens[k].value !== "from"
		) {
			return false;
		}
	}
	return firstStr === expected;
}

function findEnclosingRustFnFromIndex(fns, tokIdx) {
	let best = null;
	for (const fn of fns) {
		if (tokIdx >= fn.bodyOpen && tokIdx <= fn.bodyClose) {
			if (!best || fn.bodyOpen > best.bodyOpen) best = fn;
		}
	}
	return best;
}

function findMatchArmsForIdent(tokens, matchPair, start, end, targetIdent) {
	// Finds `<targetIdent> [if ...] => { ... }` or `<targetIdent> => <stmt>,` inside [start, end)
	const arms = [];
	for (let k = start; k < end; k++) {
		if (tokens[k].type !== "ident" || tokens[k].value !== targetIdent) continue;
		// Walk forward to `=>` at depth 0 (allowing `| ...` or `if ...` guards, stopping at `{`, `}`, `;`)
		let p = k + 1;
		let depth = 0;
		let arrow = -1;
		while (p < end) {
			const v = tokens[p].value;
			if (depth === 0 && v === "=>") {
				arrow = p;
				break;
			}
			if (depth === 0 && (v === ";" || v === "{" || v === "}")) break;
			if (v === "(" || v === "{" || v === "[") depth++;
			else if (v === ")" || v === "}" || v === "]") depth--;
			p++;
		}
		if (arrow === -1) continue;
		const bodyStart = arrow + 1;
		if (bodyStart >= end) continue;
		if (tokens[bodyStart].value === "{") {
			const close = matchPair[bodyStart];
			if (close !== -1 && close <= end) {
				arms.push({ line: tokens[k].line, start: bodyStart, end: close });
			}
		} else {
			let q = bodyStart;
			let d = 0;
			while (q < end) {
				const v = tokens[q].value;
				if (d === 0 && (v === "," || v === "}")) break;
				if (v === "(" || v === "{" || v === "[") d++;
				else if (v === ")" || v === "}" || v === "]") d--;
				q++;
			}
			arms.push({ line: tokens[k].line, start: bodyStart, end: q });
		}
	}
	return arms;
}

function extractRustFnParamNames(tokens, paramsOpen, paramsClose) {
	const names = [];
	let depth = 0;
	for (let k = paramsOpen + 1; k + 1 < paramsClose; k++) {
		const v = tokens[k].value;
		if (v === "(" || v === "{" || v === "[" || v === "<") {
			depth++;
			continue;
		}
		if (v === ")" || v === "}" || v === "]" || v === ">") {
			depth--;
			continue;
		}
		if (depth === 0 && tokens[k].type === "ident" && tokens[k + 1]?.value === ":") {
			names.push(tokens[k].value);
		}
	}
	return names;
}

function collectLocalLetBindings(tokens, matchPair, start, end) {
	const bindings = new Map();
	for (let k = start; k + 3 < end; k++) {
		if (tokens[k].type === "ident" && tokens[k].value === "let") {
			let p = k + 1;
			if (tokens[p]?.value === "mut") p++;
			if (tokens[p]?.type !== "ident") continue;
			const varName = tokens[p].value;
			const line = tokens[p].line;
			let eq = p + 1;
			while (eq < end && tokens[eq].value !== "=" && tokens[eq].value !== ";") eq++;
			if (tokens[eq]?.value !== "=") continue;
			let semi = eq + 1;
			let depth = 0;
			while (semi < end) {
				const v = tokens[semi].value;
				if (depth === 0 && v === ";") break;
				if (v === "(" || v === "{" || v === "[") depth++;
				else if (v === ")" || v === "}" || v === "]") depth--;
				semi++;
			}
			if (semi < end && tokens[semi].value === ";") {
				bindings.set(varName, { start: eq + 1, end: semi, line });
			}
		}
	}
	return bindings;
}

function expandExprTokens(tokens, start, end, bindings, visited = new Set()) {
	const out = [];
	for (let k = start; k < end; k++) {
		const tk = tokens[k];
		if (
			tk.type === "ident" &&
			bindings.has(tk.value) &&
			!visited.has(tk.value) &&
			tokens[k - 1]?.value !== "." &&
			tokens[k + 1]?.value !== ":"
		) {
			const nextVisited = new Set(visited);
			nextVisited.add(tk.value);
			const b = bindings.get(tk.value);
			out.push(...expandExprTokens(tokens, b.start, b.end, bindings, nextVisited));
		} else {
			out.push(tk);
		}
	}
	return out;
}

function exprClampsAgainstViewport(exprTokens, viewportVar) {
	let hasViewport = false;
	let hasClampOp = false;
	for (let i = 0; i < exprTokens.length; i++) {
		const tk = exprTokens[i];
		if (
			tk.type === "ident" &&
			tk.value === viewportVar &&
			exprTokens[i - 1]?.value !== "." &&
			exprTokens[i + 1]?.value !== ":"
		) {
			hasViewport = true;
		}
		if (
			tk.type === "ident" &&
			(tk.value === "min" || tk.value === "clamp" || tk.value === "safe_clamp_size") &&
			exprTokens[i + 1]?.value === "("
		) {
			hasClampOp = true;
		}
	}
	return hasViewport && hasClampOp;
}

function findNumbersAbove(exprTokens, threshold) {
	const found = [];
	for (const tk of exprTokens) {
		if (tk.type === "number") {
			const n = Number.parseFloat(tk.value.replace(/_/g, ""));
			if (Number.isFinite(n) && n > threshold) found.push(n);
		}
	}
	return found;
}

function findExcessiveFloorInHeight(exprTokens, maxSafeFloor) {
	// Detects `.max(N)` where `N > maxSafeFloor` (could overflow a compact 680px tall viewport)
	for (let i = 0; i + 2 < exprTokens.length; i++) {
		if (
			exprTokens[i].type === "ident" &&
			exprTokens[i].value === "max" &&
			exprTokens[i + 1].value === "(" &&
			exprTokens[i + 2].type === "number" &&
			exprTokens[i + 3]?.value === ")"
		) {
			const n = Number.parseFloat(exprTokens[i + 2].value.replace(/_/g, ""));
			if (Number.isFinite(n) && n > maxSafeFloor) return n;
		}
	}
	return null;
}

function checkWindowsCrate(root, findings) {
	const winDir = join(root, WINDOWS_REL_DIR);
	const allFiles = walkFiles(winDir, ".rs").filter((full) => !toPosix(full).endsWith("/tests.rs"));
	if (allFiles.length === 0) return 0;

	const parsed = new Map(); // relPath -> parsed file data
	for (const full of allFiles) {
		const relPath = toPosix(relative(root, full));
		const source = readFileSync(full, "utf8");
		const lineIdx = buildLineIndex(source);
		const { tokens, matchPair, parentOpen } = tokenizeRust(source);
		const inTest = markRustTestTokens(tokens, matchPair);
		const fns = indexRustFunctions(tokens, matchPair, inTest);
		const enums = indexRustEnums(tokens, matchPair, inTest);
		parsed.set(relPath, {
			relPath,
			source,
			lineIdx,
			tokens,
			matchPair,
			parentOpen,
			inTest,
			fns,
			enums,
		});
	}

	const report = (fileData, rule, line, message, severity = "error") => {
		if (fileData.lineIdx.isIgnored(line, rule)) return;
		findings.push({
			rule,
			platform: "windows",
			severity,
			file: fileData.relPath,
			line,
			message,
		});
	};

	const uiModel = parsed.get(`${WINDOWS_REL_DIR}/ui_model.rs`);
	const winShell = parsed.get(`${WINDOWS_REL_DIR}/win_shell.rs`);
	const winGpu = parsed.get(`${WINDOWS_REL_DIR}/win_gpu.rs`);
	const dialogsLayout = parsed.get(`${WINDOWS_REL_DIR}/dialogs_layout.rs`);
	const narrationView = parsed.get(`${WINDOWS_REL_DIR}/narration_view.rs`);

	// =========================================================================
	// Windows Rule 1: win-cursor-consistency
	// =========================================================================

	// 1A. Centralized SetCursor: raw SetCursor(...) calls only allowed in cursor helpers or WM_SETCURSOR arms
	for (const fd of parsed.values()) {
		const { tokens, matchPair, inTest, fns } = fd;
		const wmSetCursorRanges = findMatchArmsForIdent(
			tokens,
			matchPair,
			0,
			tokens.length,
			"WM_SETCURSOR",
		);
		for (let i = 0; i + 1 < tokens.length; i++) {
			if (inTest[i]) continue;
			if (
				tokens[i].type === "ident" &&
				tokens[i].value === "SetCursor" &&
				tokens[i + 1].value === "(" &&
				tokens[i - 1]?.value !== "." &&
				tokens[i - 1]?.value !== "fn"
			) {
				const encFn = findEnclosingRustFnFromIndex(fns.list, i);
				const inCursorHelper = encFn && /cursor/i.test(encFn.name);
				const inWmSetCursor = wmSetCursorRanges.some((r) => i >= r.start && i <= r.end);
				if (!inCursorHelper && !inWmSetCursor) {
					report(
						fd,
						"win-cursor-consistency",
						tokens[i].line,
						`Direct \`SetCursor(...)\` inside \`${encFn ? encFn.name : "<top-level>"}\` bypasses centralized \`apply_native_cursor\` / \`WM_SETCURSOR\` cursor management and risks stuck cursor leaks.`,
					);
				}
			}
		}
	}

	// 1B. NativeCursorKind <-> cursor_id_for & resolve_editor_cursor completeness + disabled Undo/Redo guard
	if (uiModel && winShell) {
		const cursorEnum = uiModel.enums.get("NativeCursorKind");
		const cursorIdFor = winShell.fns.byName.get("cursor_id_for")?.[0];
		if (cursorEnum && cursorIdFor) {
			for (const v of cursorEnum.variants) {
				if (!sliceHasIdent(winShell.tokens, cursorIdFor.bodyOpen, cursorIdFor.bodyClose, v.name)) {
					report(
						winShell,
						"win-cursor-consistency",
						cursorIdFor.line,
						`\`cursor_id_for\` does not map \`NativeCursorKind::${v.name}\` to a Win32 \`IDC_*\` cursor resource.`,
					);
				}
			}
			for (const idc of ["IDC_ARROW", "IDC_HAND", "IDC_IBEAM", "IDC_SIZEWE", "IDC_SIZENS"]) {
				if (!sliceHasIdent(winShell.tokens, cursorIdFor.bodyOpen, cursorIdFor.bodyClose, idc)) {
					report(
						winShell,
						"win-cursor-consistency",
						cursorIdFor.line,
						`\`cursor_id_for\` is missing Win32 cursor mapping for \`${idc}\`.`,
					);
				}
			}
		}

		const resolveCursor = uiModel.fns.byName.get("resolve_editor_cursor")?.[0];
		if (resolveCursor) {
			const { tokens } = uiModel;
			const { bodyOpen, bodyClose, line } = resolveCursor;
			for (const kind of ["Hand", "TextIbeam", "ResizeEw", "Arrow"]) {
				if (!sliceHasIdent(tokens, bodyOpen, bodyClose, kind)) {
					report(
						uiModel,
						"win-cursor-consistency",
						line,
						`\`resolve_editor_cursor\` does not return \`NativeCursorKind::${kind}\`.`,
					);
				}
			}
			const handlesVerticalResize =
				sliceHasIdent(tokens, bodyOpen, bodyClose, "ResizeNs") ||
				sliceHasIdent(tokens, bodyOpen, bodyClose, "cursor_for_crop_handle") ||
				sliceHasIdent(tokens, bodyOpen, bodyClose, "divider_at");
			if (!handlesVerticalResize) {
				report(
					uiModel,
					"win-cursor-consistency",
					line,
					"`resolve_editor_cursor` does not map vertical resize handles (`ResizeNs` / `divider_at` / `cursor_for_crop_handle`).",
				);
			}
			if (!sliceHasIdent(tokens, bodyOpen, bodyClose, "active_drag")) {
				report(
					uiModel,
					"win-cursor-consistency",
					line,
					"`resolve_editor_cursor` does not check `state.active_drag` to keep drag cursors stable during active drags.",
				);
			}

			// Disabled Undo/Redo buttons must resolve to Arrow rather than Hand
			const hitTestFn = uiModel.fns.byName.get("hit_test_editor_ui")?.[0];
			if (hitTestFn) {
				const checkDisabledBtn = (btnField, guardMethod) => {
					const resolveHasGuard = sliceHasIdent(tokens, bodyOpen, bodyClose, guardMethod);
					if (resolveHasGuard) return;
					let btnLine = -1;
					let hitTestHasGuard = false;
					for (let k = hitTestFn.bodyOpen; k + 2 < hitTestFn.bodyClose; k++) {
						if (
							tokens[k].type === "ident" &&
							tokens[k].value === "layout" &&
							tokens[k + 1].value === "." &&
							tokens[k + 2].value === btnField
						) {
							if (btnLine === -1) btnLine = tokens[k].line;
							// Check surrounding `if ... { ... }` up to 40 tokens back/forward
							const lo = Math.max(hitTestFn.bodyOpen, k - 20);
							const hi = Math.min(hitTestFn.bodyClose, k + 40);
							if (sliceHasIdent(tokens, lo, hi, guardMethod)) {
								hitTestHasGuard = true;
								break;
							}
						}
					}
					if (btnLine !== -1 && !hitTestHasGuard) {
						report(
							uiModel,
							"win-cursor-consistency",
							btnLine,
							`Disabled \`${btnField}\` is not guarded by \`${guardMethod}()\` in \`hit_test_editor_ui\` or \`resolve_editor_cursor\`, causing \`IDC_HAND\` on disabled buttons instead of \`IDC_ARROW\`.`,
						);
					}
				};
				checkDisabledBtn("undo_btn", "can_undo");
				checkDisabledBtn("redo_btn", "can_redo");
			}
		}
	}

	// 1C. Every interactive Win32 *_wnd_proc must handle WM_SETCURSOR
	for (const fd of parsed.values()) {
		const { tokens, fns } = fd;
		for (const fn of fns.list) {
			if (!fn.name.endsWith("_wnd_proc")) continue;
			const isInteractive =
				sliceHasIdent(tokens, fn.bodyOpen, fn.bodyClose, "WM_LBUTTONDOWN") ||
				sliceHasIdent(tokens, fn.bodyOpen, fn.bodyClose, "WM_COMMAND") ||
				sliceHasIdent(tokens, fn.bodyOpen, fn.bodyClose, "WM_DRAWITEM");
			if (!isInteractive) continue;
			if (!sliceHasIdent(tokens, fn.bodyOpen, fn.bodyClose, "WM_SETCURSOR")) {
				report(
					fd,
					"win-cursor-consistency",
					fn.line,
					`Interactive Win32 window procedure \`${fn.name}\` handles mouse/button messages without handling \`WM_SETCURSOR\`, leaving buttons stuck on the default arrow cursor.`,
				);
			}
		}
	}

	// 1D. Drag-release cursor reset in win_shell.rs (finish_active_drag, WM_LBUTTONUP, WM_CAPTURECHANGED, WM_CANCELMODE)
	if (winShell) {
		const { tokens, matchPair, fns } = winShell;
		const finishDrag = fns.byName.get("finish_active_drag")?.[0];
		if (finishDrag) {
			const clearsDrag =
				sliceHasIdent(tokens, finishDrag.bodyOpen, finishDrag.bodyClose, "active_drag") &&
				(sliceHasIdent(tokens, finishDrag.bodyOpen, finishDrag.bodyClose, "take") ||
					sliceHasIdent(tokens, finishDrag.bodyOpen, finishDrag.bodyClose, "None"));
			const refreshesCursor =
				sliceHasIdent(tokens, finishDrag.bodyOpen, finishDrag.bodyClose, "resolve_editor_cursor") &&
				sliceHasIdent(tokens, finishDrag.bodyOpen, finishDrag.bodyClose, "apply_native_cursor");
			if (!clearsDrag || !refreshesCursor) {
				report(
					winShell,
					"win-cursor-consistency",
					finishDrag.line,
					"`finish_active_drag` must clear `active_drag` and re-resolve/apply the cursor via `resolve_editor_cursor` + `apply_native_cursor` so drag cursors never leak after release.",
				);
			}
		}

		const editorProc = fns.byName.get("editor_wnd_proc")?.[0];
		if (editorProc) {
			for (const msg of ["WM_LBUTTONUP", "WM_CAPTURECHANGED", "WM_CANCELMODE"]) {
				const arms = findMatchArmsForIdent(
					tokens,
					matchPair,
					editorProc.bodyOpen,
					editorProc.bodyClose,
					msg,
				);
				for (const arm of arms) {
					const callsFinish = sliceHasIdent(tokens, arm.start, arm.end, "finish_active_drag");
					if (!callsFinish) {
						report(
							winShell,
							"win-cursor-consistency",
							arm.line,
							`\`${msg}\` in \`editor_wnd_proc\` must call \`finish_active_drag\` to reset drag state and cursor cleanly.`,
						);
					}
					// In WM_LBUTTONUP, verify any early-return branch releasing capture also re-resolves cursor
					if (msg === "WM_LBUTTONUP") {
						for (let k = arm.start; k < arm.end; k++) {
							if (tokens[k].type === "ident" && tokens[k].value === "if") {
								let b = k + 1;
								while (b < arm.end && tokens[b].value !== "{") b++;
								if (b >= arm.end || tokens[b].value !== "{") continue;
								const bClose = matchPair[b];
								if (bClose === -1 || bClose > arm.end) continue;
								const releasesCapture = sliceHasIdent(tokens, b, bClose, "ReleaseCapture");
								const returnsEarly = sliceHasIdent(tokens, b, bClose, "return");
								if (releasesCapture && returnsEarly) {
									const refreshes =
										sliceHasIdent(tokens, b, bClose, "apply_native_cursor") ||
										sliceHasIdent(tokens, b, bClose, "resolve_editor_cursor") ||
										sliceHasIdent(tokens, b, bClose, "finish_active_drag") ||
										(() => {
											for (let m = b; m < bClose; m++) {
												if (
													tokens[m].type === "ident" &&
													tokens[m + 1]?.value === "(" &&
													/cursor/i.test(tokens[m].value)
												) {
													return true;
												}
											}
											return false;
										})();
									if (!refreshes) {
										report(
											winShell,
											"win-cursor-consistency",
											tokens[k].line,
											"`WM_LBUTTONUP` early-return branch releases drag capture (`ReleaseCapture()`) without re-resolving and applying the cursor (`resolve_editor_cursor` / `apply_native_cursor`).",
										);
									}
								}
							}
						}
					}
				}
			}
		}
	}

	// =========================================================================
	// Windows Rule 2: win-icon-button-tooltip
	// =========================================================================
	if (uiModel) {
		const { tokens, matchPair, inTest, fns, enums } = uiModel;
		const resolveTip = fns.byName.get("resolve_editor_tooltip")?.[0];
		const layoutFields = indexRustStructFieldLines(tokens, matchPair, inTest, "EditorLayout");

		if (resolveTip) {
			const tipStart = resolveTip.bodyOpen;
			const tipEnd = resolveTip.bodyClose;

			// 2A. Required EditorLayout icon-only buttons & TimelineToolKind / InspectorFacet enums
			for (const field of WIN_REQUIRED_EDITOR_ICON_BUTTONS) {
				if (!layoutFields.has(field)) continue;
				if (!sliceHasIdent(tokens, tipStart, tipEnd, field)) {
					report(
						uiModel,
						"win-icon-button-tooltip",
						layoutFields.get(field),
						`Icon-only \`EditorLayout.${field}\` button is missing hover tooltip wiring in \`resolve_editor_tooltip\`.`,
					);
				}
			}

			for (const enumName of ["TimelineToolKind", "InspectorFacet"]) {
				const en = enums.get(enumName);
				if (!en) continue;
				for (const v of en.variants) {
					if (!sliceHasIdent(tokens, tipStart, tipEnd, v.name)) {
						report(
							uiModel,
							"win-icon-button-tooltip",
							v.line,
							`Icon button enum variant \`${enumName}::${v.name}\` is missing hover tooltip coverage in \`resolve_editor_tooltip\`.`,
						);
					}
				}
			}

			// 2B. HUD icon-only buttons (`HudHitAction` vs `tooltip_text_for`)
			const hudActions = enums.get("HudHitAction");
			const hudTipFn = fns.byName.get("tooltip_text_for")?.[0];
			if (hudActions && hudTipFn) {
				for (const v of hudActions.variants) {
					if (v.name === "DragBar") continue;
					if (v.name === "PopoverItem") {
						// HUD popovers contain icon-only Close (×) and Refresh (RefreshCw) buttons
						const hasCloseOrRefreshTip =
							(sliceHasIdent(tokens, hudTipFn.bodyOpen, hudTipFn.bodyClose, "Close") ||
								sliceHasIdent(tokens, hudTipFn.bodyOpen, hudTipFn.bodyClose, "ClosePopover")) &&
							sliceHasIdent(tokens, hudTipFn.bodyOpen, hudTipFn.bodyClose, "RefreshSources");
						if (!hasCloseOrRefreshTip) {
							const popArms = findMatchArmsForIdent(
								tokens,
								matchPair,
								hudTipFn.bodyOpen,
								hudTipFn.bodyClose,
								"PopoverItem",
							);
							report(
								uiModel,
								"win-icon-button-tooltip",
								popArms[0]?.line ?? hudTipFn.line,
								"`HudPilotState::tooltip_text_for` ignores `HudHitAction::PopoverItem(_)` without providing tooltips for icon-only popover Close (`HudPopoverAction::Close`) and Refresh (`HudPopoverAction::RefreshSources`) buttons.",
							);
						}
						continue;
					}
					if (!sliceHasIdent(tokens, hudTipFn.bodyOpen, hudTipFn.bodyClose, v.name)) {
						report(
							uiModel,
							"win-icon-button-tooltip",
							v.line,
							`HUD icon button \`HudHitAction::${v.name}\` is missing tooltip text in \`HudPilotState::tooltip_text_for\`.`,
						);
					}
				}
			}

			// 2C. Modal tooltip gating: `has_blocking_tooltip_overlay` must not block dialogs globally
			//     (tooltips for modal icon buttons like `dlg.closeX` & `src.refresh` should work while
			//     `resolve_editor_tooltip` isolates dialogs from leaking background editor tooltips).
			const blockingFn = fns.byName.get("has_blocking_tooltip_overlay")?.[0];
			if (blockingFn) {
				if (sliceHasIdent(tokens, blockingFn.bodyOpen, blockingFn.bodyClose, "dialog")) {
					report(
						uiModel,
						"win-icon-button-tooltip",
						blockingFn.line,
						"`has_blocking_tooltip_overlay` suppresses tooltips on open dialogs, blocking tooltips on modal icon-only buttons (`dlg.closeX`, `src.refresh`, `dlg.ch.del.*`); scope modal tooltips inside `resolve_editor_tooltip` (`if state.dialog != ActiveDialog::None { ... return None; }`) instead.",
					);
				}
			}

			// 2D. Icon-only `PanelControl` buttons across all Windows UI files:
			//     - `ActionButton` with `ControlVisual::InlineActionBadge(...)` (renders ONLY icon in win_gpu.rs)
			//     - Icon-only `"×"` buttons (`dlg.closeX`, `dlg.ch.del.*`, `media.detail.close`, `tr.inline.*`)
			//     - `ControlVisual::ResetIconButton` & `ControlVisual::UploadPlus`
			const hasResetTip = sliceHasIdent(tokens, tipStart, tipEnd, "ResetIconButton");
			const hasUploadTip =
				sliceHasIdent(tokens, tipStart, tipEnd, "UploadCustomWallpaper") ||
				sliceHasIdent(tokens, tipStart, tipEnd, "UploadPlus");
			const hasGenericInlineBadgeTip = sliceHasIdent(tokens, tipStart, tipEnd, "InlineActionBadge");
			const handlesDialogControls = sliceHasIdent(tokens, tipStart, tipEnd, "dialog_controls");
			const handlesMediaDetailControls = sliceHasIdent(
				tokens,
				tipStart,
				tipEnd,
				"media_detail_controls",
			);

			const loopCoversCloseGlyph = (collectionIdent) => {
				for (let k = tipStart; k < tipEnd; k++) {
					if (tokens[k].type === "ident" && tokens[k].value === collectionIdent) {
						// Find the enclosing `{ ... }` of the loop iterating this collection
						let b = k + 1;
						while (b < tipEnd && tokens[b].value !== "{" && tokens[b].value !== ";") b++;
						if (tokens[b]?.value === "{") {
							const cl = matchPair[b];
							if (cl !== -1 && cl <= tipEnd && sliceHasString(tokens, b, cl, "×")) {
								return true;
							}
						}
					}
				}
				return false;
			};
			const dialogLoopHasCloseGlyph = loopCoversCloseGlyph("dialog_controls");
			const inspectorLoopHasCloseGlyph = loopCoversCloseGlyph("inspector_controls");
			const mediaLoopHasCloseGlyph = loopCoversCloseGlyph("media_detail_controls");

			const seenCloseIcons = new Set();
			for (const fd of parsed.values()) {
				const fTokens = fd.tokens;
				const fMatch = fd.matchPair;
				const fTest = fd.inTest;
				const isDialogFile = fd.relPath.includes("dialogs_layout");
				for (let i = 0; i + 1 < fTokens.length; i++) {
					if (fTest[i]) continue;
					if (
						fTokens[i].type === "ident" &&
						fTokens[i].value === "PanelControl" &&
						fTokens[i + 1].value === "{"
					) {
						const close = fMatch[i + 1];
						if (close === -1) continue;
						const fields = parseRustStructLiteralFields(fTokens, fMatch, i + 1, close);
						const kindF = fields.get("kind");
						const visualF = fields.get("visual");
						const actionF = fields.get("action");
						const labelF = fields.get("label");
						const idF = fields.get("id");
						if (!actionF) continue;
						const actVariant = extractActionVariantName(fTokens, actionF.start, actionF.end);
						if (actVariant === "None") continue;
						const idHint = idF ? extractPanelControlIdHint(fTokens, idF.start, idF.end) : null;

						// (i) ActionButton + InlineActionBadge -> rendered strictly as icon-only!
						const isIconOnlyActionBadge =
							kindF &&
							visualF &&
							sliceHasIdent(fTokens, kindF.start, kindF.end, "ActionButton") &&
							sliceHasIdent(fTokens, visualF.start, visualF.end, "InlineActionBadge");
						if (isIconOnlyActionBadge) {
							const coveredByAction =
								actVariant && sliceHasIdent(tokens, tipStart, tipEnd, actVariant);
							const coveredById = idHint && sliceHasStringPrefix(tokens, tipStart, tipEnd, idHint);
							const covered =
								coveredByAction ||
								coveredById ||
								(hasGenericInlineBadgeTip && (!isDialogFile || handlesDialogControls));
							if (!covered) {
								report(
									fd,
									"win-icon-button-tooltip",
									fTokens[i].line,
									`Icon-only \`PanelControl\` (\`${idHint ?? actVariant ?? "InlineActionBadge"}\`, action \`${actVariant ?? "?"}\`) has no tooltip mapping in \`resolve_editor_tooltip\`.`,
								);
							}
						}

						// (ii) ResetIconButton / UploadPlus
						if (
							visualF &&
							sliceHasIdent(fTokens, visualF.start, visualF.end, "ResetIconButton") &&
							!hasResetTip
						) {
							report(
								fd,
								"win-icon-button-tooltip",
								fTokens[i].line,
								"Icon-only `ControlVisual::ResetIconButton` is missing tooltip handling in `resolve_editor_tooltip`.",
							);
						}
						if (
							visualF &&
							sliceHasIdent(fTokens, visualF.start, visualF.end, "UploadPlus") &&
							!hasUploadTip
						) {
							report(
								fd,
								"win-icon-button-tooltip",
								fTokens[i].line,
								"Icon-only `ControlVisual::UploadPlus` is missing tooltip handling in `resolve_editor_tooltip`.",
							);
						}

						// (iii) Icon-only `"×"` close/delete buttons (rendered as VectorIcon::Close in win_gpu.rs)
						if (labelF && isSimpleStringLiteral(fTokens, labelF.start, labelF.end, "×")) {
							const surface = isDialogFile
								? "dialog"
								: idHint?.startsWith("media.")
									? "media"
									: "editor";
							const dedupKey = `${surface}:${idHint ?? actVariant ?? "x"}`;
							if (seenCloseIcons.has(dedupKey)) continue;
							seenCloseIcons.add(dedupKey);

							const coveredById = idHint && sliceHasStringPrefix(tokens, tipStart, tipEnd, idHint);
							const coveredByAction =
								actVariant &&
								actVariant !== "DialogCancel" &&
								sliceHasIdent(tokens, tipStart, tipEnd, actVariant);
							const covered =
								surface === "media"
									? handlesMediaDetailControls &&
										(coveredById || coveredByAction || mediaLoopHasCloseGlyph)
									: surface === "dialog"
										? handlesDialogControls &&
											(coveredById || coveredByAction || dialogLoopHasCloseGlyph)
										: coveredById || coveredByAction || inspectorLoopHasCloseGlyph;

							if (!covered) {
								report(
									fd,
									"win-icon-button-tooltip",
									fTokens[i].line,
									`Icon-only \`×\` button (\`${idHint ?? dedupKey}\`) has no hover tooltip wired in \`resolve_editor_tooltip\`.`,
								);
							}
						}
					}
				}
			}
		}
	}

	// =========================================================================
	// Windows Rule 3: win-help-popover
	// =========================================================================

	// 3A. No dead `?` / `VectorIcon::HelpCircle` PanelControls with `InspectorControlAction::None`
	for (const fd of parsed.values()) {
		const { tokens, matchPair, inTest } = fd;
		for (let i = 0; i + 1 < tokens.length; i++) {
			if (inTest[i]) continue;
			if (
				tokens[i].type === "ident" &&
				tokens[i].value === "PanelControl" &&
				tokens[i + 1].value === "{"
			) {
				const close = matchPair[i + 1];
				if (close === -1) continue;
				const fields = parseRustStructLiteralFields(tokens, matchPair, i + 1, close);
				const visualF = fields.get("visual");
				const labelF = fields.get("label");
				const actionF = fields.get("action");
				const isHelpIcon =
					(visualF && sliceHasIdent(tokens, visualF.start, visualF.end, "HelpCircle")) ||
					(labelF && isSimpleStringLiteral(tokens, labelF.start, labelF.end, "?"));
				if (!isHelpIcon) continue;
				const actVariant = actionF
					? extractActionVariantName(tokens, actionF.start, actionF.end)
					: null;
				if (!actionF || actVariant === "None") {
					report(
						fd,
						"win-help-popover",
						tokens[i].line,
						"Dead `?` / `VectorIcon::HelpCircle` control has `InspectorControlAction::None`; wire it to an interactive help popover action.",
					);
				}
			}
		}
	}

	// 3B. Inspector facets + Transcript `?` help button & popover end-to-end wiring
	if (uiModel && winGpu && winShell) {
		const hitTestFn = uiModel.fns.byName.get("hit_test_editor_ui")?.[0];
		if (hitTestFn) {
			const wiresHelpHit =
				sliceHasIdent(
					uiModel.tokens,
					hitTestFn.bodyOpen,
					hitTestFn.bodyClose,
					"inspector_help_btn",
				) &&
				sliceHasIdent(
					uiModel.tokens,
					hitTestFn.bodyOpen,
					hitTestFn.bodyClose,
					"ToggleInspectorHelp",
				);
			if (!wiresHelpHit) {
				report(
					uiModel,
					"win-help-popover",
					hitTestFn.line,
					"`hit_test_editor_ui` must wire `layout.inspector_help_btn` to `UiControlHit::ToggleInspectorHelp`.",
				);
			}
		}

		// Verify win_gpu.rs renders help popover text for EVERY InspectorFacet (including Transcript)
		const facetEnum = uiModel.enums.get("InspectorFacet");
		if (facetEnum) {
			let helpRenderOpen = -1;
			let helpRenderClose = -1;
			for (let i = 0; i + 4 < winGpu.tokens.length; i++) {
				if (winGpu.inTest[i]) continue;
				if (
					winGpu.tokens[i].type === "ident" &&
					winGpu.tokens[i].value === "if" &&
					winGpu.tokens[i + 1].value === "state" &&
					winGpu.tokens[i + 2].value === "." &&
					winGpu.tokens[i + 3].value === "help_popover_open" &&
					winGpu.tokens[i + 4].value === "{"
				) {
					const cl = winGpu.matchPair[i + 4];
					if (cl !== -1 && sliceHasIdent(winGpu.tokens, i + 4, cl, "inspector_help_popover_rect")) {
						helpRenderOpen = i + 4;
						helpRenderClose = cl;
						break;
					}
				}
			}
			if (helpRenderOpen === -1) {
				report(
					winGpu,
					"win-help-popover",
					1,
					"`win_gpu.rs` does not render the Inspector `help_popover_open` popover card.",
				);
			} else {
				for (const v of facetEnum.variants) {
					if (!sliceHasIdent(winGpu.tokens, helpRenderOpen, helpRenderClose, v.name)) {
						report(
							winGpu,
							"win-help-popover",
							winGpu.tokens[helpRenderOpen].line,
							`Inspector help popover renderer in \`win_gpu.rs\` does not handle \`InspectorFacet::${v.name}\`.`,
						);
					}
				}
			}
		}

		// Verify ToggleInspectorHelp toggles help_popover_open in win_shell.rs
		const helpArms = findMatchArmsForIdent(
			winShell.tokens,
			winShell.matchPair,
			0,
			winShell.tokens.length,
			"ToggleInspectorHelp",
		);
		if (
			helpArms.length === 0 ||
			!helpArms.some((a) => sliceHasIdent(winShell.tokens, a.start, a.end, "help_popover_open"))
		) {
			report(
				winShell,
				"win-help-popover",
				helpArms[0]?.line ?? 1,
				"`UiControlHit::ToggleInspectorHelp` must toggle `help_popover_open` in `win_shell.rs`.",
			);
		}
	}

	// 3C. Settings -> Voice & Lip-Sync -> Sync Mode interactive `?` help button & popover
	if (dialogsLayout) {
		const { tokens, matchPair, inTest } = dialogsLayout;
		// Locate `if is_sync_lipsync { ... }` block (or Sync Mode label `dlg.set.tts.syncLbl`)
		let syncBlockStart = -1;
		let syncBlockEnd = -1;
		let syncLine = -1;
		for (let i = 0; i + 2 < tokens.length; i++) {
			if (inTest[i]) continue;
			if (
				tokens[i].type === "ident" &&
				tokens[i].value === "if" &&
				tokens[i + 1].type === "ident" &&
				tokens[i + 1].value === "is_sync_lipsync" &&
				tokens[i + 2].value === "{"
			) {
				const cl = matchPair[i + 2];
				if (cl !== -1) {
					syncBlockStart = i + 2;
					syncBlockEnd = cl;
					syncLine = tokens[i].line;
					break;
				}
			}
		}
		if (syncBlockStart !== -1) {
			let syncHelpAction = null;
			for (let k = syncBlockStart; k + 1 < syncBlockEnd; k++) {
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "PanelControl" &&
					tokens[k + 1].value === "{"
				) {
					const cl = matchPair[k + 1];
					if (cl === -1 || cl > syncBlockEnd) continue;
					const fields = parseRustStructLiteralFields(tokens, matchPair, k + 1, cl);
					const idF = fields.get("id");
					const labelF = fields.get("label");
					const visualF = fields.get("visual");
					const actionF = fields.get("action");
					const idHint = idF ? extractPanelControlIdHint(tokens, idF.start, idF.end) : "";
					const isHelpBtn =
						(visualF &&
							(sliceHasIdent(tokens, visualF.start, visualF.end, "HelpCircle") ||
								sliceHasIdent(tokens, visualF.start, visualF.end, "HelpPopover"))) ||
						(labelF && isSimpleStringLiteral(tokens, labelF.start, labelF.end, "?")) ||
						(idHint && /help/i.test(idHint));
					if (!isHelpBtn) continue;
					const actVariant = actionF
						? extractActionVariantName(tokens, actionF.start, actionF.end)
						: null;
					if (actVariant && actVariant !== "None") {
						syncHelpAction = actVariant;
						break;
					}
				}
			}
			if (!syncHelpAction) {
				report(
					dialogsLayout,
					"win-help-popover",
					syncLine,
					"Settings -> Voice & Lip-Sync -> Sync Mode is missing an interactive `?` help button wired to a help popover action (`dlg.set.tts.syncLbl` is passive only).",
				);
			} else if (uiModel && winShell) {
				// Verify the Sync Mode help action is actually handled in ui_model.rs or win_shell.rs
				const handledInUiModel = sliceHasIdent(
					uiModel.tokens,
					0,
					uiModel.tokens.length,
					syncHelpAction,
				);
				const handledInShell = sliceHasIdent(
					winShell.tokens,
					0,
					winShell.tokens.length,
					syncHelpAction,
				);
				if (!handledInUiModel && !handledInShell) {
					report(
						dialogsLayout,
						"win-help-popover",
						syncLine,
						`Settings Sync Mode \`?\` help action \`${syncHelpAction}\` is not handled in \`ui_model.rs\` or \`win_shell.rs\`.`,
					);
				}
			}
		}
	}

	// =========================================================================
	// Windows Rule 4: win-modal-responsive-bounds
	// =========================================================================
	if (dialogsLayout) {
		const { tokens, matchPair, fns } = dialogsLayout;
		const buildDialogFn = fns.byName.get("build_dialog_layout")?.[0];
		if (buildDialogFn) {
			const paramNames = extractRustFnParamNames(
				tokens,
				buildDialogFn.paramsOpen,
				buildDialogFn.paramsClose,
			);
			// Signature: build_dialog_layout(state: &EditorPilotState, w: f32, h: f32)
			const wParam = paramNames[1] ?? "w";
			const hParam = paramNames[2] ?? "h";

			// Find top-level `match state.dialog { ... }`
			let matchOpen = -1;
			let matchClose = -1;
			for (let k = buildDialogFn.bodyOpen; k + 4 < buildDialogFn.bodyClose; k++) {
				if (
					tokens[k].type === "ident" &&
					tokens[k].value === "match" &&
					tokens[k + 1].value === "state" &&
					tokens[k + 2].value === "." &&
					tokens[k + 3].value === "dialog" &&
					tokens[k + 4].value === "{"
				) {
					const cl = matchPair[k + 4];
					if (cl !== -1) {
						matchOpen = k + 4;
						matchClose = cl;
						break;
					}
				}
			}

			const checkModalPanelBounds = (fd, modalName, bodyStart, bodyEnd, vwParam, vhParam) => {
				const mTok = fd.tokens;
				const mMatch = fd.matchPair;
				const bindings = collectLocalLetBindings(mTok, mMatch, bodyStart, bodyEnd);

				let widthTokens = null;
				let heightTokens = null;
				let panelLine = mTok[bodyStart]?.line ?? 1;

				for (let k = bodyStart; k + 3 < bodyEnd; k++) {
					if (
						mTok[k].type === "ident" &&
						mTok[k].value === "let" &&
						mTok[k + 1].type === "ident" &&
						mTok[k + 1].value === "panel" &&
						mTok[k + 2].value === "="
					) {
						panelLine = mTok[k + 1].line;
						if (mTok[k + 3].value === "RectF" && mTok[k + 4]?.value === "{") {
							const rClose = mMatch[k + 4];
							if (rClose !== -1 && rClose <= bodyEnd) {
								const fields = parseRustStructLiteralFields(mTok, mMatch, k + 4, rClose);
								const wF = fields.get("width");
								const hF = fields.get("height");
								if (wF) widthTokens = expandExprTokens(mTok, wF.start, wF.end, bindings);
								if (hF) heightTokens = expandExprTokens(mTok, hF.start, hF.end, bindings);
							}
						} else if (mTok[k + 3].value === "rect" && mTok[k + 4]?.value === "(") {
							const pClose = mMatch[k + 4];
							if (pClose !== -1 && pClose <= bodyEnd) {
								// Parse positional args: rect(x, y, width, height)
								const args = [];
								let argStart = k + 5;
								let depth = 0;
								for (let q = k + 5; q <= pClose; q++) {
									const v = mTok[q].value;
									if (q === pClose || (depth === 0 && v === ",")) {
										args.push([argStart, q]);
										argStart = q + 1;
									} else if (v === "(" || v === "{" || v === "[") depth++;
									else if (v === ")" || v === "}" || v === "]") depth--;
								}
								if (args.length >= 4) {
									widthTokens = expandExprTokens(mTok, args[2][0], args[2][1], bindings);
									heightTokens = expandExprTokens(mTok, args[3][0], args[3][1], bindings);
								}
							}
						} else if (mTok[k + 3].type === "ident" && mTok[k + 4]?.value === "(") {
							// Delegated helper call: e.g. `let panel = clamped_modal_rect(w, h, 460.0, 320.0);`
							const helperName = mTok[k + 3].value;
							const helperFn = fd.fns.byName.get(helperName)?.[0];
							if (helperFn) {
								const hp = extractRustFnParamNames(mTok, helperFn.paramsOpen, helperFn.paramsClose);
								if (hp.length >= 2) {
									const helperClampsW = exprClampsAgainstViewport(
										mTok.slice(helperFn.bodyOpen, helperFn.bodyClose),
										hp[0],
									);
									const helperClampsH = exprClampsAgainstViewport(
										mTok.slice(helperFn.bodyOpen, helperFn.bodyClose),
										hp[1],
									);
									if (helperClampsW && helperClampsH) return;
								}
							}
						}
						break;
					}
				}

				if (heightTokens) {
					const hClamped = exprClampsAgainstViewport(heightTokens, vhParam);
					const tallLiterals = findNumbersAbove(heightTokens, 700);
					if (!hClamped && tallLiterals.length > 0) {
						report(
							fd,
							"win-modal-responsive-bounds",
							panelLine,
							`Modal \`ActiveDialog::${modalName}\` uses unbounded fixed height (${tallLiterals.join(", ")}px > 700px) without clamping against viewport height \`${vhParam}\`.`,
						);
					} else if (!hClamped) {
						report(
							fd,
							"win-modal-responsive-bounds",
							panelLine,
							`Modal \`ActiveDialog::${modalName}\` panel height is not clamped against viewport height \`${vhParam}\` (\`.min(...)\` / \`.clamp(...)\`), risking clipping on compact windows.`,
						);
					} else {
						const badFloor = findExcessiveFloorInHeight(heightTokens, 640);
						if (badFloor !== null) {
							report(
								fd,
								"win-modal-responsive-bounds",
								panelLine,
								`Modal \`ActiveDialog::${modalName}\` height clamp floor (${badFloor}px) exceeds compact 680px viewport headroom.`,
							);
						}
					}
				}

				if (widthTokens) {
					const wClamped = exprClampsAgainstViewport(widthTokens, vwParam);
					if (!wClamped) {
						report(
							fd,
							"win-modal-responsive-bounds",
							panelLine,
							`Modal \`ActiveDialog::${modalName}\` panel width is not clamped against viewport width \`${vwParam}\` (\`.min(...)\` / \`.clamp(...)\`), risking horizontal clipping on narrow windows.`,
						);
					}
				}
			};

			if (matchOpen !== -1) {
				let k = matchOpen + 1;
				while (k < matchClose) {
					if (
						tokens[k].type === "ident" &&
						tokens[k].value === "ActiveDialog" &&
						tokens[k + 1]?.value === "::" &&
						tokens[k + 2]?.type === "ident" &&
						tokens[k + 3]?.value === "=>"
					) {
						const modalName = tokens[k + 2].value;
						const bodyStart = k + 4;
						if (modalName === "None") {
							k = bodyStart;
							continue;
						}
						if (tokens[bodyStart]?.value === "{") {
							const bodyEnd = matchPair[bodyStart];
							if (bodyEnd !== -1 && bodyEnd <= matchClose) {
								// Check if arm delegates directly to `narration_view::voice_dialog(state, w, h)`
								if (narrationView && sliceHasIdent(tokens, bodyStart, bodyEnd, "voice_dialog")) {
									const voiceFn = narrationView.fns.byName.get("voice_dialog")?.[0];
									if (voiceFn) {
										const vp = extractRustFnParamNames(
											narrationView.tokens,
											voiceFn.paramsOpen,
											voiceFn.paramsClose,
										);
										checkModalPanelBounds(
											narrationView,
											modalName,
											voiceFn.bodyOpen,
											voiceFn.bodyClose,
											vp[1] ?? "w",
											vp[2] ?? "h",
										);
									}
								} else {
									checkModalPanelBounds(
										dialogsLayout,
										modalName,
										bodyStart,
										bodyEnd,
										wParam,
										hParam,
									);
								}
								k = bodyEnd + 1;
								continue;
							}
						}
					}
					k++;
				}
			}
		}
	}

	return allFiles.length;
}

// ---------------------------------------------------------------------------
// Runner & CLI
// ---------------------------------------------------------------------------

function parseArgs(argv) {
	const opts = {
		json: false,
		strict: false,
		report: false,
		platform: "all",
		root: DEFAULT_ROOT,
		help: false,
	};
	for (const arg of argv) {
		if (arg === "--json") opts.json = true;
		else if (arg === "--strict") opts.strict = true;
		else if (arg === "--report") opts.report = true;
		else if (arg === "--help" || arg === "-h") opts.help = true;
		else if (arg.startsWith("--platform=")) opts.platform = arg.slice("--platform=".length);
		else if (arg.startsWith("--root=")) opts.root = resolve(arg.slice("--root=".length));
		else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	if (!["all", "macos", "linux", "windows"].includes(opts.platform)) {
		console.error(`Invalid --platform value: ${opts.platform} (expected all|macos|linux|windows)`);
		process.exit(2);
	}
	return opts;
}

function main() {
	const opts = parseArgs(process.argv.slice(2));
	if (opts.help) {
		console.log(
			[
				"Usage: node scripts/verify-native-interactions.mjs [options]",
				"",
				"Options:",
				"  --json                           Emit machine-readable JSON report",
				"  --strict                         Fail on warnings as well as errors",
				"  --report                         Print all findings (errors + warnings); always exit 0",
				"  --platform=all|macos|linux|windows  Limit scan to one platform (default: all)",
				"  --root=<path>                    Override repository root directory",
			].join("\n"),
		);
		process.exit(0);
	}

	const t0 = performance.now();
	const findings = [];
	let filesScanned = 0;

	if (opts.platform === "all" || opts.platform === "macos") {
		const macDir = join(opts.root, MACOS_REL_DIR);
		for (const full of walkFiles(macDir, ".swift")) {
			filesScanned++;
			const relPath = toPosix(relative(opts.root, full));
			checkSwiftFile(relPath, readFileSync(full, "utf8"), findings);
		}
	}

	if (opts.platform === "all" || opts.platform === "linux") {
		const linuxDir = join(opts.root, LINUX_REL_DIR);
		for (const full of walkFiles(linuxDir, ".rs")) {
			filesScanned++;
			const relPath = toPosix(relative(opts.root, full));
			checkRustFile(relPath, readFileSync(full, "utf8"), findings);
		}
	}

	if (opts.platform === "all" || opts.platform === "windows") {
		filesScanned += checkWindowsCrate(opts.root, findings);
	}

	findings.sort(
		(a, b) =>
			a.platform.localeCompare(b.platform) ||
			a.file.localeCompare(b.file) ||
			a.line - b.line ||
			a.rule.localeCompare(b.rule),
	);

	const errors = findings.filter((f) => f.severity === "error");
	const warnings = findings.filter((f) => f.severity === "warning");
	const byRule = {};
	for (const f of findings) {
		byRule[f.rule] = (byRule[f.rule] ?? 0) + 1;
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
					violations: errors,
					warnings,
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
		if (findings.length > 0) console.log("");
		const ruleSummary = Object.entries(byRule)
			.sort(([a], [b]) => a.localeCompare(b))
			.map(([k, v]) => `${k}=${v}`)
			.join(", ");
		console.log(
			`verify-native-interactions: scanned ${filesScanned} files in ${durationMs}ms — ${errors.length} error(s), ${warnings.length} warning(s)${ruleSummary ? ` (${ruleSummary})` : ""}`,
		);
	}

	process.exit(ok ? 0 : 1);
}

main();
