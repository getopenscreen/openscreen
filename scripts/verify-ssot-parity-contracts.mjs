#!/usr/bin/env node
// Cross-OS SSOT parity contract checker for OpenScreen V3 native apps:
// compares catalogs, presets, enum contracts, camera shape rules, Voice Enhance
// DSP constants, and `oneColorGradient` parameters across v2.5 (`src/`),
// Core/Compositor (`crates/openscreen-core`, `crates/compositor`),
// Windows (`crates/openscreen-win`), Linux (`native/linux`), and macOS (`native/macos`).
//
// Zero external dependencies; Node 22+ ESM.
//
// Usage:
//   node scripts/verify-ssot-parity-contracts.mjs
//   node scripts/verify-ssot-parity-contracts.mjs --report
//   node scripts/verify-ssot-parity-contracts.mjs --strict
//   node scripts/verify-ssot-parity-contracts.mjs --strict --no-baseline
//   node scripts/verify-ssot-parity-contracts.mjs --json
//   node scripts/verify-ssot-parity-contracts.mjs --platform=all|core|windows|linux|macos
//   node scripts/verify-ssot-parity-contracts.mjs --root=/path/to/repo

import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import process from "node:process";

const DEFAULT_ROOT = resolve(import.meta.dirname, "..");

const PATHS = {
	v25RightPanes: "src/components/ai-edition/RightPanes.tsx",
	v25AspectRatios: "src/utils/aspectRatioUtils.ts",
	v25LayoutTypes: "src/lib/layoutTypes.ts",
	v25StylePresets: "src/lib/ai-edition/stylePresets.ts",
	v25GradientBuilder: "src/lib/gradientBuilder.ts",

	coreDocument: "crates/openscreen-core/src/document.rs",
	coreScene: "crates/openscreen-core/src/scene.rs",
	coreAudioDsp: "crates/openscreen-core/src/audio_dsp.rs",
	compositorAudio: "crates/compositor/src/audio.rs",

	winUiModel: "crates/openscreen-win/src/ui_model.rs",
	winInspectorLayout: "crates/openscreen-win/src/inspector_layout.rs",
	winAudioWasapi: "crates/openscreen-win/src/audio_wasapi.rs",

	linuxInspector: "native/linux/openscreen-linux/src/widgets/inspector.rs",
	linuxUiState: "native/linux/openscreen-linux/src/ui_state.rs",
	linuxAudio: "native/linux/openscreen-linux/src/audio.rs",

	macModels: "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Models/AxcutDocumentModels.swift",
	macInspector:
		"native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/FloatingInspectorView.swift",
	macHelpers:
		"native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Editor/InspectorCaptionsParityHelpers.swift",
	macAudio: "native/macos/OpenScreenApp/Sources/OpenScreenAppKit/Audio/LiveAudioEngine.swift",
};

// Explicit pre-Step-4 allowlist of known parity drifts so CI stays green while
// catching ANY new regression immediately. Pass `--no-baseline` to fail on these too.
// Format: `${rule}:${platform}:${subKey}`
const KNOWN_BASELINE_IDS = new Set([
	// macOS FloatingInspectorView still renders legacy 4-item `gradientLabels` instead of
	// `BackgroundPaletteCatalog.gradPresets` (16) and does not wire `BackgroundPaletteCatalog.colorPalette` (16).
	"gradients-catalog:macos:ui-uses-legacy-4",
	"solid-colors-catalog:macos:ui-missing-catalog-ref",
	// macOS aspect ratio grid offers `["16:9", "9:16", "1:1", "4:3", "4:5", "21:9"]` and writes `"native"` instead of `"auto"`.
	"aspect-ratio-presets:macos:ui-grid-mismatch",
	"aspect-ratio-presets:macos:uses-legacy-native",
	// macOS still defines and renders outdated `WebcamShape.circle` / `.rounded` instead of `square` / `original` (`rectangle`).
	"camera-shape:macos:legacy-circle-or-rounded",
	"camera-shape:macos:ui-uses-legacy-shapes",
	// Linux inspector.rs calls `one_color_gradient(&cur_seed)` with no local/core definition.
	"one-color-gradient:linux:missing-definition",
]);

const CANONICAL_ROTATION_PRESETS = ["left", "right", "orbit"];
const CANONICAL_VOICE_ENHANCE = { hpfHz: 85.0, boost: 1.496 };
const CANONICAL_ONE_COLOR_PARAMS = {
	angleDeg: 135,
	lMin: 35,
	lMax: 85,
	hueTurn: 18,
	lightnessStep: 12,
};

function readFileOrNull(root, rel) {
	const full = join(root, rel);
	if (!existsSync(full)) return null;
	return readFileSync(full, "utf8");
}

function stripLineAndBlockComments(source) {
	let out = "";
	let i = 0;
	while (i < source.length) {
		const ch = source[i];
		const next = source[i + 1];
		if (ch === '"' || ch === "'") {
			// Preserve string literals verbatim (avoid stripping `//` inside URLs)
			const quote = ch;
			out += ch;
			i++;
			while (i < source.length) {
				if (source[i] === "\\" && i + 1 < source.length) {
					out += source[i] + source[i + 1];
					i += 2;
					continue;
				}
				out += source[i];
				if (source[i] === quote) {
					i++;
					break;
				}
				i++;
			}
			continue;
		}
		if (ch === "/" && next === "/") {
			while (i < source.length && source[i] !== "\n") {
				out += " ";
				i++;
			}
			continue;
		}
		if (ch === "/" && next === "*") {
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
			continue;
		}
		out += ch;
		i++;
	}
	return out;
}

function lineNumberAt(source, index) {
	let line = 1;
	for (let i = 0; i < index && i < source.length; i++) {
		if (source[i] === "\n") line++;
	}
	return line;
}

function extractStringArray(source, re) {
	const m = source.match(re);
	if (!m) return null;
	const body = m[1];
	const values = [];
	const strRe = /"([^"\\]*(?:\\.[^"\\]*)*)"/g;
	for (const sm of body.matchAll(strRe)) {
		values.push(sm[1]);
	}
	return { values, line: lineNumberAt(source, m.index ?? 0) };
}

function extractTupleFirstStrings(source, re) {
	const m = source.match(re);
	if (!m) return null;
	const body = m[1];
	const values = [];
	const tupRe = /\(\s*"([^"]+)"/g;
	for (const sm of body.matchAll(tupRe)) {
		values.push(sm[1]);
	}
	return { values, line: lineNumberAt(source, m.index ?? 0) };
}

function extractBraceBlock(source, headerRe) {
	const m = source.match(headerRe);
	if (!m) return null;
	const openIdx = source.indexOf("{", m.index ?? 0);
	if (openIdx === -1) return null;
	let depth = 0;
	for (let i = openIdx; i < source.length; i++) {
		if (source[i] === "{") depth++;
		else if (source[i] === "}") {
			depth--;
			if (depth === 0) {
				return {
					body: source.slice(openIdx + 1, i),
					line: lineNumberAt(source, m.index ?? 0),
				};
			}
		}
	}
	return null;
}

function normalizeCssGradient(s) {
	return s.trim().toLowerCase().replace(/\s+/g, " ");
}

function normalizeHex(s) {
	return s.trim().toLowerCase();
}

function arraysEqual(a, b) {
	if (!Array.isArray(a) || !Array.isArray(b)) return false;
	if (a.length !== b.length) return false;
	for (let i = 0; i < a.length; i++) {
		if (a[i] !== b[i]) return false;
	}
	return true;
}

function arrayDiffSummary(expected, actual) {
	if (!actual) return "missing";
	const expSet = new Set(expected);
	const actSet = new Set(actual);
	const missing = expected.filter((x) => !actSet.has(x));
	const extra = actual.filter((x) => !expSet.has(x));
	const parts = [];
	if (actual.length !== expected.length) {
		parts.push(`count ${actual.length} != ${expected.length}`);
	}
	if (missing.length > 0) parts.push(`missing [${missing.join(", ")}]`);
	if (extra.length > 0) parts.push(`extra [${extra.join(", ")}]`);
	if (parts.length === 0) parts.push("order mismatch");
	return parts.join("; ");
}

function extractSwiftCases(body) {
	const out = [];
	for (const m of body.matchAll(/^\s*case\s+([A-Za-z0-9_]+)(?:\s*=\s*"([^"]+)")?/gm)) {
		out.push({ name: m[1], raw: m[2] ?? m[1] });
	}
	return out;
}

function extractRustEnumVariants(body) {
	const out = [];
	for (const m of body.matchAll(/^\s*(?:#\[[^\]]*\]\s*)*([A-Z][A-Za-z0-9_]*)\s*,/gm)) {
		out.push(m[1]);
	}
	return out;
}

function camelToKebab(name) {
	return name.replace(/([a-z0-9])([A-Z])/g, "$1-$2").toLowerCase();
}

function extractV25Reference(root) {
	const rightPanes = readFileOrNull(root, PATHS.v25RightPanes);
	const aspectSrc = readFileOrNull(root, PATHS.v25AspectRatios);
	const layoutSrc = readFileOrNull(root, PATHS.v25LayoutTypes);
	const styleSrc = readFileOrNull(root, PATHS.v25StylePresets);
	const gradBuilderSrc = readFileOrNull(root, PATHS.v25GradientBuilder);

	const gradPresets =
		rightPanes &&
		extractStringArray(
			rightPanes,
			/const\s+GRAD_PRESETS\s*:\s*readonly\s+string\[\]\s*=\s*\[([\s\S]*?)\];/,
		);
	const solidColors =
		rightPanes &&
		extractStringArray(
			rightPanes,
			/const\s+COLOR_PALETTE\s*:\s*readonly\s+string\[\]\s*=\s*\[([\s\S]*?)\];/,
		);
	const aspectFixed =
		aspectSrc &&
		extractStringArray(aspectSrc, /export\s+const\s+ASPECT_RATIO_PRESETS\s*=\s*\[([\s\S]*?)\]/);
	const layoutPresets =
		layoutSrc &&
		extractStringArray(layoutSrc, /export\s+const\s+LAYOUT_PRESETS\s*=\s*\[([\s\S]*?)\]/);
	const wallpaperMotions =
		styleSrc && extractStringArray(styleSrc, /const\s+WALLPAPER_MOTIONS\s*=\s*\[([\s\S]*?)\]/);

	const readConstNum = (src, name, fallback) => {
		if (!src) return fallback;
		const m = src.match(new RegExp(`const\\s+${name}\\s*=\\s*([0-9]+(?:\\.[0-9]+)?)`));
		return m ? Number(m[1]) : fallback;
	};

	return {
		gradients: (
			gradPresets?.values ?? [
				"linear-gradient(135deg, #eaebed, #bcc0c6)",
				"linear-gradient(135deg, #3b82f6, #8b5cf6)",
				"linear-gradient(135deg, #8b5cf6, #ec4899)",
				"linear-gradient(135deg, #f97316, #ec4899)",
				"linear-gradient(135deg, #f59e0b, #f97316)",
				"linear-gradient(135deg, #10b981, #3b82f6)",
				"linear-gradient(135deg, #22c55e, #10b981)",
				"linear-gradient(135deg, #6b7280, #16171d)",
				"linear-gradient(135deg, #ec4899, #ef4444)",
				"linear-gradient(135deg, #3b82f6, #22c55e)",
				"linear-gradient(135deg, #8b5cf6, #3b82f6)",
				"linear-gradient(135deg, #f59e0b, #ef4444)",
				"linear-gradient(135deg, #16171d, #1e293b)",
				"linear-gradient(135deg, #34d399, #3b82f6)",
				"linear-gradient(135deg, #ef4444, #8b5cf6)",
				"linear-gradient(135deg, #bcc0c6, #eaebed)",
			]
		).map(normalizeCssGradient),
		solidColors: (
			solidColors?.values ?? [
				"#16171d",
				"#6b7280",
				"#bcc0c6",
				"#eaebed",
				"#ffffff",
				"#10b981",
				"#0ea371",
				"#34d399",
				"#f59e0b",
				"#ef4444",
				"#3b82f6",
				"#8b5cf6",
				"#ec4899",
				"#f97316",
				"#22c55e",
				"#1e293b",
			]
		).map(normalizeHex),
		aspectFixed: aspectFixed?.values ?? ["16:9", "9:16", "1:1", "4:3", "4:5", "16:10", "10:16"],
		layoutPresets: layoutPresets?.values ?? [
			"picture-in-picture",
			"dual-frame",
			"vertical-stack",
			"camera-only",
			"no-webcam",
		],
		wallpaperMotions: wallpaperMotions?.values ?? ["none", "drift", "aurora", "waves"],
		oneColorParams: {
			angleDeg: readConstNum(gradBuilderSrc, "ANGLE_DEG", CANONICAL_ONE_COLOR_PARAMS.angleDeg),
			lMin: readConstNum(gradBuilderSrc, "L_MIN", CANONICAL_ONE_COLOR_PARAMS.lMin),
			lMax: readConstNum(gradBuilderSrc, "L_MAX", CANONICAL_ONE_COLOR_PARAMS.lMax),
			hueTurn: readConstNum(gradBuilderSrc, "HUE_TURN", CANONICAL_ONE_COLOR_PARAMS.hueTurn),
			lightnessStep: readConstNum(
				gradBuilderSrc,
				"LIGHTNESS_STEP",
				CANONICAL_ONE_COLOR_PARAMS.lightnessStep,
			),
		},
		loadedFromSource: {
			gradients: Boolean(gradPresets),
			solidColors: Boolean(solidColors),
			aspectFixed: Boolean(aspectFixed),
			layoutPresets: Boolean(layoutPresets),
			wallpaperMotions: Boolean(wallpaperMotions),
			gradientBuilder: Boolean(gradBuilderSrc),
		},
	};
}

function createReporter(opts) {
	const findings = [];
	const matrix = new Map(); // contract -> { contract, core, windows, linux, macos }

	const setCell = (contract, plat, status) => {
		let row = matrix.get(contract);
		if (!row) {
			row = { contract, core: "—", windows: "—", linux: "—", macos: "—" };
			matrix.set(contract, row);
		}
		row[plat] = status;
	};

	const emit = (rule, platform, file, line, message, subKey = "default", severity = "error") => {
		const id = `${rule}:${platform}:${subKey}`;
		const isBaseline = opts.useBaseline && KNOWN_BASELINE_IDS.has(id);
		findings.push({
			id,
			rule,
			platform,
			severity: isBaseline ? "baseline" : severity,
			originalSeverity: severity,
			file,
			line,
			message,
		});
	};

	return { findings, matrix, setCell, emit };
}

function shouldCheck(opts, plat) {
	return opts.platform === "all" || opts.platform === plat;
}

function checkGradientsCatalog(root, ref, opts, rep) {
	const rule = "gradients-catalog";
	const contract = "16 curated gradients";

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const parsed =
			src &&
			extractTupleFirstStrings(
				src,
				/pub\s+const\s+GRAD_PRESETS\s*:\s*&\[\(&str,\s*u32,\s*u32\)\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values.map(normalizeCssGradient) ?? null;
		if (arraysEqual(values, ref.gradients)) {
			rep.setCell(contract, "windows", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "windows", `DRIFT (${values?.length ?? 0}/${ref.gradients.length})`);
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				parsed?.line ?? 1,
				`Windows GRAD_PRESETS mismatch vs v2.5: ${arrayDiffSummary(ref.gradients, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const parsed =
			src &&
			extractStringArray(
				src,
				/pub\s+const\s+GRADIENT_PRESETS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values.map(normalizeCssGradient) ?? null;
		if (arraysEqual(values, ref.gradients)) {
			rep.setCell(contract, "linux", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "linux", `DRIFT (${values?.length ?? 0}/${ref.gradients.length})`);
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				parsed?.line ?? 1,
				`Linux GRADIENT_PRESETS mismatch vs v2.5: ${arrayDiffSummary(ref.gradients, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "macos")) {
		const helperSrc = readFileOrNull(root, PATHS.macHelpers);
		const inspectorSrc = readFileOrNull(root, PATHS.macInspector);
		const parsed =
			helperSrc &&
			extractStringArray(
				helperSrc,
				/public\s+static\s+let\s+gradPresets\s*:\s*\[String\]\s*=\s*\[([\s\S]*?)\]/,
			);
		const values = parsed?.values.map(normalizeCssGradient) ?? null;
		const catalogOk = arraysEqual(values, ref.gradients);
		const inspectorNoComments = inspectorSrc ? stripLineAndBlockComments(inspectorSrc) : "";
		const usesLegacy4 = inspectorNoComments.includes("gradientLabels");
		const usesCatalog = inspectorNoComments.includes("BackgroundPaletteCatalog.gradPresets");

		if (!catalogOk) {
			rep.setCell(contract, "macos", `DRIFT (${values?.length ?? 0}/${ref.gradients.length})`);
			rep.emit(
				rule,
				"macos",
				PATHS.macHelpers,
				parsed?.line ?? 1,
				`macOS BackgroundPaletteCatalog.gradPresets mismatch vs v2.5: ${arrayDiffSummary(ref.gradients, values)}.`,
				"mismatch",
			);
		} else if (usesLegacy4 || !usesCatalog) {
			rep.setCell(contract, "macos", "BASE (UI=4)");
			const m = inspectorSrc?.match(/private\s+let\s+gradientLabels/);
			rep.emit(
				rule,
				"macos",
				PATHS.macInspector,
				m ? lineNumberAt(inspectorSrc, m.index ?? 0) : 1,
				"macOS FloatingInspectorView still renders legacy 4-item `gradientLabels` instead of `BackgroundPaletteCatalog.gradPresets` (16).",
				"ui-uses-legacy-4",
			);
		} else {
			rep.setCell(contract, "macos", `OK (${values.length})`);
		}
	}
}

function checkSolidColorsCatalog(root, ref, opts, rep) {
	const rule = "solid-colors-catalog";
	const contract = "16 solid colors";

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const parsed =
			src &&
			extractTupleFirstStrings(
				src,
				/pub\s+const\s+COLOR_PALETTE\s*:\s*&\[\(&str,\s*u32\)\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values.map(normalizeHex) ?? null;
		if (arraysEqual(values, ref.solidColors)) {
			rep.setCell(contract, "windows", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "windows", `DRIFT (${values?.length ?? 0}/${ref.solidColors.length})`);
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				parsed?.line ?? 1,
				`Windows COLOR_PALETTE mismatch vs v2.5: ${arrayDiffSummary(ref.solidColors, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const parsed =
			src &&
			extractStringArray(
				src,
				/pub\s+const\s+SOLID_COLOR_PRESETS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values.map(normalizeHex) ?? null;
		if (arraysEqual(values, ref.solidColors)) {
			rep.setCell(contract, "linux", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "linux", `DRIFT (${values?.length ?? 0}/${ref.solidColors.length})`);
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				parsed?.line ?? 1,
				`Linux SOLID_COLOR_PRESETS mismatch vs v2.5: ${arrayDiffSummary(ref.solidColors, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "macos")) {
		const helperSrc = readFileOrNull(root, PATHS.macHelpers);
		const inspectorSrc = readFileOrNull(root, PATHS.macInspector);
		const parsed =
			helperSrc &&
			extractStringArray(
				helperSrc,
				/public\s+static\s+let\s+colorPalette\s*:\s*\[String\]\s*=\s*\[([\s\S]*?)\]/,
			);
		const values = parsed?.values.map(normalizeHex) ?? null;
		const catalogOk = arraysEqual(values, ref.solidColors);
		const inspectorNoComments = inspectorSrc ? stripLineAndBlockComments(inspectorSrc) : "";
		const usesCatalog = inspectorNoComments.includes("BackgroundPaletteCatalog.colorPalette");

		if (!catalogOk) {
			rep.setCell(contract, "macos", `DRIFT (${values?.length ?? 0}/${ref.solidColors.length})`);
			rep.emit(
				rule,
				"macos",
				PATHS.macHelpers,
				parsed?.line ?? 1,
				`macOS BackgroundPaletteCatalog.colorPalette mismatch vs v2.5: ${arrayDiffSummary(ref.solidColors, values)}.`,
				"mismatch",
			);
		} else if (!usesCatalog) {
			rep.setCell(contract, "macos", "BASE (UI unused)");
			rep.emit(
				rule,
				"macos",
				PATHS.macInspector,
				1,
				"macOS FloatingInspectorView does not reference `BackgroundPaletteCatalog.colorPalette` (16).",
				"ui-missing-catalog-ref",
			);
		} else {
			rep.setCell(contract, "macos", `OK (${values.length})`);
		}
	}
}

function checkAspectRatioPresets(root, ref, opts, rep) {
	const rule = "aspect-ratio-presets";
	const contract = "Aspect ratios (auto + 7)";
	const expectedWithAuto = ["auto", ...ref.aspectFixed];

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const parsed =
			src &&
			extractStringArray(
				src,
				/pub\s+const\s+ASPECT_PRESETS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values.map((v) => v.toLowerCase()) ?? null;
		if (arraysEqual(values, expectedWithAuto)) {
			rep.setCell(contract, "windows", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "windows", "DRIFT");
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				parsed?.line ?? 1,
				`Windows ASPECT_PRESETS mismatch vs v2.5: ${arrayDiffSummary(expectedWithAuto, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const parsed =
			src &&
			extractStringArray(
				src,
				/pub\s+const\s+ASPECT_RATIO_PRESETS\s*:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/,
			);
		const values = parsed?.values ?? null;
		const hasAuto = src ? /"auto"/.test(src) : false;
		if (arraysEqual(values, ref.aspectFixed) && hasAuto) {
			rep.setCell(contract, "linux", `OK (auto+${values.length})`);
		} else {
			rep.setCell(contract, "linux", "DRIFT");
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				parsed?.line ?? 1,
				`Linux ASPECT_RATIO_PRESETS mismatch vs v2.5: ${arrayDiffSummary(ref.aspectFixed, values)}${hasAuto ? "" : " (missing 'auto')"}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "macos")) {
		const src = readFileOrNull(root, PATHS.macInspector);
		const parsed =
			src &&
			extractStringArray(src, /ForEach\(\s*\[((?:\s*"\d+:\d+"\s*,?)+)\]\s*,\s*id:\s*\\\.self\s*\)/);
		const values = parsed?.values ?? null;
		const legacyNativeMatch = src?.match(/\.aspectRatio\s*=\s*"native"/);
		let ok = true;

		if (!arraysEqual(values, ref.aspectFixed)) {
			ok = false;
			rep.emit(
				rule,
				"macos",
				PATHS.macInspector,
				parsed?.line ?? 1,
				`macOS FloatingInspectorView aspect ratio grid mismatch vs v2.5: ${arrayDiffSummary(ref.aspectFixed, values)}.`,
				"ui-grid-mismatch",
			);
		}
		if (legacyNativeMatch) {
			ok = false;
			rep.emit(
				rule,
				"macos",
				PATHS.macInspector,
				lineNumberAt(src, legacyNativeMatch.index ?? 0),
				'macOS FloatingInspectorView writes legacy aspect ratio `"native"` instead of canonical `"auto"`.',
				"uses-legacy-native",
			);
		}
		rep.setCell(contract, "macos", ok ? `OK (auto+${values.length})` : "BASE (drift)");
	}
}

function checkLayoutPresets(root, ref, opts, rep) {
	const rule = "layout-presets";
	const contract = "5 layout presets";

	if (shouldCheck(opts, "core")) {
		const src = readFileOrNull(root, PATHS.coreDocument);
		const blk = src && extractBraceBlock(src, /pub\s+enum\s+LayoutPreset\b/);
		const values = blk ? extractRustEnumVariants(blk.body).map(camelToKebab) : null;
		if (arraysEqual(values, ref.layoutPresets)) {
			rep.setCell(contract, "core", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "core", "DRIFT");
			rep.emit(
				rule,
				"core",
				PATHS.coreDocument,
				blk?.line ?? 1,
				`Core LayoutPreset mismatch vs v2.5: ${arrayDiffSummary(ref.layoutPresets, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const blk = src && extractBraceBlock(src, /pub\s+fn\s+cam_preset_to_core\b/);
		const values = blk
			? [...blk.body.matchAll(/LayoutPreset::([A-Z][A-Za-z0-9_]*)\s*=>/g)].map((m) =>
					camelToKebab(m[1]),
				)
			: null;
		if (arraysEqual(values, ref.layoutPresets)) {
			rep.setCell(contract, "windows", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "windows", "DRIFT");
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				blk?.line ?? 1,
				`Windows cam_preset_to_core mismatch vs v2.5: ${arrayDiffSummary(ref.layoutPresets, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const values = src
			? [...src.matchAll(/\(LayoutPreset::[A-Za-z0-9_]+,\s*"([a-z-]+)"\)/g)].map((m) => m[1])
			: null;
		if (arraysEqual(values, ref.layoutPresets)) {
			rep.setCell(contract, "linux", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "linux", "DRIFT");
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				1,
				`Linux layout preset list mismatch vs v2.5: ${arrayDiffSummary(ref.layoutPresets, values)}.`,
				"mismatch",
			);
		}
	}

	if (shouldCheck(opts, "macos")) {
		const src = readFileOrNull(root, PATHS.macModels);
		const blk = src && extractBraceBlock(src, /public\s+enum\s+LayoutPresetModel\b/);
		const values = blk ? extractSwiftCases(blk.body).map((c) => c.raw) : null;
		if (arraysEqual(values, ref.layoutPresets)) {
			rep.setCell(contract, "macos", `OK (${values.length})`);
		} else {
			rep.setCell(contract, "macos", "DRIFT");
			rep.emit(
				rule,
				"macos",
				PATHS.macModels,
				blk?.line ?? 1,
				`macOS LayoutPresetModel mismatch vs v2.5: ${arrayDiffSummary(ref.layoutPresets, values)}.`,
				"mismatch",
			);
		}
	}
}

function checkAnimationModes(root, ref, opts, rep) {
	const rule = "animation-modes";
	const contract = "4 animation modes";
	const expectedSet = new Set(ref.wallpaperMotions);

	const checkSet = (plat, file, line, found) => {
		const unique = [...new Set(found)];
		const ok = unique.length === expectedSet.size && unique.every((v) => expectedSet.has(v));
		if (ok) {
			rep.setCell(contract, plat, `OK (${unique.length})`);
		} else {
			rep.setCell(contract, plat, `DRIFT (${unique.length}/${expectedSet.size})`);
			rep.emit(
				rule,
				plat,
				file,
				line,
				`${plat} wallpaper animation modes mismatch vs v2.5: ${arrayDiffSummary(ref.wallpaperMotions, unique)}.`,
				"mismatch",
			);
		}
	};

	if (shouldCheck(opts, "core")) {
		const src = readFileOrNull(root, PATHS.coreScene);
		const blk = src && extractBraceBlock(src, /pub\s+enum\s+WallpaperMotion\b/);
		const values = blk ? extractRustEnumVariants(blk.body).map((v) => v.toLowerCase()) : [];
		checkSet("core", PATHS.coreScene, blk?.line ?? 1, values);
	}

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const values = [];
		if (src) {
			if (/WallpaperMotionKind::None/.test(src)) values.push("none");
			if (/WallpaperMotionKind::Drift\s*=>\s*"drift"/.test(src)) values.push("drift");
			if (/WallpaperMotionKind::Aurora\s*=>\s*"aurora"/.test(src)) values.push("aurora");
			if (/WallpaperMotionKind::Waves\s*=>\s*"waves"/.test(src)) values.push("waves");
		}
		checkSet("windows", PATHS.winUiModel, 1, values);
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxUiState);
		const values = [];
		if (src) {
			if (/WallpaperMotionKind::None/.test(src)) values.push("none");
			if (/WallpaperMotionKind::Drift\s*=>\s*"drift"/.test(src)) values.push("drift");
			if (/WallpaperMotionKind::Aurora\s*=>\s*"aurora"/.test(src)) values.push("aurora");
			if (/WallpaperMotionKind::Waves\s*=>\s*"waves"/.test(src)) values.push("waves");
		}
		checkSet("linux", PATHS.linuxUiState, 1, values);
	}

	if (shouldCheck(opts, "macos")) {
		const src = readFileOrNull(root, PATHS.macModels);
		const blk = src && extractBraceBlock(src, /public\s+enum\s+BackgroundMotion\b/);
		const values = blk ? extractSwiftCases(blk.body).map((c) => c.raw.toLowerCase()) : [];
		checkSet("macos", PATHS.macModels, blk?.line ?? 1, values);
	}
}

function checkRotationPresets(root, opts, rep) {
	const rule = "rotation-3d-presets";
	const contract = "3D rotation (incl. orbit)";

	const checkHasAll = (plat, file, found, requireNone = false) => {
		const missing = CANONICAL_ROTATION_PRESETS.filter((p) => !found.includes(p));
		const hasNone = !requireNone || found.includes("none");
		if (missing.length === 0 && hasNone) {
			rep.setCell(contract, plat, `OK (${found.length})`);
		} else {
			rep.setCell(contract, plat, "DRIFT");
			rep.emit(
				rule,
				plat,
				file,
				1,
				`${plat} 3D rotation presets missing: [${missing.join(", ")}]${hasNone ? "" : " (missing 'none' reset option)"}.`,
				"mismatch",
			);
		}
	};

	if (shouldCheck(opts, "core")) {
		const src = readFileOrNull(root, PATHS.coreDocument);
		const blk = src && extractBraceBlock(src, /pub\s+enum\s+Rotation3DPreset\b/);
		const values = blk ? extractRustEnumVariants(blk.body).map((v) => v.toLowerCase()) : [];
		checkHasAll("core", PATHS.coreDocument, values, false);
	}

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winInspectorLayout);
		const found = [];
		if (src) {
			if (/\(\s*"none"\s*,|None\s*=>\s*"(None|Off|Flat|Standard)"/i.test(src)) found.push("none");
			if (/Rotation3DPreset::Left/.test(src)) found.push("left");
			if (/Rotation3DPreset::Right/.test(src)) found.push("right");
			if (/Rotation3DPreset::Orbit/.test(src)) found.push("orbit");
		}
		checkHasAll("windows", PATHS.winInspectorLayout, found, true);
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const found = [];
		if (src) {
			if (/None\s*,\s*[\r\n]*\s*cat\.t_or|set_rotation_preset|None\s*=>/.test(src))
				found.push("none");
			if (/Rotation3DPreset::Left/.test(src)) found.push("left");
			if (/Rotation3DPreset::Right/.test(src)) found.push("right");
			if (/Rotation3DPreset::Orbit/.test(src)) found.push("orbit");
		}
		checkHasAll("linux", PATHS.linuxInspector, found, true);
	}

	if (shouldCheck(opts, "macos")) {
		const src = readFileOrNull(root, PATHS.macHelpers);
		const blk =
			src &&
			extractBraceBlock(src, /enum\s+(?:Zoom3DTiltPreset|[A-Za-z0-9_]*Rotation[A-Za-z0-9_]*)\b/);
		const rawCases = blk ? extractSwiftCases(blk.body).map((c) => c.name.toLowerCase()) : [];
		// `Zoom3DTiltPreset.off` maps to serialized `nil` ("none" / flat camera).
		const values = rawCases.map((c) => (c === "off" ? "none" : c));
		checkHasAll("macos", PATHS.macHelpers, values, true);
	}
}

function checkCameraShape(root, opts, rep) {
	const rule = "camera-shape";
	const contract = "Camera shape (square/orig)";

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const bad =
			src &&
			/CamMaskShape::(Circle|Rounded)\b|"webcamMaskShape",\s*serde_json::json!\("(circle|rounded)"\)/.exec(
				src,
			);
		const hasSquare = src ? /CamMaskShape::Square\s*=>\s*"square"/.test(src) : false;
		const hasRect = src ? /CamMaskShape::Rectangle\s*=>\s*"rectangle"/.test(src) : false;
		if (!bad && hasSquare && hasRect) {
			rep.setCell(contract, "windows", "OK (sq/rect)");
		} else {
			rep.setCell(contract, "windows", "DRIFT");
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				bad ? lineNumberAt(src, bad.index ?? 0) : 1,
				bad
					? `Windows uses outdated camera shape \`${bad[0]}\` (expected square/rectangle).`
					: "Windows missing canonical CamMaskShape::Square / Rectangle mapping.",
				"legacy-circle-or-rounded",
			);
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const noComments = src ? stripLineAndBlockComments(src) : "";
		const bad = /"webcamMaskShape"[^;]{0,80}"(circle|rounded)"/i.exec(noComments);
		const hasSq = /"square"/.test(noComments);
		const hasOrig = /"rectangle"|"original"/.test(noComments);
		if (!bad && hasSq && hasOrig) {
			rep.setCell(contract, "linux", "OK (sq/orig)");
		} else {
			rep.setCell(contract, "linux", "DRIFT");
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				bad ? lineNumberAt(noComments, bad.index ?? 0) : 1,
				bad
					? `Linux writes outdated webcamMaskShape value \`${bad[1]}\` (expected square/rectangle).`
					: "Linux missing canonical square/original camera shape options.",
				"legacy-circle-or-rounded",
			);
		}
	}

	if (shouldCheck(opts, "macos")) {
		const modelsSrc = readFileOrNull(root, PATHS.macModels);
		const inspectorSrc = readFileOrNull(root, PATHS.macInspector);
		const blk = modelsSrc && extractBraceBlock(modelsSrc, /public\s+enum\s+WebcamShape\b/);
		const legacyCases = blk
			? extractSwiftCases(blk.body)
					.map((c) => c.name.toLowerCase())
					.filter((n) => n === "circle" || n === "rounded")
			: [];
		const inspectorNoComments = inspectorSrc ? stripLineAndBlockComments(inspectorSrc) : "";
		const uiLegacyMatch = /WebcamShape\.(circle|rounded)\b/.exec(inspectorNoComments);

		let ok = true;
		if (legacyCases.length > 0) {
			ok = false;
			rep.emit(
				rule,
				"macos",
				PATHS.macModels,
				blk?.line ?? 1,
				`macOS WebcamShape declares outdated case(s) [${legacyCases.join(", ")}] — use canonical WebcamMaskProportion (square | rectangle/original).`,
				"legacy-circle-or-rounded",
			);
		}
		if (uiLegacyMatch) {
			ok = false;
			rep.emit(
				rule,
				"macos",
				PATHS.macInspector,
				lineNumberAt(inspectorNoComments, uiLegacyMatch.index ?? 0),
				`macOS FloatingInspectorView renders outdated \`${uiLegacyMatch[0]}\` picker instead of Square / Original.`,
				"ui-uses-legacy-shapes",
			);
		}
		rep.setCell(contract, "macos", ok ? "OK (sq/rect)" : "BASE (circle/rnd)");
	}
}

function checkVoiceEnhanceDsp(root, opts, rep) {
	const rule = "voice-enhance-dsp";
	const contract = "Voice Enhance (85/1.496)";

	const targets = [
		{
			plat: "core",
			file: PATHS.coreAudioDsp,
			hpfRe: /VOICE_ENHANCE_HPF_HZ\s*:\s*f32\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
			boostRe: /VOICE_ENHANCE_BOOST\s*:\s*f32\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
		},
		{
			plat: "windows",
			file: PATHS.winAudioWasapi,
			hpfRe: /TAU\s*\*\s*([0-9]+(?:\.[0-9]+)?)/,
			boostRe: /BOOST\s*:\s*f32\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
		},
		{
			plat: "linux",
			file: PATHS.linuxAudio,
			hpfRe: /VOICE_ENHANCE_HPF_HZ\s*:\s*f32\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
			boostRe: /VOICE_ENHANCE_BOOST\s*:\s*f32\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
		},
		{
			plat: "macos",
			file: PATHS.macAudio,
			hpfRe: /highPassCutoffHz\s*:\s*Double\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
			boostRe: /gainLinear\s*:\s*Float\s*=\s*([0-9]+(?:\.[0-9]+)?)/,
		},
	];

	for (const t of targets) {
		if (!shouldCheck(opts, t.plat)) continue;
		const src = readFileOrNull(root, t.file);
		if (!src) {
			rep.setCell(contract, t.plat, "MISSING");
			rep.emit(rule, t.plat, t.file, 1, `Missing file ${t.file}`, "missing-file");
			continue;
		}
		const hm = src.match(t.hpfRe);
		const bm = src.match(t.boostRe);
		const hpf = hm ? Number(hm[1]) : null;
		const boost = bm ? Number(bm[1]) : null;
		const delegatesCoreSsot =
			t.plat !== "core" && /openscreen_core::audio_dsp::VoiceEnhanceDsp/.test(src);
		const ok =
			delegatesCoreSsot ||
			(hpf !== null &&
				boost !== null &&
				Math.abs(hpf - CANONICAL_VOICE_ENHANCE.hpfHz) < 1e-3 &&
				Math.abs(boost - CANONICAL_VOICE_ENHANCE.boost) < 1e-3);
		if (ok) {
			rep.setCell(
				contract,
				t.plat,
				delegatesCoreSsot ? "OK (core SSOT)" : `OK (${hpf}/${boost})`,
			);
		} else {
			rep.setCell(contract, t.plat, `DRIFT (${hpf ?? "?"}/${boost ?? "?"})`);
			rep.emit(
				rule,
				t.plat,
				t.file,
				hm ? lineNumberAt(src, hm.index ?? 0) : 1,
				`Voice Enhance DSP constants drift: got HPF=${hpf ?? "missing"} Hz, boost=${boost ?? "missing"} (expected ${CANONICAL_VOICE_ENHANCE.hpfHz} Hz, ${CANONICAL_VOICE_ENHANCE.boost}).`,
				"mismatch",
			);
		}
	}
}

function checkOneColorGradient(root, ref, opts, rep) {
	const rule = "one-color-gradient";
	const contract = "oneColorGradient params";
	const p = ref.oneColorParams;

	if (shouldCheck(opts, "windows")) {
		const src = readFileOrNull(root, PATHS.winUiModel);
		const blk = src && extractBraceBlock(src, /pub\s+fn\s+one_color_gradient\b/);
		if (!blk) {
			rep.setCell(contract, "windows", "MISSING");
			rep.emit(
				rule,
				"windows",
				PATHS.winUiModel,
				1,
				"Missing `pub fn one_color_gradient` in Windows ui_model.rs.",
				"missing-definition",
			);
		} else {
			const angle = Number(blk.body.match(/ANGLE_DEG\s*:\s*i32\s*=\s*([0-9]+)/)?.[1]);
			const lMin = Number(blk.body.match(/L_MIN\s*:\s*f32\s*=\s*([0-9.]+)/)?.[1]);
			const lMax = Number(blk.body.match(/L_MAX\s*:\s*f32\s*=\s*([0-9.]+)/)?.[1]);
			const hue = Number(blk.body.match(/HUE_TURN\s*:\s*f32\s*=\s*([0-9.]+)/)?.[1]);
			const step = Number(blk.body.match(/LIGHTNESS_STEP\s*:\s*f32\s*=\s*([0-9.]+)/)?.[1]);
			const ok =
				angle === p.angleDeg &&
				lMin === p.lMin &&
				lMax === p.lMax &&
				hue === p.hueTurn &&
				step === p.lightnessStep;
			if (ok) {
				rep.setCell(contract, "windows", `OK (${angle}/${lMin}-${lMax}/${hue}/${step})`);
			} else {
				rep.setCell(contract, "windows", "DRIFT");
				rep.emit(
					rule,
					"windows",
					PATHS.winUiModel,
					blk.line,
					`Windows one_color_gradient params drift: got (${angle}, ${lMin}, ${lMax}, ${hue}, ${step}), expected (${p.angleDeg}, ${p.lMin}, ${p.lMax}, ${p.hueTurn}, ${p.lightnessStep}).`,
					"mismatch",
				);
			}
		}
	}

	if (shouldCheck(opts, "linux")) {
		const src = readFileOrNull(root, PATHS.linuxInspector);
		const blk = src && extractBraceBlock(src, /fn\s+one_color_gradient\b/);
		if (!blk) {
			rep.setCell(contract, "linux", "BASE (missing fn)");
			const call = src?.match(/one_color_gradient\s*\(/);
			rep.emit(
				rule,
				"linux",
				PATHS.linuxInspector,
				call ? lineNumberAt(src, call.index ?? 0) : 1,
				"Linux inspector.rs calls `one_color_gradient(...)` but no definition exists in native/linux or openscreen-core/openscreen-app.",
				"missing-definition",
			);
		} else {
			const hasAll = [p.angleDeg, p.lMin, p.lMax, p.hueTurn, p.lightnessStep].every((v) =>
				new RegExp(`\\b${v}(?:\\.0)?\\b`).test(blk.body),
			);
			rep.setCell(contract, "linux", hasAll ? "OK" : "DRIFT");
			if (!hasAll) {
				rep.emit(
					rule,
					"linux",
					PATHS.linuxInspector,
					blk.line,
					`Linux one_color_gradient missing one or more expected constants (${p.angleDeg}, ${p.lMin}, ${p.lMax}, ${p.hueTurn}, ${p.lightnessStep}).`,
					"mismatch",
				);
			}
		}
	}

	if (shouldCheck(opts, "macos")) {
		const src = readFileOrNull(root, PATHS.macHelpers);
		const blk = src && extractBraceBlock(src, /public\s+static\s+func\s+oneColorGradient\b/);
		if (!blk) {
			rep.setCell(contract, "macos", "MISSING");
			rep.emit(
				rule,
				"macos",
				PATHS.macHelpers,
				1,
				"Missing `oneColorGradient` in macOS InspectorCaptionsParityHelpers.swift.",
				"missing-definition",
			);
		} else {
			const hasAngle = new RegExp(`linear-gradient\\(${p.angleDeg}deg`).test(blk.body);
			const hasLMin = new RegExp(`\\b${p.lMin}(?:\\.0)?\\b`).test(blk.body);
			const hasLMax = new RegExp(`\\b${p.lMax}(?:\\.0)?\\b`).test(blk.body);
			const hasHue = new RegExp(`\\+\\s*${p.hueTurn}(?:\\.0)?\\b`).test(blk.body);
			const hasStep = new RegExp(`[-+]\\s*${p.lightnessStep}(?:\\.0)?\\b`).test(blk.body);
			const ok = hasAngle && hasLMin && hasLMax && hasHue && hasStep;
			if (ok) {
				rep.setCell(
					contract,
					"macos",
					`OK (${p.angleDeg}/${p.lMin}-${p.lMax}/${p.hueTurn}/${p.lightnessStep})`,
				);
			} else {
				rep.setCell(contract, "macos", "DRIFT");
				rep.emit(
					rule,
					"macos",
					PATHS.macHelpers,
					blk.line,
					`macOS oneColorGradient params drift (expected ${p.angleDeg}, ${p.lMin}, ${p.lMax}, ${p.hueTurn}, ${p.lightnessStep}).`,
					"mismatch",
				);
			}
		}
	}
}

function renderTable(matrix) {
	const rows = [...matrix.values()];
	const cols = [
		{ key: "contract", title: "Contract" },
		{ key: "core", title: "Core" },
		{ key: "windows", title: "Windows" },
		{ key: "linux", title: "Linux" },
		{ key: "macos", title: "macOS" },
	];
	const widths = cols.map((c) =>
		Math.max(c.title.length, ...rows.map((r) => String(r[c.key] ?? "—").length)),
	);
	const fmtRow = (vals) => vals.map((v, i) => String(v).padEnd(widths[i])).join(" | ");
	const sep = widths.map((w) => "-".repeat(w)).join("-+-");
	return [
		fmtRow(cols.map((c) => c.title)),
		sep,
		...rows.map((r) => fmtRow(cols.map((c) => r[c.key]))),
	];
}

function parseArgs(argv) {
	const opts = {
		json: false,
		strict: false,
		report: false,
		useBaseline: true,
		platform: "all",
		root: DEFAULT_ROOT,
		help: false,
	};
	for (const arg of argv) {
		if (arg === "--json") opts.json = true;
		else if (arg === "--strict") opts.strict = true;
		else if (arg === "--report") opts.report = true;
		else if (arg === "--baseline") opts.useBaseline = true;
		else if (arg === "--no-baseline") opts.useBaseline = false;
		else if (arg === "--help" || arg === "-h") opts.help = true;
		else if (arg.startsWith("--platform=")) opts.platform = arg.slice("--platform=".length);
		else if (arg.startsWith("--root=")) opts.root = resolve(arg.slice("--root=".length));
		else {
			console.error(`Unknown argument: ${arg}`);
			process.exit(2);
		}
	}
	if (!["all", "core", "windows", "linux", "macos"].includes(opts.platform)) {
		console.error(
			`Invalid --platform value: ${opts.platform} (expected all|core|windows|linux|macos)`,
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
				"Usage: node scripts/verify-ssot-parity-contracts.mjs [options]",
				"",
				"Options:",
				"  --report                                  Print full cross-OS matrix and findings; always exit 0",
				"  --strict                                  Fail on warnings as well as non-baseline errors",
				"  --baseline / --no-baseline                Treat known pre-Step-4 items as baseline (default: on)",
				"  --json                                    Emit machine-readable JSON report",
				"  --platform=all|core|windows|linux|macos   Limit scan to one platform (default: all)",
				"  --root=<path>                             Override repository root directory",
			].join("\n"),
		);
		process.exit(0);
	}

	const t0 = performance.now();
	const ref = extractV25Reference(opts.root);
	const rep = createReporter(opts);

	checkGradientsCatalog(opts.root, ref, opts, rep);
	checkSolidColorsCatalog(opts.root, ref, opts, rep);
	checkAspectRatioPresets(opts.root, ref, opts, rep);
	checkLayoutPresets(opts.root, ref, opts, rep);
	checkAnimationModes(opts.root, ref, opts, rep);
	checkRotationPresets(opts.root, opts, rep);
	checkCameraShape(opts.root, opts, rep);
	checkVoiceEnhanceDsp(opts.root, opts, rep);
	checkOneColorGradient(opts.root, ref, opts, rep);

	const errors = rep.findings.filter((f) => f.severity === "error");
	const warnings = rep.findings.filter((f) => f.severity === "warning");
	const baseline = rep.findings.filter((f) => f.severity === "baseline");
	const byPlatform = { core: 0, windows: 0, linux: 0, macos: 0 };
	for (const f of rep.findings) {
		byPlatform[f.platform] = (byPlatform[f.platform] ?? 0) + 1;
	}
	const durationMs = Math.round(performance.now() - t0);
	const ok = opts.report || (errors.length === 0 && (!opts.strict || warnings.length === 0));

	if (opts.json) {
		console.log(
			JSON.stringify(
				{
					ok,
					summary: {
						errors: errors.length,
						warnings: warnings.length,
						baseline: baseline.length,
						byPlatform,
						durationMs,
						baselineEnabled: opts.useBaseline,
					},
					matrix: [...rep.matrix.values()],
					findings: rep.findings,
				},
				null,
				2,
			),
		);
	} else {
		if (opts.report || rep.findings.length > 0) {
			console.log(renderTable(rep.matrix).join("\n"));
			console.log("");
		}
		for (const f of rep.findings) {
			const tag =
				f.severity === "error" ? "ERROR   " : f.severity === "baseline" ? "BASELINE" : "WARN    ";
			console.log(`${tag} [${f.rule}] ${f.file}:${f.line} — ${f.message}`);
		}
		if (rep.findings.length > 0) console.log("");
		console.log(
			`verify-ssot-parity-contracts: checked ${rep.matrix.size} contract(s) in ${durationMs}ms — ${errors.length} error(s), ${warnings.length} warning(s), ${baseline.length} baseline (${Object.entries(
				byPlatform,
			)
				.map(([k, v]) => `${k}=${v}`)
				.join(", ")})`,
		);
	}

	process.exit(ok ? 0 : 1);
}

main();
