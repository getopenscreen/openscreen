#!/usr/bin/env node
import { appendFileSync } from "node:fs";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

function formatBlocker(blocker) {
	if (typeof blocker === "string") return blocker;
	if (!blocker || typeof blocker !== "object") return String(blocker);
	const prefix = [blocker.code, blocker.platform, blocker.scenarioId]
		.filter((part) => typeof part === "string" && part.trim())
		.join(" / ");
	const detail = blocker.message || blocker.reason || JSON.stringify(blocker);
	return prefix ? `${prefix}: ${detail}` : detail;
}

export function buildGateHeaders(env) {
	const headers = {
		Accept: "application/json",
	};
	const cfId = (env.CF_ACCESS_CLIENT_ID || "").trim();
	const cfSecret = (env.CF_ACCESS_CLIENT_SECRET || "").trim();
	const token = (env.RUSUBAN_CI_TOKEN || "").trim();
	if (cfId) headers["CF-Access-Client-Id"] = cfId;
	if (cfSecret) headers["CF-Access-Client-Secret"] = cfSecret;
	if (token) headers.Authorization = `Bearer ${token}`;
	return headers;
}

const NON_EVALUATED_CELL_STATUSES = new Set(["NOT_RUN", "SKIP_ENV", "WAIVED"]);

function resolveSha256Verified(payload) {
	if (typeof payload?.sha256Verified === "boolean") {
		return payload.sha256Verified;
	}
	const scenarios = Array.isArray(payload?.scenarios) ? payload.scenarios : [];
	const evaluatedCells = [];
	for (const scenario of scenarios) {
		const cells = scenario?.cells;
		if (!cells || typeof cells !== "object") continue;
		for (const cell of Object.values(cells)) {
			if (!cell || typeof cell !== "object") continue;
			if (!NON_EVALUATED_CELL_STATUSES.has(cell.status)) {
				evaluatedCells.push(cell);
			}
		}
	}
	return evaluatedCells.length > 0 && evaluatedCells.every((cell) => cell.sha256Verified === true);
}

function deriveSha256Checks(payload) {
	if (payload?.sha256Checks && typeof payload.sha256Checks === "object") {
		return payload.sha256Checks;
	}
	const expectedMap =
		payload?.expectedSha256 && typeof payload.expectedSha256 === "object"
			? payload.expectedSha256
			: {};
	const scenarios = Array.isArray(payload?.scenarios) ? payload.scenarios : [];
	const derived = {};

	for (const [platform, expected] of Object.entries(expectedMap)) {
		if (typeof expected === "string" && expected.trim()) {
			derived[platform] = { expected: expected.trim(), actual: null, match: false, seen: false };
		}
	}

	for (const scenario of scenarios) {
		const cells = scenario?.cells;
		if (!cells || typeof cells !== "object") continue;
		for (const [platform, cell] of Object.entries(cells)) {
			if (!cell || typeof cell !== "object" || NON_EVALUATED_CELL_STATUSES.has(cell.status)) {
				continue;
			}
			const existing = derived[platform] || {
				expected: expectedMap[platform] || "-",
				actual: null,
				match: true,
				seen: false,
			};
			const cellVerified = cell.sha256Verified === true;
			if (!existing.seen) {
				existing.match = cellVerified;
				existing.seen = true;
			} else {
				existing.match = existing.match && cellVerified;
			}
			if (cell.binarySha256 && (!existing.actual || !cellVerified)) {
				existing.actual = cell.binarySha256;
			}
			derived[platform] = existing;
		}
	}

	for (const row of Object.values(derived)) {
		if (!row.seen) row.match = false;
	}

	return derived;
}

function deriveMatrixRows(payload) {
	if (Array.isArray(payload?.matrix)) {
		return payload.matrix;
	}
	const scenarios = Array.isArray(payload?.scenarios) ? payload.scenarios : [];
	const rows = [];
	for (const scenario of scenarios) {
		const cells = scenario?.cells;
		if (!cells || typeof cells !== "object") continue;
		for (const [platform, cell] of Object.entries(cells)) {
			if (!cell || typeof cell !== "object") continue;
			rows.push({
				platform,
				scenarioId: scenario.id,
				priority: scenario.priority,
				gate: scenario.gate,
				status: cell.status,
				reason: cell.summary || "",
			});
		}
	}
	return rows;
}

export function evaluateGatePayload(payload, { overrideReason = "" } = {}) {
	const verdict = typeof payload?.verdict === "string" ? payload.verdict.trim() : "UNKNOWN";
	const sha256Verified = resolveSha256Verified(payload);
	const rawBlockers = Array.isArray(payload?.blockers)
		? payload.blockers
		: Array.isArray(payload?.blockingReasons)
			? payload.blockingReasons
			: [];
	const blockers = rawBlockers.map(formatBlocker);

	if (verdict !== "PROMOTE_READY" && blockers.length === 0) {
		blockers.push(`Gate verdict is '${verdict}' (expected 'PROMOTE_READY').`);
	}
	if (!sha256Verified && !blockers.some((b) => b.toLowerCase().includes("sha256"))) {
		blockers.push("Binary SHA-256 verification did not pass (sha256Verified !== true).");
	}

	const gatePassed = verdict === "PROMOTE_READY" && sha256Verified === true;
	const overridden = !gatePassed && Boolean(overrideReason.trim());

	return {
		verdict,
		sha256Verified,
		blockers,
		gatePassed,
		overridden,
		allowed: gatePassed || overridden,
	};
}

export function formatGateSummaryMarkdown({
	projectId,
	rcTag,
	url,
	skipped = false,
	requireGate = false,
	overrideReason = "",
	payload = null,
	evaluation = null,
	fetchError = "",
}) {
	const lines = ["## Rusuban Cloud RC Qualification Gate", ""];
	lines.push(`- **Project**: \`${projectId}\``);
	if (rcTag) lines.push(`- **RC tag**: \`${rcTag}\``);

	if (skipped) {
		lines.push(
			`- **Status**: ${requireGate ? "BLOCKED (missing RUSUBAN_CLOUD_URL)" : "SKIPPED (RUSUBAN_CLOUD_URL not configured)"}`,
		);
		lines.push("");
		lines.push(
			requireGate
				? "> [!CAUTION]\n> `RUSUBAN_CLOUD_URL` is unset while `REQUIRE_RC_GATE=1`."
				: "> [!WARNING]\n> `RUSUBAN_CLOUD_URL` is not configured. Configure `RUSUBAN_CLOUD_URL` to enforce qualification before promote.",
		);
		return `${lines.join("\n")}\n`;
	}

	if (url) lines.push(`- **Endpoint**: \`${url}\``);

	if (fetchError) {
		lines.push(`- **Verdict**: \`ERROR\``);
		if (overrideReason.trim()) {
			lines.push(`- **Override**: \`${overrideReason.trim()}\``);
		}
		lines.push("");
		lines.push(`> [!CAUTION]\n> Failed to query Rusuban Cloud gate: ${fetchError}`);
		return `${lines.join("\n")}\n`;
	}

	if (evaluation) {
		lines.push(`- **Verdict**: \`${evaluation.verdict}\``);
		lines.push(`- **SHA-256 verified**: \`${String(evaluation.sha256Verified)}\``);
		if (evaluation.overridden) {
			lines.push(`- **Force override reason**: ${overrideReason.trim()}`);
		}
	}

	const counts = payload?.counts;
	if (counts && typeof counts === "object") {
		const passCount = counts.pass ?? counts.p0Passed ?? 0;
		const failCount = counts.fail ?? counts.failed ?? 0;
		lines.push("");
		lines.push("### Gate Counts");
		lines.push("");
		lines.push("| Pass | Carried over | Waived | Fail | Stale | Missing | Unreviewed |");
		lines.push("| --- | --- | --- | --- | --- | --- | --- |");
		lines.push(
			`| ${passCount} | ${counts.carriedOver ?? 0} | ${counts.waived ?? 0} | ${failCount} | ${counts.stale ?? 0} | ${counts.missing ?? 0} | ${counts.unreviewed ?? 0} |`,
		);
	}

	const shaChecks = deriveSha256Checks(payload);
	if (Object.keys(shaChecks).length > 0) {
		lines.push("");
		lines.push("### Binary SHA-256 Matrix");
		lines.push("");
		lines.push("| Platform | Match | Expected | Actual |");
		lines.push("| --- | --- | --- | --- |");
		for (const platform of Object.keys(shaChecks).sort()) {
			const row = shaChecks[platform] || {};
			lines.push(
				`| ${platform} | ${row.match ? "PASS" : "FAIL"} | \`${row.expected || "-"}\` | \`${row.actual || "-"}\` |`,
			);
		}
	}

	const matrix = deriveMatrixRows(payload);
	if (matrix.length > 0) {
		lines.push("");
		lines.push("### Scenario Matrix");
		lines.push("");
		lines.push("| Platform | Scenario | Priority | Gate | Status | Reason |");
		lines.push("| --- | --- | --- | --- | --- | --- |");
		for (const row of matrix) {
			lines.push(
				`| ${row.platform || "-"} | \`${row.scenarioId || "-"}\` | ${row.priority || "-"} | ${row.gate || "-"} | **${row.status || "-"}** | ${row.reason || ""} |`,
			);
		}
	}

	if (evaluation?.blockers?.length) {
		lines.push("");
		lines.push("### Blockers");
		lines.push("");
		for (const blocker of evaluation.blockers) {
			lines.push(`- ${blocker}`);
		}
	}

	return `${lines.join("\n")}\n`;
}

function writeSummary(summaryPath, markdown) {
	if (!summaryPath) return;
	appendFileSync(summaryPath, markdown, "utf8");
}

export async function runVerifyRcGate({
	env = process.env,
	fetchImpl = fetch,
	log = console.log,
	errorLog = console.error,
	writeSummaryImpl = writeSummary,
} = {}) {
	const baseUrl = (env.RUSUBAN_CLOUD_URL || "").trim().replace(/\/+$/, "");
	const projectId = (env.RUSUBAN_PROJECT_ID || "openscreen").trim() || "openscreen";
	const rcTag = (env.RC_TAG || "").trim();
	const overrideReason = (env.FORCE_OVERRIDE_REASON || "").trim();
	const requireGate = env.REQUIRE_RC_GATE === "1" || env.REQUIRE_RC_GATE === "true";
	const summaryPath = (env.GITHUB_STEP_SUMMARY || "").trim();

	if (!baseUrl) {
		const markdown = formatGateSummaryMarkdown({
			projectId,
			rcTag,
			skipped: true,
			requireGate,
		});
		writeSummaryImpl(summaryPath, markdown);

		if (requireGate) {
			errorLog(
				"::error::RUSUBAN_CLOUD_URL is not configured and REQUIRE_RC_GATE is enabled; blocking promote.",
			);
			return { exitCode: 1, skipped: true, allowed: false };
		}

		log(
			`::warning::RUSUBAN_CLOUD_URL is not configured; skipping Rusuban Cloud RC qualification gate for ${projectId}${rcTag ? ` (${rcTag})` : ""}.`,
		);
		return { exitCode: 0, skipped: true, allowed: true };
	}

	if (!rcTag) {
		errorLog("::error::RC_TAG is required when RUSUBAN_CLOUD_URL is configured.");
		return { exitCode: 1, skipped: false, allowed: false };
	}

	const url = `${baseUrl}/api/v1/projects/${encodeURIComponent(projectId)}/releases/${encodeURIComponent(rcTag)}/gate`;
	const headers = buildGateHeaders(env);

	let response;
	let payload;
	try {
		response = await fetchImpl(url, { method: "GET", headers });
		const text = await response.text();
		if (!response.ok) {
			throw new Error(`HTTP ${response.status}: ${text.slice(0, 400)}`);
		}
		payload = JSON.parse(text);
	} catch (err) {
		const message = err instanceof Error ? err.message : String(err);
		writeSummaryImpl(
			summaryPath,
			formatGateSummaryMarkdown({
				projectId,
				rcTag,
				url,
				overrideReason,
				fetchError: message,
			}),
		);
		if (overrideReason) {
			log(
				`::warning::[AUDIT OVERRIDE] Rusuban Cloud gate request failed (${message}), proceeding due to FORCE_OVERRIDE_REASON: ${overrideReason}`,
			);
			return { exitCode: 0, skipped: false, allowed: true, overridden: true };
		}
		errorLog(`::error::Rusuban Cloud RC gate failed for ${rcTag}: ${message}`);
		return { exitCode: 1, skipped: false, allowed: false };
	}

	const evaluation = evaluateGatePayload(payload, { overrideReason });
	const markdown = formatGateSummaryMarkdown({
		projectId,
		rcTag,
		url,
		overrideReason,
		payload,
		evaluation,
	});
	writeSummaryImpl(summaryPath, markdown);

	if (evaluation.gatePassed) {
		log(
			`Rusuban Cloud RC gate passed for ${projectId} ${rcTag}: verdict=${evaluation.verdict}, sha256Verified=true.`,
		);
		return { exitCode: 0, skipped: false, allowed: true, evaluation };
	}

	if (evaluation.overridden) {
		log(
			`::warning::[AUDIT OVERRIDE] Promoting ${rcTag} despite gate verdict=${evaluation.verdict}, sha256Verified=${evaluation.sha256Verified}. Reason: ${overrideReason}. Blockers: ${evaluation.blockers.join(" | ")}`,
		);
		return { exitCode: 0, skipped: false, allowed: true, overridden: true, evaluation };
	}

	errorLog(
		`::error::Rusuban Cloud RC gate blocked promotion of ${rcTag} (verdict=${evaluation.verdict}, sha256Verified=${evaluation.sha256Verified}).`,
	);
	for (const blocker of evaluation.blockers) {
		errorLog(`::error::Blocker: ${blocker}`);
	}
	return { exitCode: 1, skipped: false, allowed: false, evaluation };
}

const isEntrypoint =
	process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isEntrypoint) {
	const result = await runVerifyRcGate();
	process.exit(result.exitCode);
}
