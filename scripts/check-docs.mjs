#!/usr/bin/env node
// Docs lint: relative links resolve, no legacy identifiers are presented as
// current, and every expected file is real.
// ponytail: three regex passes over ~40 files, no deps. Run: node scripts/check-docs.mjs
import { readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "..");
const DOCS = join(ROOT, "technical-documentation");

// `.harness/` is prose too, and it rots the same way — it just had no checker.
// `.harness/docs/git-workflow.md` described the release-branch naming that #90
// had already replaced, and `.harness/memory/MEMORY.md` repeated it, for a
// month, while the same fact stayed correct under technical-documentation/
// because this script was watching that tree and not this one. Every file here
// is loaded into agent runs, so a stale one is worse than a stale page nobody
// opens. Only REQUIRED (the "expected file is real" pass) stays docs-only.
const TREES = [DOCS, join(ROOT, ".harness")];

// Names of components, docs, or conventions that no longer exist on this branch.
// A doc may only mention them inside a "removed / superseded" note, which lives
// in decisions.md.
const LEGACY = [
	"TimelinePane",
	"RightPanelStack",
	"Bottombar",
	"Titlebar",
	"TranscriptEditor",
	"BackgroundPane",
	"LeftRail",
	"MediaPane",
	"SourceTranscriptModal",
	"ai-edition-roadmap",
	"ai-edition-collision-analysis",
	"openscreen-inventory",
	"axcut-inventory",
	"main-vs-ai-edition",
	"ai-edition-remediation",
	"v4-design-parity",
	"stt-whispercpp-migration-plan",
	"stt-whispercpp-dtw-poc-plan",
	"rendering-architecture.md",
	"timeline-coordinate-refactor",
	"cursor-feature-inventory",
	"provider-parity-plan",
	"github-actions-workflows",
	"ux-ui-spec",
];

// Pre-#90 release-branch naming. One branch per *stable* version now
// (`release/vX.Y.Z`), created at rc.1 and reused, because prerelease.yml and
// promote.yml have to resolve the same ref; a doc that reintroduces the
// suffixed name sends a maintainer to a branch nothing ever creates.
//
// A LEGACY substring entry is not enough here: the rot used BOTH spellings, and
// the one that mattered was the concrete `release/v1.5.0-rc.1` sitting in a
// copy-pasteable shell block, not the `release/vX.Y.Z-rc.N` placeholder in the
// prose. Someone restoring that block from git history would have passed the
// lint. Matches the branch form only — the RC *tags* (`v1.6.0-rc.1`, no
// `release/` prefix) are current and appear in the v1.6.0 postmortem.
const RETIRED_BRANCH = /release\/v(?:X\.Y\.Z|\d+\.\d+\.\d+)-(?:rc|beta|alpha)\.(?:N|\d+)/g;
const LEGACY_ALLOWED = new Set(["technical-documentation/architecture/decisions.md"]);

const REQUIRED = [
	"README.md",
	"architecture/overview.md",
	"architecture/document-model.md",
	"architecture/timeline-model.md",
	"architecture/editor-shell.md",
	"architecture/preview.md",
	"architecture/native-compositor.md",
	"architecture/export-pipeline.md",
	"architecture/recording.md",
	"architecture/native-bridge.md",
	"architecture/transcription-and-captions.md",
	"architecture/ai-agent.md",
	"architecture/llm-providers.md",
	"architecture/cursor.md",
	"architecture/decisions.md",
	"engineering/rendering-performance.md",
	"engineering/build-and-packaging.md",
	"engineering/ci-workflows.md",
	"engineering/release-and-secrets.md",
	"testing/writing-tests.md",
	"testing/manual-e2e-checklist.md",
	"testing/native-cursor-diagnostics.md",
];

// Ignore examples in fenced blocks while preserving line numbers.
function prose(text) {
	let fence;
	return text.split(/\r?\n/).map((line) => {
		const marker = line.match(/^ {0,3}(`{3,}|~{3,})(.*)$/);
		if (fence) {
			if (marker && marker[1].startsWith(fence) && !marker[2].trim()) fence = undefined;
			return "";
		}
		if (marker && !(marker[1][0] === "`" && marker[2].includes("`"))) {
			fence = marker[1];
			return "";
		}
		return line;
	});
}

// GitHub-style fragments for the ATX headings used in the handbook.
// Reserve generated suffixes too (a second "Run" can collide with "Run-1").
const anchors = new Map();
function anchorsFor(file) {
	if (anchors.has(file)) return anchors.get(file);
	const ids = new Set();
	for (const line of prose(readFileSync(file, "utf8"))) {
		const heading = line.match(/^ {0,3}#{1,6}\s+(.+)/);
		if (!heading) continue;
		const slug = heading[1]
			.replace(/\s+#+\s*$/, "")
			.trim()
			.toLowerCase()
			.replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
			.replace(/(?<![\p{L}\p{N}_])(_{1,2})(\S(?:.*?\S)?)\1(?![\p{L}\p{N}_])/gu, "$2")
			.replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "")
			.replaceAll(" ", "-");
		let id = slug;
		for (let suffix = 1; ids.has(id); suffix++) id = slug + "-" + suffix;
		ids.add(id);
	}
	anchors.set(file, ids);
	return ids;
}

function walk(dir) {
	const out = [];
	for (const entry of readdirSync(dir, { withFileTypes: true })) {
		if (entry.name === "_harvest") continue;
		const full = join(dir, entry.name);
		if (entry.isDirectory()) out.push(...walk(full));
		else if (entry.name.endsWith(".md")) out.push(full);
	}
	return out;
}

const errors = [];
const available = TREES.flatMap(walk);
const requested = new Set();
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
	const arg = args[i];
	const list = arg === "--only" ? args[++i] : arg.startsWith("--only=") ? arg.slice(7) : null;
	if (!list) {
		errors.push("expected --only=a.md,b.md or --only a.md,b.md");
		continue;
	}
	for (const item of list.split(",")) {
		const file = resolve(ROOT, item.trim().replaceAll("\\", "/"));
		if (!available.includes(file))
			errors.push("unknown documentation file: " + (item || "(empty)"));
		else requested.add(file);
	}
}
const files = args.length ? [...requested] : available;
const owned = (rel) => !args.length || requested.has(resolve(ROOT, rel));

for (const abs of REQUIRED) {
	const rel = `technical-documentation/${abs}`;
	if (!owned(rel)) continue;
	const full = join(DOCS, abs);
	let lines = -1;
	try {
		lines = readFileSync(full, "utf8").split("\n").length;
	} catch {
		errors.push(`missing: ${rel}`);
		continue;
	}
	if (lines < 30) errors.push(`stub (${lines} lines): ${rel}`);
}

for (const file of files) {
	const rel = relative(ROOT, file).replaceAll("\\", "/");
	if (!owned(rel)) continue;
	const text = readFileSync(file, "utf8");

	for (const [index, line] of prose(text).entries()) {
		const links = line.replace(/\\[\\`]/g, "").replace(/(`+)(.+?)\1/g, "");
		for (const [, target] of links.matchAll(/\]\(([^\s)]+)/g)) {
			if (/^(?:https?:|mailto:|\/\/)/i.test(target)) continue;
			const [pathname, fragment] = target.split(/#(.*)/, 2);
			const where = rel + ":" + (index + 1);
			let resolved, anchor;
			try {
				resolved = pathname
					? resolve(dirname(file), decodeURIComponent(pathname).replace(/:\d+$/, ""))
					: file;
				anchor = decodeURIComponent(fragment ?? "");
			} catch {
				errors.push(where + ": invalid link encoding → " + target);
				continue;
			}
			try {
				const info = statSync(resolved);
				if (
					anchor &&
					resolved.endsWith(".md") &&
					info.isFile() &&
					!anchorsFor(resolved).has(anchor)
				) {
					errors.push(where + ": missing heading → " + target);
				}
			} catch {
				// Scoped runs tolerate links to docs another task still owes.
				const pending = relative(DOCS, resolved).replaceAll("\\", "/");
				if (args.length && REQUIRED.includes(pending)) continue;
				errors.push(where + ": broken link → " + target);
			}
		}
	}

	// No stale `docs/` path prefix.
	for (const [match] of text.matchAll(
		/(?<![\w/-])docs\/(?:architecture|engineering|testing|tests)\//g,
	)) {
		errors.push(`${rel}: stale path prefix "${match}" (tree is technical-documentation/)`);
	}

	if (LEGACY_ALLOWED.has(rel)) continue;
	for (const name of LEGACY) {
		if (text.includes(name)) errors.push(`${rel}: mentions removed "${name}"`);
	}

	for (const [match] of text.matchAll(RETIRED_BRANCH)) {
		errors.push(`${rel}: retired release-branch naming "${match}" (it is release/vX.Y.Z)`);
	}
}

if (errors.length) {
	console.error(`check-docs: ${errors.length} problem(s)\n`);
	for (const e of errors) console.error(`  ${e}`);
	process.exit(1);
}
console.log(`check-docs: OK (${files.length} files)`);
