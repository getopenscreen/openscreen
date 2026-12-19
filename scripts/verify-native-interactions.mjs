#!/usr/bin/env node
// Static interaction anti-regression linter for native macOS (SwiftUI/AppKit)
// and Linux (GTK4/Rust) UI code. Zero external dependencies; Node 22+ ESM.
//
// Usage:
//   node scripts/verify-native-interactions.mjs
//   node scripts/verify-native-interactions.mjs --json
//   node scripts/verify-native-interactions.mjs --strict
//   node scripts/verify-native-interactions.mjs --platform=macos|linux|all
//   node scripts/verify-native-interactions.mjs --root=/path/to/repo

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import process from "node:process";

const DEFAULT_ROOT = resolve(import.meta.dirname, "..");

const MACOS_REL_DIR = "native/macos/OpenScreenApp/Sources/OpenScreenAppKit";
const LINUX_REL_DIR = "native/linux/openscreen-linux/src";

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
			tokens[i + 3].value === "(" &&
			tokens[i + 4].type === "ident" &&
			tokens[i + 4].value === "test" &&
			tokens[i + 5].value === ")"
		) {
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
// Runner & CLI
// ---------------------------------------------------------------------------

function parseArgs(argv) {
	const opts = {
		json: false,
		strict: false,
		platform: "all",
		root: DEFAULT_ROOT,
		help: false,
	};
	for (const arg of argv) {
		if (arg === "--json") opts.json = true;
		else if (arg === "--strict") opts.strict = true;
		else if (arg === "--help" || arg === "-h") opts.help = true;
		else if (arg.startsWith("--platform=")) opts.platform = arg.slice("--platform=".length);
		else if (arg.startsWith("--root=")) opts.root = resolve(arg.slice("--root=".length));
		else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	if (!["all", "macos", "linux"].includes(opts.platform)) {
		console.error(`Invalid --platform value: ${opts.platform} (expected all|macos|linux)`);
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
				"  --json                   Emit machine-readable JSON report",
				"  --strict                 Fail on warnings as well as errors",
				"  --platform=all|macos|linux  Limit scan to one platform (default: all)",
				"  --root=<path>            Override repository root directory",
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
	const ok = errors.length === 0 && (!opts.strict || warnings.length === 0);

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
