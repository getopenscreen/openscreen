import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

const pullRequestUrl = /^https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/[1-9]\d*$/;
const workingDirectoryPrefix = /^\s*cd[ \t]+(?:"[^"\r\n]+"|'[^'\r\n]+'|[^\s"'&|;]+)[ \t]*&&/i;
const prCreatePrefix =
	/^\s*(?:&[ \t]*)?(?:"([^"\r\n]+)"|'([^'\r\n]+)'|([^\s"'&|;<>]+))[ \t]+pr[ \t]+create(?=\s|$)/i;
const ghExecutable = /(?:^|[\\/])gh(?:\.exe)?$/i;
const shellTokens =
	/"(?:[\\`][\s\S]|[^"\\`])*"|'(?:''|[^'])*'|&&|\|\||[|;&\r\n]|[ \t]+--dry-run(?=\s|=|$)/g;
const githubCreateTool = /^mcp__.+(?:create_pull_request|createPullRequest)$/;

function isPrCreateCommand(command) {
	if (typeof command !== "string") return false;
	const candidate = command.replace(workingDirectoryPrefix, "");
	const match = prCreatePrefix.exec(candidate);
	if (!match || !ghExecutable.test(match[1] ?? match[2] ?? match[3])) return false;

	// An independent command or fallback can report an existing PR after creation failed.
	for (const [token] of candidate.slice(match[0].length).matchAll(shellTokens)) {
		if (token === "&&" || token.startsWith('"') || token.startsWith("'")) continue;
		return false;
	}
	return true;
}

function shellPullRequest(response) {
	const output = typeof response === "string" ? response : (response?.stdout ?? response?.output);
	const exitCode = response?.exitCode ?? response?.exit_code;
	if (exitCode != null && exitCode !== 0) return undefined;
	if (response?.interrupted || typeof output !== "string") return undefined;
	if (/(?:process exited with code|exit code:)\s+-?[1-9]\d*/i.test(output)) return undefined;

	const urls = new Set(
		output
			.split(/\r?\n/)
			.map((line) => line.trim())
			.filter((line) => pullRequestUrl.test(line)),
	);
	return urls.size === 1 ? [...urls][0] : undefined;
}

function resultUrl(result) {
	for (const url of [result?.display_url, result?.html_url, result?.url]) {
		if (typeof url === "string" && pullRequestUrl.test(url)) return url;
	}
}

function mcpPullRequest(response) {
	if (!response || response.isError || response.is_error || response.error) return undefined;
	const url = resultUrl(response.structuredContent ?? response.structured_content ?? response);
	if (url) return url;

	const content = Array.isArray(response) ? response : response.content;
	if (!Array.isArray(content)) return undefined;
	for (const item of content) {
		if (item?.type !== "text" || typeof item.text !== "string") continue;
		try {
			const url = resultUrl(JSON.parse(item.text));
			if (url) return url;
		} catch {
			// A connector can return unstructured diagnostic text.
		}
	}
}

export function offerFor(event) {
	if (event?.hook_event_name !== "PostToolUse") return undefined;
	const { tool_name: tool, tool_input: input, tool_response: response } = event;
	let url;
	if ((tool === "Bash" || tool === "PowerShell") && isPrCreateCommand(input?.command)) {
		url = shellPullRequest(response);
	} else if (githubCreateTool.test(tool ?? "")) {
		url = mcpPullRequest(response);
	}
	if (!url) return undefined;

	const prNumber = url.slice(url.lastIndexOf("/") + 1);
	const message = `OpenScreen · Préparer une démo de la PR #${prNumber} ? Répondez « Préparer la démo » pour lancer un brouillon local.`;
	// Codex identifies tool hooks with a turn ID. Its CLI does not print systemMessage.
	const inCodex = typeof event.turn_id === "string";
	const presentation = inCodex
		? `After reporting the new PR in your response, add this offer exactly once: ${message}`
		: "The client already shows the offer. Do not repeat it in your response.";
	return {
		...(inCodex ? {} : { systemMessage: message }),
		hookSpecificOutput: {
			hookEventName: "PostToolUse",
			additionalContext: `OpenScreen can make a local demo for ${url}. ${presentation} If the user accepts, use the openscreen-demo skill for that exact pull request. Keep the .openscreen project and MP4 local for review. Wait for the user to accept before recording.`,
		},
	};
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	let event;
	try {
		event = JSON.parse(readFileSync(0, "utf8"));
	} catch {
		// Ignore empty or unrecognized hook input.
	}
	const offer = offerFor(event);
	if (offer) process.stdout.write(`${JSON.stringify(offer)}\n`);
}
