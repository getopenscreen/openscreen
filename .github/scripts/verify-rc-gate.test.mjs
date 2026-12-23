import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import {
	buildGateHeaders,
	evaluateGatePayload,
	formatGateSummaryMarkdown,
	runVerifyRcGate,
} from "./verify-rc-gate.mjs";

function makeTempSummaryPath() {
	const dir = mkdtempSync(join(tmpdir(), "verify-rc-gate-"));
	return { dir, file: join(dir, "summary.md") };
}

test("emits ::warning:: and exits 0 when RUSUBAN_CLOUD_URL is unset", async () => {
	const { dir, file } = makeTempSummaryPath();
	try {
		const logs = [];
		const errors = [];
		const res = await runVerifyRcGate({
			env: { RC_TAG: "v2.5.0-rc.1", GITHUB_STEP_SUMMARY: file },
			log: (m) => logs.push(m),
			errorLog: (m) => errors.push(m),
		});
		assert.equal(res.exitCode, 0);
		assert.equal(res.skipped, true);
		assert.equal(errors.length, 0);
		assert.ok(logs.some((l) => l.startsWith("::warning::") && l.includes("RUSUBAN_CLOUD_URL")));
		const md = readFileSync(file, "utf8");
		assert.match(md, /SKIPPED/);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});

test("exits 1 when RUSUBAN_CLOUD_URL is unset and REQUIRE_RC_GATE=1", async () => {
	const errors = [];
	const res = await runVerifyRcGate({
		env: { RC_TAG: "v2.5.0-rc.1", REQUIRE_RC_GATE: "1" },
		log: () => {},
		errorLog: (m) => errors.push(m),
	});
	assert.equal(res.exitCode, 1);
	assert.ok(errors.some((e) => e.startsWith("::error::") && e.includes("REQUIRE_RC_GATE")));
});

test("passes only when verdict is PROMOTE_READY and sha256Verified is true", async () => {
	const { dir, file } = makeTempSummaryPath();
	try {
		let requestedUrl = "";
		let requestedHeaders = null;
		const res = await runVerifyRcGate({
			env: {
				RUSUBAN_CLOUD_URL: "https://cloud.example.invalid/",
				RUSUBAN_PROJECT_ID: "openscreen",
				RC_TAG: "v2.5.0-rc.2",
				CF_ACCESS_CLIENT_ID: "cf-id",
				CF_ACCESS_CLIENT_SECRET: "cf-secret",
				RUSUBAN_CI_TOKEN: "ci-tok",
				GITHUB_STEP_SUMMARY: file,
			},
			fetchImpl: async (url, init) => {
				requestedUrl = url;
				requestedHeaders = init.headers;
				return new Response(
					JSON.stringify({
						verdict: "PROMOTE_READY",
						sha256Verified: true,
						counts: { pass: 25, carriedOver: 0, waived: 0, fail: 0, stale: 0, missing: 0 },
						sha256Checks: {
							windows: { expected: "abc", actual: "abc", match: true },
						},
						matrix: [
							{
								platform: "windows",
								scenarioId: "os_p0_hud_launch_single_instance",
								priority: "P0",
								gate: "smoke-core",
								status: "PASS",
							},
						],
						blockers: [],
					}),
					{ status: 200 },
				);
			},
			log: () => {},
			errorLog: () => {},
		});

		assert.equal(res.exitCode, 0);
		assert.equal(
			requestedUrl,
			"https://cloud.example.invalid/api/v1/projects/openscreen/releases/v2.5.0-rc.2/gate",
		);
		assert.equal(requestedHeaders["CF-Access-Client-Id"], "cf-id");
		assert.equal(requestedHeaders["CF-Access-Client-Secret"], "cf-secret");
		assert.equal(requestedHeaders.Authorization, "Bearer ci-tok");

		const md = readFileSync(file, "utf8");
		assert.match(md, /PROMOTE_READY/);
		assert.match(md, /os_p0_hud_launch_single_instance/);
		assert.match(md, /Binary SHA-256 Matrix/);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});

test("blocks when verdict is PROMOTE_READY but sha256Verified is false", async () => {
	const errors = [];
	const res = await runVerifyRcGate({
		env: {
			RUSUBAN_CLOUD_URL: "https://cloud.example.invalid",
			RC_TAG: "v2.5.0-rc.2",
		},
		fetchImpl: async () =>
			new Response(
				JSON.stringify({
					verdict: "PROMOTE_READY",
					sha256Verified: false,
					blockers: [],
				}),
				{ status: 200 },
			),
		log: () => {},
		errorLog: (m) => errors.push(m),
	});
	assert.equal(res.exitCode, 1);
	assert.ok(errors.some((e) => e.includes("sha256Verified")));
});

test("blocks and lists exact blockers on BLOCKED_CUT_NEXT_RC", async () => {
	const errors = [];
	const res = await runVerifyRcGate({
		env: {
			RUSUBAN_CLOUD_URL: "https://cloud.example.invalid",
			RC_TAG: "v2.5.0-rc.2",
		},
		fetchImpl: async () =>
			new Response(
				JSON.stringify({
					verdict: "BLOCKED_CUT_NEXT_RC",
					sha256Verified: true,
					blockers: [
						{
							code: "P0_FAIL",
							platform: "macos",
							scenarioId: "seq_export_preview_parity",
							message: "maxPreviewExportDelta exceeded",
						},
					],
				}),
				{ status: 200 },
			),
		log: () => {},
		errorLog: (m) => errors.push(m),
	});
	assert.equal(res.exitCode, 1);
	assert.ok(errors.some((e) => e.includes("seq_export_preview_parity")));
	assert.ok(errors.some((e) => e.includes("maxPreviewExportDelta exceeded")));
});

test("allows with ::warning:: audit banner when FORCE_OVERRIDE_REASON is set", async () => {
	const logs = [];
	const errors = [];
	const res = await runVerifyRcGate({
		env: {
			RUSUBAN_CLOUD_URL: "https://cloud.example.invalid",
			RC_TAG: "v2.5.0-rc.2",
			FORCE_OVERRIDE_REASON: "Emergency security hotfix approved by release owner",
		},
		fetchImpl: async () =>
			new Response(
				JSON.stringify({
					verdict: "BLOCKED_CUT_NEXT_RC",
					sha256Verified: false,
					blockers: ["Missing linux smoke capture"],
				}),
				{ status: 200 },
			),
		log: (m) => logs.push(m),
		errorLog: (m) => errors.push(m),
	});
	assert.equal(res.exitCode, 0);
	assert.equal(res.overridden, true);
	assert.equal(errors.length, 0);
	assert.ok(
		logs.some(
			(l) =>
				l.startsWith("::warning::") &&
				l.includes("AUDIT OVERRIDE") &&
				l.includes("Emergency security hotfix"),
		),
	);
});

test("handles HTTP error status cleanly", async () => {
	const errors = [];
	const res = await runVerifyRcGate({
		env: {
			RUSUBAN_CLOUD_URL: "https://cloud.example.invalid",
			RC_TAG: "v2.5.0-rc.2",
		},
		fetchImpl: async () => new Response("unauthorized", { status: 401 }),
		log: () => {},
		errorLog: (m) => errors.push(m),
	});
	assert.equal(res.exitCode, 1);
	assert.ok(errors.some((e) => e.includes("HTTP 401")));
});

test("helpers build headers, evaluate payload, and format summary", () => {
	const headers = buildGateHeaders({
		CF_ACCESS_CLIENT_ID: "id1",
		CF_ACCESS_CLIENT_SECRET: "sec1",
		RUSUBAN_CI_TOKEN: "tok1",
	});
	assert.deepEqual(headers, {
		Accept: "application/json",
		"CF-Access-Client-Id": "id1",
		"CF-Access-Client-Secret": "sec1",
		Authorization: "Bearer tok1",
	});

	const evalRes = evaluateGatePayload({ verdict: "NEEDS_OWNER_DECISION", sha256Verified: true });
	assert.equal(evalRes.allowed, false);
	assert.ok(evalRes.blockers.length >= 1);

	const md = formatGateSummaryMarkdown({
		projectId: "openscreen",
		rcTag: "v2.5.0-rc.1",
		url: "https://cloud.example.invalid/api/v1/projects/openscreen/releases/v2.5.0-rc.1/gate",
		evaluation: evalRes,
		payload: { counts: { pass: 20, missing: 5 } },
	});
	assert.match(md, /NEEDS_OWNER_DECISION/);
	assert.match(md, /\| 20 \|/);
});
