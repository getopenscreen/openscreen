#!/usr/bin/env node
/**
 * Validates that all locale translation files have identical key structures.
 * Compares all locale folders (except en) against the en baseline for every namespace,
 * and checks that every literal key the code in src/ asks for exists in en.
 *
 * Usage: node scripts/i18n-check.mjs
 */
import fs from "node:fs";
import path from "node:path";
import { objectBody, stripJson5Comments } from "./macos-floor.mjs";

const LOCALES_DIR = path.resolve("src/i18n/locales");
const BASE_LOCALE = "en";

// Compare names, not occurrences: a translation can reorder or repeat a value.
// Keep i18next's formatter and unescaped interpolation syntax out of the name.
function variables(text) {
	return new Set(
		Array.from(text.matchAll(/{{\s*-?\s*([^{}]+?)\s*}}/g), (match) =>
			match[1].split(",")[0].trim(),
		),
	);
}

// These singular translations express "one" in words. Only allow omitting
// count here; an unknown variable is still an error.
const implicitOne = new Set([
	"ar/settings.effects.fitClipOne",
	"pl/timeline.toolbar.addedAutoZoom",
]);

function messages(obj, prefix = "", result = new Map()) {
	for (const [key, value] of Object.entries(obj)) {
		const fullKey = prefix ? `${prefix}.${key}` : key;
		if (value && typeof value === "object" && !Array.isArray(value)) {
			messages(value, fullKey, result);
		} else {
			result.set(fullKey, value);
		}
	}
	return result;
}

let hasErrors = false;

const baseDir = path.join(LOCALES_DIR, BASE_LOCALE);
const namespaces = fs
	.readdirSync(baseDir)
	.filter((f) => f.endsWith(".json"))
	.map((f) => f.replace(".json", ""));

const compareLocales = fs
	.readdirSync(LOCALES_DIR, { withFileTypes: true })
	.filter((entry) => entry.isDirectory())
	.map((entry) => entry.name)
	.filter((locale) => locale !== BASE_LOCALE)
	.sort((a, b) => a.localeCompare(b));

for (const namespace of namespaces) {
	const basePath = path.join(baseDir, `${namespace}.json`);
	const baseData = JSON.parse(fs.readFileSync(basePath, "utf-8"));
	const reference = messages(baseData);

	for (const locale of compareLocales) {
		const localePath = path.join(LOCALES_DIR, locale, `${namespace}.json`);

		if (!fs.existsSync(localePath)) {
			console.error(`MISSING: ${locale}/${namespace}.json does not exist`);
			hasErrors = true;
			continue;
		}

		const localeData = JSON.parse(fs.readFileSync(localePath, "utf-8"));
		const translated = messages(localeData);

		const missing = [...reference.keys()].filter((k) => !translated.has(k)).sort();
		const extra = [...translated.keys()].filter((k) => !reference.has(k)).sort();

		for (const [key, source] of reference) {
			if (!translated.has(key)) continue;
			const value = translated.get(key);
			const location = `${locale}/${namespace}.${key}`;
			if (typeof source !== "string" || typeof value !== "string") {
				console.error(`Expected string at ${location} in both en and ${locale}`);
				hasErrors = true;
				continue;
			}
			const expected = variables(source);
			const actual = variables(value);
			const absent = [...expected].filter(
				(name) => !actual.has(name) && !(name === "count" && implicitOne.has(location)),
			);
			const unknown = [...actual].filter((name) => !expected.has(name));
			if (absent.length || unknown.length) {
				const details = [];
				if (absent.length) details.push(`missing ${absent.join(", ")}`);
				if (unknown.length) details.push(`unexpected ${unknown.join(", ")}`);
				console.error(`Interpolation mismatch at ${location}: ${details.join("; ")}`);
				hasErrors = true;
			}
		}

		if (missing.length > 0) {
			console.error(`MISSING in ${locale}/${namespace}.json:`);
			for (const key of missing) {
				console.error(`  - ${key}`);
			}
			hasErrors = true;
		}

		if (extra.length > 0) {
			console.error(`EXTRA in ${locale}/${namespace}.json:`);
			for (const key of extra) {
				console.error(`  + ${key}`);
			}
			hasErrors = true;
		}
	}
}

// Validate that SUPPORTED_LOCALES (src/i18n/config.ts), appx.languages, and
// electronLanguages (electron-builder.json5) all agree on the supported locales.
function readSupportedLocales() {
	const configContent = fs.readFileSync(path.resolve("src/i18n/config.ts"), "utf-8");
	const match = configContent.match(/SUPPORTED_LOCALES\s*=\s*\[([\s\S]*?)\]\s*as\s*const/);
	if (!match) throw new Error("Could not find SUPPORTED_LOCALES in src/i18n/config.ts");
	return match[1]
		.split(",")
		.map((s) => s.trim().replace(/^["']|["']$/g, ""))
		.filter(Boolean);
}

function readBuilderLanguages() {
	const content = fs.readFileSync(path.resolve("electron-builder.json5"), "utf-8");
	const stripped = stripJson5Comments(content);

	const electronLanguagesMatch = stripped.match(/"electronLanguages"\s*:\s*\[([\s\S]*?)\]/);
	if (!electronLanguagesMatch)
		throw new Error("Could not find electronLanguages in electron-builder.json5");
	const electronLanguages = electronLanguagesMatch[1]
		.split(",")
		.map((s) => s.trim().replace(/^["']|["']$/g, ""))
		.filter(Boolean);

	const appxBlock = objectBody(stripped, "appx");
	if (!appxBlock) throw new Error("Could not find appx block in electron-builder.json5");
	const appxLanguagesMatch = appxBlock.match(/"languages"\s*:\s*\[([\s\S]*?)\]/);
	if (!appxLanguagesMatch)
		throw new Error("Could not find appx.languages in electron-builder.json5");
	const appxLanguages = appxLanguagesMatch[1]
		.split(",")
		.map((s) => s.trim().replace(/^["']|["']$/g, ""))
		.filter(Boolean);

	return { electronLanguages, appxLanguages };
}

const supportedLocales = readSupportedLocales();
const { electronLanguages, appxLanguages } = readBuilderLanguages();

// 1. Check all disk locales in src/i18n/locales match SUPPORTED_LOCALES
const diskLocales = [BASE_LOCALE, ...compareLocales].sort();
const sortedSupported = [...supportedLocales].sort();

const missingOnDisk = sortedSupported.filter((l) => !diskLocales.includes(l));
const extraOnDisk = diskLocales.filter((l) => !sortedSupported.includes(l));

if (missingOnDisk.length > 0) {
	console.error(
		`MISSING on disk (declared in SUPPORTED_LOCALES but no folder in src/i18n/locales): ${missingOnDisk.join(", ")}`,
	);
	hasErrors = true;
}
if (extraOnDisk.length > 0) {
	console.error(
		`EXTRA on disk (folder in src/i18n/locales but missing in SUPPORTED_LOCALES): ${extraOnDisk.join(", ")}`,
	);
	hasErrors = true;
}

// Packaging requirements differ across distribution channels:
// - Microsoft Store (AppX) requires BCP-47 tags (en-US, fr-FR)
// - Chromium pak files use bare tags for ja/ko (ja.pak, ko.pak) and hyphens (zh-CN, pt-BR)
// - macOS .lproj folders require underscore variants (zh_CN, pt_BR, zh_TW)
// Any locale not in this table defaults to its bare tag for both channels.
const LOCALE_PACKAGING_OVERRIDES = {
	en: { appx: "en-US", electron: ["en-US"] },
	fr: { appx: "fr-FR", electron: ["fr"] },
	"ja-JP": { appx: "ja-JP", electron: ["ja"] },
	"ko-KR": { appx: "ko-KR", electron: ["ko"] },
	"pt-BR": { appx: "pt-BR", electron: ["pt-BR", "pt_BR"] },
	"zh-CN": { appx: "zh-CN", electron: ["zh-CN", "zh_CN"] },
	"zh-TW": { appx: "zh-TW", electron: ["zh-TW", "zh_TW"] },
};

function getPackagingTags(locale) {
	return LOCALE_PACKAGING_OVERRIDES[locale] ?? { appx: locale, electron: [locale] };
}

function assertListsMatch(actual, expected, label) {
	for (const tag of expected) {
		if (!actual.includes(tag)) {
			console.error(`MISSING in electron-builder.json5 ${label}: "${tag}"`);
			hasErrors = true;
		}
	}
	for (const tag of actual) {
		if (!expected.includes(tag)) {
			console.error(
				`EXTRA in electron-builder.json5 ${label}: "${tag}" (not in SUPPORTED_LOCALES)`,
			);
			hasErrors = true;
		}
	}
}

// 2. Check appx.languages matches SUPPORTED_LOCALES
const expectedAppxLanguages = supportedLocales.map((l) => getPackagingTags(l).appx);
assertListsMatch(appxLanguages, expectedAppxLanguages, "appx.languages");

// 3. Check electronLanguages matches SUPPORTED_LOCALES
const expectedElectronLanguages = supportedLocales.flatMap((l) => getPackagingTags(l).electron);
assertListsMatch(electronLanguages, expectedElectronLanguages, "electronLanguages");

// 4. Check every literal key the renderer calls exists in en. Everything above compares
// files with each other, so a t("rec.selectSource") that no locale defines passes it.
// On a miss, translate() (src/i18n/loader.ts) renders the raw "editor.rec.selectSource"
// marker, and component tests mock t to echo the key, so nothing else catches it either.
// A key counts when it resolves to a string (or to i18next's _one/_other plural forms) in the
// namespace of the translator that asks for it: the nearest `const <name> = useScopedT("ns")`
// above the call, since one file often holds several components binding the same name to
// different namespaces. A name the file binds only further down counts against every namespace
// it binds; one it never binds (a prop, a parameter) against every namespace the file scopes.
// Dynamic keys (template literals, variables) can't be read statically and are skipped.
const SRC_DIR = path.resolve("src");
const baseByNamespace = Object.fromEntries(
	namespaces.map((ns) => [
		ns,
		JSON.parse(fs.readFileSync(path.join(baseDir, `${ns}.json`), "utf-8")),
	]),
);

function resolvesToString(tree, key) {
	const parts = key.split(".");
	const leaf = parts.pop();
	let node = tree;
	for (const part of parts) {
		node = node?.[part];
		if (!node || typeof node !== "object") return false;
	}
	return [leaf, `${leaf}_one`, `${leaf}_other`].some((k) => typeof node[k] === "string");
}

let checkedKeyCount = 0;
const sourceFiles = fs
	.readdirSync(SRC_DIR, { recursive: true })
	.filter((file) => /\.tsx?$/.test(file) && !/\.test\./.test(file));
for (const file of sourceFiles) {
	const source = fs.readFileSync(path.join(SRC_DIR, file), "utf-8");
	const scopes = [
		...new Set([...source.matchAll(/useScopedT\(\s*"(\w+)"\s*\)/g)].map((m) => m[1])),
	];
	if (scopes.length === 0) continue;
	const bindings = [
		...source.matchAll(/\b(?:const|let|var)\s+(\w+)\s*=\s*useScopedT\(\s*"(\w+)"\s*\)/g),
	].map((m) => ({ name: m[1], ns: m[2], at: m.index }));
	// A callee is a translator when the file binds it to useScopedT, or when it is named like
	// one handed in as a prop or parameter: `t`, or `t` plus a capital (`tCommon`). Any other
	// name starting with a t, like `tierOutputDims("source")`, is not a translation call.
	const bound = new Set(bindings.map((b) => b.name));
	const isTranslator = (callee) => bound.has(callee) || /^t(?:[A-Z]\w*)?$/.test(callee);
	for (const match of source.matchAll(/\b([A-Za-z_]\w*)\(\s*"([\w.-]+)"/g)) {
		const [, callee, key] = match;
		if (!isTranslator(callee)) continue;
		checkedKeyCount++;
		const own = bindings.filter((b) => b.name === callee);
		const nearest = own.filter((b) => b.at < match.index).at(-1);
		const candidates = nearest ? [nearest.ns] : own.length > 0 ? own.map((b) => b.ns) : scopes;
		if (
			candidates.some((ns) => baseByNamespace[ns] && resolvesToString(baseByNamespace[ns], key))
		) {
			continue;
		}
		const line = source.slice(0, match.index).split("\n").length;
		const where = path.join("src", file).split(path.sep).join("/");
		const tried = [...new Set(candidates)].join(", ");
		console.error(`MISSING in ${BASE_LOCALE}: ${where}:${line} ${callee}("${key}") [${tried}]`);
		hasErrors = true;
	}
}

if (hasErrors) {
	console.error(
		"\ni18n check FAILED — translation files, keys used in src/ or packaging locale lists are out of sync.",
	);
	process.exit(1);
} else {
	console.log(
		`i18n check PASSED — all ${compareLocales.length} locales match ${BASE_LOCALE} across ${namespaces.length} namespaces, all ${checkedKeyCount} literal keys in src/ resolve in ${BASE_LOCALE}, and all ${supportedLocales.length} SUPPORTED_LOCALES align with appx.languages and electronLanguages.`,
	);
}
