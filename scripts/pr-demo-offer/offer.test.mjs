import assert from "node:assert/strict";
import { test } from "vitest";
import { offerFor } from "./offer.mjs";

const pr = "https://github.com/example/project/pull/42";
const shellEvent = {
	hook_event_name: "PostToolUse",
	tool_name: "Bash",
	tool_input: { command: "gh pr create --draft --title Example" },
	tool_response: `Chunk ID: test\nProcess exited with code 0\nFinal output:\n${pr}\n`,
};

test("Codex offers a demo after a successful gh pr create", () => {
	const offer = offerFor({ ...shellEvent, turn_id: "codex-turn" });
	assert.equal(offer.systemMessage, undefined);
	assert.match(
		offer.hookSpecificOutput.additionalContext,
		/OpenScreen · Préparer une démo de la PR #42/,
	);
	assert.ok(offer.hookSpecificOutput.additionalContext.includes(pr));
});

test("Claude Code accepts the stdout field and a quoted Windows executable", () => {
	const offer = offerFor({
		...shellEvent,
		tool_name: "PowerShell",
		tool_input: { command: "& 'C:/Program Files/GitHub CLI/gh.exe' pr create --draft" },
		tool_response: { stdout: `${pr}\r\n`, stderr: "", interrupted: false },
	});
	assert.match(offer.systemMessage, /#42/);
});

test("an unsuccessful or interrupted tool result cannot generate an offer", () => {
	for (const tool_response of [
		{ stdout: pr, exitCode: 1 },
		{ stdout: pr, interrupted: true },
		`Process exited with code -1\n${pr}`,
	]) {
		assert.equal(offerFor({ ...shellEvent, tool_response }), undefined);
	}
});

test("other gh commands and non-GitHub links are ignored", () => {
	assert.equal(offerFor({ ...shellEvent, tool_input: { command: "gh pr view 42" } }), undefined);
	assert.equal(
		offerFor({ ...shellEvent, tool_input: { command: 'echo "gh pr create"' } }),
		undefined,
	);
	assert.equal(
		offerFor({ ...shellEvent, tool_response: pr.replace("github.com", "example.org") }),
		undefined,
	);
});

test("ambiguous shell output does not offer a demo for the wrong PR", () => {
	assert.equal(
		offerFor({ ...shellEvent, tool_response: `${pr}\n${pr.replace("42", "43")}` }),
		undefined,
	);
});

test("a successful MCP PR result offers a demo in both response formats", () => {
	const event = { ...shellEvent, tool_name: "mcp__github__create_pull_request" };
	const result = { html_url: pr };
	for (const tool_response of [
		{ structuredContent: result },
		{ content: [{ type: "text", text: JSON.stringify(result) }] },
		[{ type: "text", text: JSON.stringify(result) }],
	]) {
		assert.match(offerFor({ ...event, tool_response }).systemMessage, /#42/);
	}
	assert.equal(
		offerFor({ ...event, tool_response: { isError: true, structuredContent: result } }),
		undefined,
	);
});

test("ignores an event sent before tool completion", () => {
	assert.equal(offerFor({ ...shellEvent, hook_event_name: "PreToolUse" }), undefined);
});

test("recognizes a directory prefix, absolute executable paths and success chains", () => {
	for (const command of [
		'cd "/work/project folder" && /usr/bin/gh pr create --draft',
		"cd C:/work/project && C:/Tools/GitHub/gh.exe pr create --draft",
		"gh pr create --draft && echo done",
		"gh pr create --draft 2>&1",
		"gh pr create --draft\n",
		"gh pr create --draft\r\n",
		'gh pr create --title "Tabs || spaces" --body "Review notes; append examples"',
	]) {
		assert.match(offerFor({ ...shellEvent, tool_input: { command } }).systemMessage, /#42/);
	}
});

test("rejects dry runs and independent commands that can provide a different PR URL", () => {
	for (const command of [
		"gh pr create --draft || gh pr view --json url --jq .url",
		"cd /work/project && gh pr create --draft || gh pr view --json url --jq .url",
		"gh pr create --draft; gh pr view --json url --jq .url",
		"gh pr create --draft\n gh pr view --json url --jq .url",
		"gh pr create --draft 2>&1 || gh pr view --json url --jq .url",
		"gh pr create --dry-run",
		'cd /work/project && echo "gh pr create --draft"',
	]) {
		assert.equal(offerFor({ ...shellEvent, tool_input: { command } }), undefined);
	}
});
