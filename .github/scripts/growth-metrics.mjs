// Daily growth snapshot sent to PostHog, so downloads, stars and Store numbers sit next to
// the app's own `app_active` pings on one dashboard.
//
// GitHub only exposes cumulative download counters (per release asset), so each run reads
// them, compares them with the previous run's snapshot and sends the difference. The
// snapshot travels between runs in the Actions cache (see growth-metrics.yml). When it is
// missing, as on the first run, the totals still go out and the deltas are left out.
//
// Stars are sent twice: the current total each run, and the stars gained per UTC day,
// read from each stargazer's `starred_at`. The daily series goes back to the first star;
// it counts the people starring today, so a star later removed is not in it.
//
// Microsoft Store acquisitions and installs come per day from the Store analytics API,
// which lags by a few days. Each run sends the settled days it has not sent yet,
// timestamped with the day they count. That part runs only when the Azure AD app's
// credentials are set.
//
// History: the first run that does not find a series marked as sent in the snapshot sends
// its whole past: Store days since the listing went live, and from
// growth-metrics-history.json the stars per day up to 2026-12-01 and the download totals
// read by hand before this workflow existed. Later runs read only the newest stargazers. Every past event has a UUID fixed by what it counts, so a
// day sent twice is deduplicated by PostHog instead of counted twice.
//
// Nothing here identifies anyone: these are aggregate counters, sent under one fixed
// distinct_id with person profiles and GeoIP off.

import { createHash } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";

// Public by design: a project token can only send events. Same one as electron/usage-ping.ts.
const POSTHOG_TOKEN = "phc_zhJDJHBBRDAJBwSb7zf2JuQ59v6RwBN96ZksM2y4oq8C";
const POSTHOG_BATCH_URL = "https://eu.i.posthog.com/batch/";
const DISTINCT_ID = "openscreen-growth-metrics";
const HISTORY_FILE = new URL("./growth-metrics-history.json", import.meta.url);

/** Days before a Store day is sent: Microsoft adjusts its numbers for up to ten days. */
export const STORE_SETTLE_DAYS = 10;
/** How far back each run asks the Store, so a few missed runs still catch up. */
const STORE_LOOKBACK_DAYS = 24;
/** Before the Store listing went live: the first Store data is from August 2026. */
export const STORE_HISTORY_START = "2026-07-01";
/** How long the snapshot remembers a Store day as sent; longer than the lookback. */
const STORE_SENT_KEEP_DAYS = 60;

/** The two Store series: where each comes from and which field it counts. */
export const STORE_SERIES = [
	{
		event: "msstore_acquisitions",
		path: "appacquisitions",
		field: "acquisitionQuantity",
		stateKey: "storeSentDays",
	},
	{
		event: "msstore_installs",
		path: "installs",
		field: "successfulInstallCount",
		stateKey: "storeInstallSentDays",
	},
];

const UPDATED_FILE_TYPES = new Set(["exe", "zip", "appimage"]);

/**
 * What a release asset is, or null for files nobody downloads to install
 * (update feeds, blockmaps, zsync, checksums).
 * `includes_updates` marks files the in-app updater also fetches, so their
 * counts are not first installs only.
 */
export function classifyAsset(name) {
	const n = name.toLowerCase();
	const kind = (os, file_type) => ({
		os,
		file_type,
		includes_updates: UPDATED_FILE_TYPES.has(file_type),
	});
	if (n.endsWith(".exe")) return kind("windows", "exe");
	if (n.endsWith(".dmg")) return kind("macos", "dmg");
	if (n.endsWith(".zip") && n.includes("mac")) return kind("macos", "zip");
	if (n.endsWith(".appimage")) return kind("linux", "appimage");
	for (const ext of ["deb", "rpm", "pacman"]) {
		if (n.endsWith(`.${ext}`)) return kind("linux", ext);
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

/** A UUID (version 5 layout) fixed by the text, so the same fact always gets the same id. */
export function stableUuid(text) {
	const h = createHash("sha1").update(text).digest("hex");
	const variant = ((Number.parseInt(h[16], 16) & 0x3) | 0x8).toString(16);
	return `${h.slice(0, 8)}-${h.slice(8, 12)}-5${h.slice(13, 16)}-${variant}${h.slice(17, 20)}-${h.slice(20, 32)}`;
}

/** The id of one Store day of one series. Acquisitions keep the ids already sent. */
export function storeDayUuid(productId, day, event = "msstore_acquisitions") {
	return stableUuid(`${event}:${productId}:${day}`);
}

/** Store days old enough to have settled, not sent before, oldest first. */
export function storeDaysToSend(rows, sentDays, now, field = "acquisitionQuantity") {
	const cutoff = new Date(now.getTime() - STORE_SETTLE_DAYS * 86_400_000);
	const lastSettled = dayString(cutoff);
	const sent = new Set(sentDays);
	const byDay = new Map();
	for (const row of rows) {
		const day = String(row.date).slice(0, 10);
		if (day > lastSettled || sent.has(day)) continue;
		byDay.set(day, (byDay.get(day) ?? 0) + (Number(row[field]) || 0));
	}
	return [...byDay.entries()]
		.sort(([a], [b]) => a.localeCompare(b))
		.map(([day, count]) => ({ day, count }));
}

/** The stars-per-day history kept in growth-metrics-history.json, with running totals. */
export function historyStarDays(perDay) {
	let total = 0;
	return Object.keys(perDay)
		.sort()
		.map((day) => {
			total += perDay[day];
			return { day, gained: perDay[day], total };
		});
}

/**
 * Stars gained per UTC day, for the complete days after `afterDay` and before today.
 * `starredAt` must hold every star given after `afterDay`; the total at the end of a day
 * is the current count minus the stars given since. Days without a star are included,
 * so a chart shows them as zero.
 */
export function starDays(starredAt, afterDay, now, currentTotal) {
	const today = dayString(now);
	const days = starredAt.map((at) => String(at).slice(0, 10));
	const result = [];
	let d = new Date(new Date(`${afterDay}T00:00:00Z`).getTime() + 86_400_000);
	for (; dayString(d) < today; d = new Date(d.getTime() + 86_400_000)) {
		const day = dayString(d);
		result.push({
			day,
			gained: days.filter((x) => x === day).length,
			total: currentTotal - days.filter((x) => x > day).length,
		});
	}
	return result;
}

/** Download events for the totals read before this workflow existed, oldest first. */
export function historyDownloadEvents(history, common) {
	const events = [];
	const sorted = [...history].sort((a, b) => a.at.localeCompare(b.at));
	let prev = null;
	for (const snap of sorted) {
		const hoursSince = prev
			? Math.round((new Date(snap.at) - new Date(prev.at)) / 3_600_000)
			: null;
		for (const [key, total] of Object.entries(snap.downloads)) {
			const [os, file_type] = key.split(":");
			events.push({
				event: "github_downloads",
				uuid: stableUuid(`github_downloads:${key}:${snap.at}`),
				distinct_id: DISTINCT_ID,
				timestamp: new Date(snap.at).toISOString(),
				properties: {
					...common,
					os,
					file_type,
					includes_updates: UPDATED_FILE_TYPES.has(file_type),
					total,
					delta: prev ? delta(total, prev.downloads[key]) : null,
					hours_since_previous: hoursSince,
					backfill: true,
				},
			});
		}
		prev = snap;
	}
	return events;
}

/**
 * Builds the PostHog events for one run, and the snapshot the next run compares against.
 * `store` maps each Store series' event name to its days to send. `stars` is the current
 * total and `starHistory` the per-day series to send (from starDays). `downloadHistory`
 * is the list of old totals, or null when they were sent already.
 */
export function buildEvents({
	downloads,
	stars,
	starHistory = [],
	store = {},
	storeProductId,
	downloadHistory = null,
	storeHistoryDone = false,
	previous,
	now,
}) {
	const timestamp = now.toISOString();
	const common = { $process_person_profile: false, $geoip_disable: true };
	const prevDownloads = previous?.downloads ?? {};
	const hoursSince =
		previous?.at != null ? Math.round((now - new Date(previous.at)) / 3_600_000) : null;

	const events = downloadHistory ? historyDownloadEvents(downloadHistory, common) : [];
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
	for (const { day, gained, total } of starHistory) {
		events.push({
			event: "github_stars_daily",
			uuid: stableUuid(`github_stars_daily:${day}`),
			distinct_id: DISTINCT_ID,
			// Noon UTC on the day counted, so a daily chart puts it on that day.
			timestamp: `${day}T12:00:00.000Z`,
			properties: { ...common, day, delta: gained, total },
		});
	}
	const keepFrom = dayString(new Date(now.getTime() - STORE_SENT_KEEP_DAYS * 86_400_000));
	const sentState = {};
	for (const series of STORE_SERIES) {
		const days = store[series.event] ?? [];
		for (const { day, count } of days) {
			events.push({
				event: series.event,
				uuid: storeDayUuid(storeProductId, day, series.event),
				distinct_id: DISTINCT_ID,
				timestamp: `${day}T12:00:00.000Z`,
				properties: { ...common, os: "windows", day, delta: count },
			});
		}
		const sent = [...(previous?.[series.stateKey] ?? []), ...days.map((s) => s.day)];
		sentState[series.stateKey] = [...new Set(sent)].filter((d) => d >= keepFrom).sort();
	}

	const lastStarDay = starHistory.at(-1)?.day ?? previous?.starsDailyThrough ?? null;
	const snapshot = {
		at: timestamp,
		downloads: Object.fromEntries(Object.entries(downloads).map(([k, d]) => [k, d.total])),
		stars: typeof stars === "number" ? stars : previous?.stars,
		...sentState,
		starsDailyThrough: lastStarDay,
		downloadHistorySent: Boolean(downloadHistory) || Boolean(previous?.downloadHistorySent),
		storeHistorySent: storeHistoryDone || Boolean(previous?.storeHistorySent),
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

/**
 * When the most recent stargazers starred the repository, back to the first page that
 * starts on or before `afterDay`. The list is oldest first, so this reads its last pages.
 * Without a token: the list answers 403 to the workflow's token, and only a few pages
 * are read each day.
 */
async function fetchRecentStarredAt(repo, afterDay) {
	const page = async (n) => {
		const res = await fetch(
			`https://api.github.com/repos/${repo}/stargazers?per_page=100&page=${n}`,
			{
				headers: {
					accept: "application/vnd.github.star+json",
					"user-agent": "openscreen-growth-metrics",
				},
			},
		);
		if (!res.ok) throw new Error(`GitHub stargazers page ${n} answered ${res.status}`);
		return { link: res.headers.get("link") ?? "", stars: await res.json() };
	};
	const first = await page(1);
	const last = Number(first.link.match(/[?&]page=(\d+)>; rel="last"/)?.[1] ?? 1);
	const all = [];
	for (let n = last; n >= 1; n--) {
		const { stars } = n === 1 ? first : await page(n);
		all.unshift(...stars.map((s) => s.starred_at));
		if (stars.length && String(stars[0].starred_at).slice(0, 10) <= afterDay) break;
	}
	return all;
}

async function storeToken({ tenantId, clientId, clientSecret }) {
	const res = await fetch(`https://login.microsoftonline.com/${tenantId}/oauth2/token`, {
		method: "POST",
		headers: { "content-type": "application/x-www-form-urlencoded" },
		body: new URLSearchParams({
			grant_type: "client_credentials",
			client_id: clientId,
			client_secret: clientSecret,
			resource: "https://manage.devcenter.microsoft.com",
		}),
	});
	if (!res.ok) throw new Error(`Azure AD token request answered ${res.status}`);
	return (await res.json()).access_token;
}

async function fetchStoreRows({ accessToken, path, productId, start, end }) {
	let url =
		`https://manage.devcenter.microsoft.com/v1.0/my/analytics/${path}` +
		`?applicationId=${encodeURIComponent(productId)}&startDate=${start}&endDate=${end}` +
		"&aggregationLevel=day&top=10000";
	const rows = [];
	while (url) {
		let res;
		for (let attempt = 1; ; attempt++) {
			res = await fetch(url, { headers: { authorization: `Bearer ${accessToken}` } });
			if (res.status !== 429 || attempt === 5) break;
			// The Store allows few requests a minute; wait and try the same page again.
			await new Promise((r) => setTimeout(r, attempt * 5000));
		}
		if (!res.ok) throw new Error(`Store ${path} answered ${res.status}: ${await res.text()}`);
		const body = await res.json();
		rows.push(...(body.Value ?? []));
		const next = body["@nextLink"];
		url = next ? new URL(next, "https://manage.devcenter.microsoft.com/v1.0/my/").href : null;
	}
	return rows;
}

async function readJson(path) {
	try {
		return JSON.parse(await readFile(path, "utf8"));
	} catch {
		return null;
	}
}

async function sendToPostHog(events) {
	// Batches of 500, well under PostHog's request size limit.
	for (let i = 0; i < events.length; i += 500) {
		const res = await fetch(POSTHOG_BATCH_URL, {
			method: "POST",
			headers: { "content-type": "application/json" },
			body: JSON.stringify({ api_key: POSTHOG_TOKEN, batch: events.slice(i, i + 500) }),
		});
		if (!res.ok) throw new Error(`PostHog answered ${res.status}: ${await res.text()}`);
	}
}

async function main() {
	const env = process.env;
	const repo = env.GITHUB_REPOSITORY || "getopenscreen/openscreen";
	const token = env.GITHUB_TOKEN;
	const statePath = env.GROWTH_METRICS_STATE || "growth-metrics-state.json";
	const dryRun = env.DRY_RUN === "true";
	const now = new Date();

	const previous = await readJson(statePath);
	console.log(
		previous ? `Previous snapshot from ${previous.at}` : "No previous snapshot: totals only.",
	);

	const [releases, repoInfo] = await Promise.all([
		fetchAllReleases(repo, token),
		github(`/repos/${repo}`, token),
	]);
	const downloads = summarizeReleases(releases);
	const history = await readJson(HISTORY_FILE);
	const downloadHistory = previous?.downloadHistorySent ? null : history.downloads;

	let starHistory = [];
	let starsThrough = previous?.starsDailyThrough;
	if (!starsThrough) {
		starHistory = historyStarDays(history.starsPerDay);
		starsThrough = starHistory.at(-1).day;
	}
	try {
		const recent = await fetchRecentStarredAt(repo, starsThrough);
		starHistory.push(...starDays(recent, starsThrough, now, repoInfo.stargazers_count));
	} catch (err) {
		// The rest still goes out; the missing days are sent by the next run that can read them.
		console.log(`::warning::Recent stars per day skipped: ${err.message}`);
	}

	const store = {};
	let storeHistoryDone = false;
	const creds = {
		tenantId: env.AZURE_AD_TENANT_ID,
		clientId: env.AZURE_AD_APPLICATION_CLIENT_ID,
		clientSecret: env.AZURE_AD_APPLICATION_SECRET,
		productId: env.MSSTORE_PRODUCT_ID,
	};
	if (Object.values(creds).every(Boolean)) {
		const start = previous?.storeHistorySent
			? dayString(new Date(now.getTime() - STORE_LOOKBACK_DAYS * 86_400_000))
			: STORE_HISTORY_START;
		const end = dayString(now);
		let allFetched = true;
		try {
			const accessToken = await storeToken(creds);
			for (const series of STORE_SERIES) {
				try {
					const rows = await fetchStoreRows({
						accessToken,
						path: series.path,
						...creds,
						start,
						end,
					});
					console.log(`Store ${series.path}: ${rows.length} rows from ${start} to ${end}.`);
					store[series.event] = storeDaysToSend(
						rows,
						previous?.[series.stateKey] ?? [],
						now,
						series.field,
					);
				} catch (err) {
					// The rest still goes out; these days are retried next run.
					allFetched = false;
					console.log(`::warning::${series.event} skipped: ${err.message}`);
				}
			}
		} catch (err) {
			allFetched = false;
			console.log(`::warning::Store numbers skipped: ${err.message}`);
		}
		storeHistoryDone = allFetched;
	} else {
		console.log("Store credentials or MSSTORE_PRODUCT_ID not set: Store numbers skipped.");
	}

	const { events, snapshot } = buildEvents({
		downloads,
		stars: repoInfo.stargazers_count,
		starHistory,
		store,
		storeProductId: creds.productId,
		downloadHistory,
		storeHistoryDone,
		previous,
		now,
	});
	const counts = {};
	for (const e of events) counts[e.event] = (counts[e.event] ?? 0) + 1;
	console.log(`Events: ${JSON.stringify(counts)}`);
	for (const e of events) {
		const p = e.properties;
		if (p.backfill || p.day) continue;
		console.log(
			`${e.event} ${p.os ?? ""} ${p.file_type ?? p.day ?? ""} total=${p.total ?? "-"} delta=${p.delta ?? "-"}`,
		);
	}
	for (const series of STORE_SERIES) {
		const days = store[series.event] ?? [];
		if (days.length) {
			const sum = days.reduce((s, d) => s + d.count, 0);
			console.log(
				`${series.event}: ${days.length} days, ${days[0].day} to ${days.at(-1).day}, ${sum} in all`,
			);
		}
	}
	if (starHistory.length) {
		console.log(
			`github_stars_daily: ${starHistory.length} days, ${starHistory[0].day} to ${starHistory.at(-1).day}, total ${starHistory.at(-1).total}`,
		);
	}

	if (dryRun) {
		console.log(`Dry run: ${events.length} events not sent.`);
		return;
	}
	await sendToPostHog(events);
	console.log(`Sent ${events.length} events to PostHog.`);
	// Only after a real send, so the next real run still sends what a dry run saw.
	await writeFile(statePath, `${JSON.stringify(snapshot, null, "\t")}\n`);
}

if (import.meta.url === `file://${process.argv[1]}`) {
	main().catch((err) => {
		console.error(err);
		process.exit(1);
	});
}
