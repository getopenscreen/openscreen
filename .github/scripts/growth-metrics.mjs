// Daily growth snapshot sent to PostHog, so downloads and stars sit next to the app's own
// `app_active` pings on one dashboard.
//
// GitHub only exposes cumulative counters (per release asset, and the star count), so each
// run reads them, compares them with the previous run's snapshot and sends the difference.
// The snapshot travels between runs in the Actions cache (see growth-metrics.yml). When it
// is missing, as on the first run, the totals still go out and the deltas are left out.
//
// Microsoft Store acquisitions come per day from the Store analytics API, which lags by
// about three days. Each run sends the settled days it has not sent yet, timestamped with
// the day they count. That part runs only when the Azure AD app's credentials are set.
//
// Nothing here identifies anyone: these are aggregate counters, sent under one fixed
// distinct_id with person profiles and GeoIP off.

import { readFile, writeFile } from "node:fs/promises";

// Public by design: a project token can only send events. Same one as electron/usage-ping.ts.
const POSTHOG_TOKEN = "phc_zhJDJHBBRDAJBwSb7zf2JuQ59v6RwBN96ZksM2y4oq8C";
const POSTHOG_BATCH_URL = "https://eu.i.posthog.com/batch/";
const DISTINCT_ID = "openscreen-growth-metrics";

/** Days the Store needs before a day's acquisitions stop moving. */
export const STORE_SETTLE_DAYS = 3;
/** How far back each run asks the Store, so a few missed runs still catch up. */
const STORE_LOOKBACK_DAYS = 14;

/**
 * What a release asset is, or null for files nobody downloads to install
 * (update feeds, blockmaps, zsync, checksums).
 * `includes_updates` marks files the in-app updater also fetches, so their
 * counts are not first installs only.
 */
export function classifyAsset(name) {
	const n = name.toLowerCase();
	if (n.endsWith(".exe")) return { os: "windows", file_type: "exe", includes_updates: true };
	if (n.endsWith(".dmg")) return { os: "macos", file_type: "dmg", includes_updates: false };
	if (n.endsWith(".zip") && n.includes("mac"))
		return { os: "macos", file_type: "zip", includes_updates: true };
	if (n.endsWith(".appimage"))
		return { os: "linux", file_type: "appimage", includes_updates: true };
	for (const ext of ["deb", "rpm", "pacman"]) {
		if (n.endsWith(`.${ext}`)) return { os: "linux", file_type: ext, includes_updates: false };
	}
	return null;
}

/** Cumulative downloads per os and file type, over every release (drafts excluded). */
export function summarizeReleases(releases) {
	const totals = {};
	for (const release of releases) {
		if (release.draft) continue;
		for (const asset of release.assets ?? []) {
			const kind = classifyAsset(asset.name);
			if (!kind) continue;
			const key = `${kind.os}:${kind.file_type}`;
			totals[key] ??= { ...kind, total: 0 };
			totals[key].total += asset.download_count;
		}
	}
	return totals;
}

/**
 * The difference since the last snapshot, or null when there is none to compare with.
 * Never negative: deleting a release lowers the total without anyone un-downloading.
 */
export function delta(current, previous) {
	if (typeof previous !== "number") return null;
	return Math.max(0, current - previous);
}

function dayString(date) {
	return date.toISOString().slice(0, 10);
}

/** Store days old enough to have settled, not sent before, oldest first. */
export function storeDaysToSend(rows, sentDays, now) {
	const cutoff = new Date(now.getTime() - STORE_SETTLE_DAYS * 86_400_000);
	const lastSettled = dayString(cutoff);
	const sent = new Set(sentDays);
	const byDay = new Map();
	for (const row of rows) {
		const day = String(row.date).slice(0, 10);
		if (day > lastSettled || sent.has(day)) continue;
		byDay.set(day, (byDay.get(day) ?? 0) + (Number(row.acquisitionQuantity) || 0));
	}
	return [...byDay.entries()]
		.sort(([a], [b]) => a.localeCompare(b))
		.map(([day, acquisitions]) => ({ day, acquisitions }));
}

/** Builds the PostHog events for one run, and the snapshot the next run compares against. */
export function buildEvents({ downloads, stars, storeDays, previous, now }) {
	const timestamp = now.toISOString();
	const common = { $process_person_profile: false, $geoip_disable: true };
	const prevDownloads = previous?.downloads ?? {};
	const hoursSince =
		previous?.at != null ? Math.round((now - new Date(previous.at)) / 3_600_000) : null;

	const events = [];
	for (const [key, d] of Object.entries(downloads)) {
		events.push({
			event: "github_downloads",
			distinct_id: DISTINCT_ID,
			timestamp,
			properties: {
				...common,
				os: d.os,
				file_type: d.file_type,
				includes_updates: d.includes_updates,
				total: d.total,
				delta: delta(d.total, prevDownloads[key]),
				hours_since_previous: hoursSince,
			},
		});
	}
	if (typeof stars === "number") {
		events.push({
			event: "github_stars",
			distinct_id: DISTINCT_ID,
			timestamp,
			properties: {
				...common,
				total: stars,
				delta: delta(stars, previous?.stars),
				hours_since_previous: hoursSince,
			},
		});
	}
	for (const { day, acquisitions } of storeDays) {
		events.push({
			event: "msstore_acquisitions",
			distinct_id: DISTINCT_ID,
			// Noon UTC on the day counted, so a daily chart puts it on that day.
			timestamp: `${day}T12:00:00.000Z`,
			properties: { ...common, os: "windows", day, delta: acquisitions },
		});
	}

	const sentDays = [...(previous?.storeSentDays ?? []), ...storeDays.map((s) => s.day)];
	const keepFrom = dayString(new Date(now.getTime() - 60 * 86_400_000));
	const snapshot = {
		at: timestamp,
		downloads: Object.fromEntries(Object.entries(downloads).map(([k, d]) => [k, d.total])),
		stars: typeof stars === "number" ? stars : previous?.stars,
		storeSentDays: [...new Set(sentDays)].filter((d) => d >= keepFrom).sort(),
	};
	return { events, snapshot };
}

async function github(path, token) {
	const res = await fetch(`https://api.github.com${path}`, {
		headers: {
			accept: "application/vnd.github+json",
			"user-agent": "openscreen-growth-metrics",
			...(token ? { authorization: `Bearer ${token}` } : {}),
		},
	});
	if (!res.ok) throw new Error(`GitHub ${path} answered ${res.status}`);
	return res.json();
}

async function fetchAllReleases(repo, token) {
	const all = [];
	for (let page = 1; ; page++) {
		const batch = await github(`/repos/${repo}/releases?per_page=100&page=${page}`, token);
		all.push(...batch);
		if (batch.length < 100) return all;
	}
}

async function fetchStoreRows({ tenantId, clientId, clientSecret, productId, now }) {
	const tokenRes = await fetch(`https://login.microsoftonline.com/${tenantId}/oauth2/token`, {
		method: "POST",
		headers: { "content-type": "application/x-www-form-urlencoded" },
		body: new URLSearchParams({
			grant_type: "client_credentials",
			client_id: clientId,
			client_secret: clientSecret,
			resource: "https://manage.devcenter.microsoft.com",
		}),
	});
	if (!tokenRes.ok) throw new Error(`Azure AD token request answered ${tokenRes.status}`);
	const { access_token } = await tokenRes.json();

	const start = dayString(new Date(now.getTime() - STORE_LOOKBACK_DAYS * 86_400_000));
	const end = dayString(now);
	let url =
		"https://manage.devcenter.microsoft.com/v1.0/my/analytics/appacquisitions" +
		`?applicationId=${encodeURIComponent(productId)}&startDate=${start}&endDate=${end}` +
		"&aggregationLevel=day&top=10000";
	const rows = [];
	while (url) {
		const res = await fetch(url, { headers: { authorization: `Bearer ${access_token}` } });
		if (!res.ok) throw new Error(`Store analytics answered ${res.status}: ${await res.text()}`);
		const body = await res.json();
		rows.push(...(body.Value ?? []));
		const next = body["@nextLink"];
		url = next ? new URL(next, "https://manage.devcenter.microsoft.com/v1.0/my/").href : null;
	}
	return rows;
}

async function readSnapshot(path) {
	try {
		return JSON.parse(await readFile(path, "utf8"));
	} catch {
		return null;
	}
}

async function main() {
	const env = process.env;
	const repo = env.GITHUB_REPOSITORY || "getopenscreen/openscreen";
	const token = env.GITHUB_TOKEN;
	const statePath = env.GROWTH_METRICS_STATE || "growth-metrics-state.json";
	const dryRun = env.DRY_RUN === "true";
	const now = new Date();

	const previous = await readSnapshot(statePath);
	console.log(
		previous ? `Previous snapshot from ${previous.at}` : "No previous snapshot: totals only.",
	);

	const [releases, repoInfo] = await Promise.all([
		fetchAllReleases(repo, token),
		github(`/repos/${repo}`, token),
	]);
	const downloads = summarizeReleases(releases);

	let storeDays = [];
	const store = {
		tenantId: env.AZURE_AD_TENANT_ID,
		clientId: env.AZURE_AD_APPLICATION_CLIENT_ID,
		clientSecret: env.AZURE_AD_APPLICATION_SECRET,
		productId: env.MSSTORE_PRODUCT_ID,
	};
	if (Object.values(store).every(Boolean)) {
		try {
			const rows = await fetchStoreRows({ ...store, now });
			storeDays = storeDaysToSend(rows, previous?.storeSentDays ?? [], now);
		} catch (err) {
			// The GitHub numbers still go out; the Store days are retried next run.
			console.log(`::warning::Store acquisitions skipped: ${err.message}`);
		}
	} else {
		console.log("Store credentials or MSSTORE_PRODUCT_ID not set: Store acquisitions skipped.");
	}

	const { events, snapshot } = buildEvents({
		downloads,
		stars: repoInfo.stargazers_count,
		storeDays,
		previous,
		now,
	});
	for (const e of events) {
		const p = e.properties;
		console.log(
			`${e.event} ${p.os ?? ""} ${p.file_type ?? p.day ?? ""} total=${p.total ?? "-"} delta=${p.delta ?? "-"}`,
		);
	}

	if (dryRun) {
		console.log(`Dry run: ${events.length} events not sent.`);
	} else {
		const res = await fetch(POSTHOG_BATCH_URL, {
			method: "POST",
			headers: { "content-type": "application/json" },
			body: JSON.stringify({ api_key: POSTHOG_TOKEN, batch: events }),
		});
		if (!res.ok) throw new Error(`PostHog answered ${res.status}: ${await res.text()}`);
		console.log(`Sent ${events.length} events to PostHog.`);
	}
	await writeFile(statePath, `${JSON.stringify(snapshot, null, "\t")}\n`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
	main().catch((err) => {
		console.error(err);
		process.exit(1);
	});
}
