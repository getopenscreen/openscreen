#!/usr/bin/env node
// Builds the tree that plugin-mirror.yml pushes to getopenscreen/openscreen-plugin,
// the repository Claude's plugin directory reads.
//
//   node .github/scripts/build-plugin-mirror.mjs <plugin dir> <out dir> [--edition full|directory]
//
// The directory restricts local MCP servers to Verified organizations. Until
// getopenscreen is one, the mirror carries the text-only "directory" edition:
// the skills alone, without the server launcher, scripts, or icon.
// The "full" edition is plugin/ as it is, less evals/.
//
// Text that differs between the two editions is marked in the Markdown files:
//
//   <!-- full-plugin -->text of the full plugin only<!-- /full-plugin -->
//   <!-- directory-plugin
//   text of the directory edition only
//   -->
//   <!-- directory-plugin inline text, for a table cell -->
//
// The full plugin is installed straight from plugin/, where the directory text stays
// an HTML comment. The directory edition drops the full-only text and unwraps the
// directory text. Markers stay out of the full edition's way: it is copied as it is.

import {
	cpSync,
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	writeFileSync,
} from "node:fs";
import { join, relative, sep } from "node:path";
import { argv } from "node:process";

const FULL = /<!-- full-plugin -->([\s\S]*?)<!-- \/full-plugin -->\n?/g;
// A block on its own lines, or inline on one line: <!-- directory-plugin text -->.
const DIRECTORY = /<!-- directory-plugin(?:\n([\s\S]*?)-->\n?| (.*?) -->)/g;
const MARKER = /<!-- \/?(full-plugin|directory-plugin)\b/;

// Keep the directory edition text-only. Even a single icon can fail review when
// a skill mentions an image filename, including examples of GIF exports.
const ALLOWED = /\.(md|txt|json|ya?ml)$/i;
const ALLOWED_NAMES = new Set(["LICENSE", ".gitignore"]);
// Paths the directory edition leaves out: the server's launcher and every script, the
// Codex manifest, which Claude does not read, and the icon. The directory refuses any
// image it can't check in a new plugin from an unverified organization, the icon
// included; the listing's icon is uploaded in the directory itself.
// The avatar guide stays in the full plugin and in the app (getSkill): it needs
// a paid provider and clones a face and voice, which slows the directory review.
const DIRECTORY_DROPS = [
	".mcp.json",
	"scripts",
	".codex-plugin",
	".claude-plugin/icon.png",
	"skills/openscreen-avatar",
];
// Manifest fields the directory refuses from an unverified organization. Claude Code
// reads `network` (the hosts the plugin reaches), but the directory does not list it.
const DIRECTORY_MANIFEST_DROPS = ["network"];
// Words that would point Claude at something the directory edition does not ship.
// The directory also refuses text that registers an MCP server the plugin does not declare,
// or that downloads and runs code without a pinned version and checksum.
const DANGLING = [
	/\bmcp add\b/,
	/\bwinget\b/,
	/\bgh release\b/,
	/releases\/latest/,
	/\/plugin marketplace add\b/,
	/\.mjs\b/,
	/openscreenSetup/,
	/\/reload-plugins/,
	/\b(the|plugin.s) launcher\b/,
	// Pointing at a local server, or at the full plugin that carries one, counts as adding it.
	/\bopenscreen(\.exe)?\s+mcp\b/i,
	/\bfull\s+(OpenScreen\s+)?plugin\b/i,
	/\bconnect\s+OpenScreen\b/i,
	// Text that names the icon makes the directory refuse it.
	/\bicon\.png\b/i,
];

// The directory checks prose too, including harmless setup examples. Keep
// prerequisites in the README and use only already available tools in skills.
const SETUP_OR_COMMAND =
	/\b(?:install(?:s|ed|ing|ation|er)?|download(?:s|ed|ing)?|npm|npx|winget|brew|curl|wget)\b|\b(?:gh pr|git add|chrome --app|ffmpeg -i)\b|\.mcp\.json\b/i;

// The directory refuses plugins that generate music from a prompt. These are
// checked on each prose block, so a sentence that wraps still counts but two
// list items or paragraphs never join. "Composite" is not music.
const MUSIC_MAKING = [
	/\b(generat\w*|compos(?:e[ds]?|ers?|ing|itions?))\b[^.]{0,40}\bmusic\b/i,
	/\bmusic\b[^.]{0,40}\b(generat\w*|compos(?:e[ds]?|ers?|ing|itions?))\b/i,
];
const BLOCK_START = /^(?:[-*+][ \t]|\d+[.)][ \t]|#|\|)/;
const SETEXT_UNDERLINE = /^(?:=+|-+)$/;
const FENCE = /^(```|~~~)/;

// Splits Markdown into prose blocks (paragraphs, list items, headings, table
// rows, fenced blocks), each joined onto one line, with quote markers and
// emphasis removed. A change of quote depth starts a new block.
export function proseBlocks(markdown) {
	const blocks = [];
	let current = null;
	let fence = null;
	const close = () => {
		if (current) blocks.push(current.text);
		current = null;
	};
	for (const raw of markdown.split("\n")) {
		const depth = (raw.match(/^[ \t]*((?:>[ \t]?)*)/)[1].match(/>/g) || []).length;
		const line = raw.replace(/^[ \t]*(?:>[ \t]?)*/, "").trim();
		if (fence) {
			if (line.startsWith(fence)) {
				fence = null;
				close();
			} else current.text += ` ${line}`;
			continue;
		}
		const opening = line.match(FENCE);
		if (opening) {
			close();
			fence = opening[1];
			current = { depth, text: "", closed: false };
			continue;
		}
		if (current && !current.closed && current.depth === depth && SETEXT_UNDERLINE.test(line)) {
			close();
			continue;
		}
		if (!line || BLOCK_START.test(line) || !current || current.closed || current.depth !== depth) {
			close();
			// A heading or a table row is one line long.
			if (line) current = { depth, text: line, closed: /^[#|]/.test(line) };
		} else current.text += ` ${line}`;
	}
	close();
	return blocks.map((b) => b.replace(/[*_`]+/g, "").trim()).filter(Boolean);
}

function walk(dir, root = dir) {
	return readdirSync(dir).flatMap((name) => {
		const path = join(dir, name);
		return statSync(path).isDirectory()
			? walk(path, root)
			: [relative(root, path).split(sep).join("/")];
	});
}

function checkMarkers(file, text) {
	const unmatched = text.replace(FULL, "").replace(DIRECTORY, "");
	if (MARKER.test(unmatched)) throw new Error(`${file}: an edition marker is not closed`);
}

export function applyDirectoryEdition(text) {
	return text.replace(FULL, "").replace(DIRECTORY, (_, block, inline) => block ?? inline);
}

/**
 * @param {string} pluginDir plugin/ in the main repository.
 * @param {string} outDir An empty or missing folder to build into.
 * @param {{ edition?: "full" | "directory", license?: string }} options
 * @returns {string[]} The files of the built tree, relative to outDir.
 */
export function buildPluginMirror(pluginDir, outDir, { edition = "directory", license } = {}) {
	if (edition !== "full" && edition !== "directory") throw new Error(`Unknown edition: ${edition}`);
	mkdirSync(outDir, { recursive: true });
	cpSync(pluginDir, outDir, { recursive: true });
	// evals/ is development tooling (prompts, graders, mocks) and does not ship.
	rmSync(join(outDir, "evals"), { recursive: true, force: true });
	if (license) cpSync(license, join(outDir, "LICENSE"));

	for (const file of walk(outDir).filter((f) => f.endsWith(".md"))) {
		checkMarkers(file, readFileSync(join(outDir, file), "utf8"));
	}
	if (edition === "full") return walk(outDir).sort();

	for (const drop of DIRECTORY_DROPS) rmSync(join(outDir, drop), { recursive: true, force: true });
	const manifest = join(outDir, ".claude-plugin", "plugin.json");
	if (existsSync(manifest)) {
		const json = JSON.parse(readFileSync(manifest, "utf8"));
		for (const field of DIRECTORY_MANIFEST_DROPS) delete json[field];
		writeFileSync(manifest, `${JSON.stringify(json, null, "\t")}\n`);
	}
	const skills = join(outDir, "skills");
	if (existsSync(skills)) {
		for (const skill of readdirSync(skills)) {
			rmSync(join(skills, skill, "scripts"), { recursive: true, force: true });
		}
	}

	const problems = [];
	for (const file of walk(outDir)) {
		const path = join(outDir, file);
		const name = file.split(/[\\/]/).pop();
		if (!ALLOWED.test(name) && !ALLOWED_NAMES.has(name)) {
			problems.push(`${file}: unsupported file in the text-only directory edition`);
			continue;
		}
		let text = readFileSync(path, "utf8");
		if (text.startsWith("#!")) problems.push(`${file}: starts with #!`);
		if (name.endsWith(".md")) {
			text = applyDirectoryEdition(text);
			writeFileSync(path, text);
			for (const word of DANGLING) {
				if (word.test(text))
					problems.push(`${file}: still mentions ${word.source}, which this edition does not ship`);
			}
			for (const block of proseBlocks(text)) {
				if (MUSIC_MAKING.some((rule) => rule.test(block)))
					problems.push(`${file}: describes making music, which the directory refuses: ${block}`);
			}
		}
		const command = text.match(SETUP_OR_COMMAND);
		if (command) problems.push(`${file}: setup or command in directory text: ${command[0]}`);
		if (file.startsWith("skills/") && /https?:\/\//i.test(text)) {
			problems.push(`${file}: move web addresses to the top-level README`);
		}
	}
	if (problems.length)
		throw new Error(`The directory edition is not clean:\n${problems.join("\n")}`);
	return walk(outDir).sort();
}

if (import.meta.url === `file://${argv[1]}`) {
	const [, , pluginDir, outDir, ...rest] = argv;
	const at = rest.indexOf("--edition");
	const edition = at >= 0 ? rest[at + 1] : "directory";
	const li = rest.indexOf("--license");
	const license = li >= 0 ? rest[li + 1] : undefined;
	if (!pluginDir || !outDir) {
		console.error(
			"Usage: build-plugin-mirror.mjs <plugin dir> <out dir> [--edition full|directory] [--license <file>]",
		);
		process.exit(2);
	}
	const files = buildPluginMirror(pluginDir, outDir, { edition, license });
	console.log(`Built the ${edition} edition: ${files.length} files`);
	for (const f of files) console.log(`  ${f}`);
}
