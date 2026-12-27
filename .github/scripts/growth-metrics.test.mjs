import { describe, expect, it } from "vitest";
import {
	buildEvents,
	classifyAsset,
	delta,
	historyDownloadEvents,
	historyStarDays,
	starDaysFromTotal,
	storeDaysToSend,
	storeDayUuid,
	summarizeReleases,
} from "./growth-metrics.mjs";

describe("classifyAsset", () => {
	it("sorts the installers of each platform", () => {
		expect(classifyAsset("Openscreen.Setup.2.4.0-x64.exe")).toMatchObject({
			os: "windows",
			file_type: "exe",
			includes_updates: true,
		});
		expect(classifyAsset("Openscreen-macOS-Apple-Silicon-2.4.0.dmg")).toMatchObject({
			os: "macos",
			includes_updates: false,
		});
		expect(classifyAsset("Openscreen-Mac-arm64-2.4.0.zip")).toMatchObject({
			os: "macos",
			file_type: "zip",
			includes_updates: true,
		});
		expect(classifyAsset("Openscreen-Linux-2.4.0.AppImage")?.os).toBe("linux");
		expect(classifyAsset("Openscreen-Linux-2.4.0.pacman")?.file_type).toBe("pacman");
	});

	it("leaves out update feeds and their companions", () => {
		for (const name of [
			"latest.yml",
			"latest-mac.yml",
			"Openscreen.Setup.2.4.0-x64.exe.blockmap",
			"Openscreen-Linux-2.4.0.AppImage.zsync",
		]) {
			expect(classifyAsset(name)).toBeNull();
		}
	});
});

describe("summarizeReleases", () => {
	it("adds every release, prereleases included, and skips drafts", () => {
		const totals = summarizeReleases([
			{
				assets: [
					{ name: "a-x64.exe", download_count: 10 },
					{ name: "latest.yml", download_count: 99 },
				],
			},
			{ prerelease: true, assets: [{ name: "b-arm64.exe", download_count: 2 }] },
			{ draft: true, assets: [{ name: "c.exe", download_count: 50 }] },
		]);
		expect(totals["windows:exe"].total).toBe(12);
		expect(Object.keys(totals)).toEqual(["windows:exe"]);
	});
});

describe("delta", () => {
	it("is null without a previous value and never negative", () => {
		expect(delta(5, undefined)).toBeNull();
		expect(delta(5, 3)).toBe(2);
		expect(delta(3, 5)).toBe(0);
	});
});

describe("storeDaysToSend", () => {
	const now = new Date("2026-12-17T06:00:00Z");

	it("sends settled days once, oldest first, summing rows of the same day", () => {
		const rows = [
			{ date: "2026-12-06", acquisitionQuantity: 4 },
			{ date: "2026-12-05", acquisitionQuantity: 200 },
			{ date: "2026-12-06", acquisitionQuantity: 230 },
			{ date: "2026-12-04", acquisitionQuantity: 190 },
			{ date: "2026-12-08", acquisitionQuantity: 12 },
			{ date: null, acquisitionQuantity: 9999 },
		];
		expect(storeDaysToSend(rows, ["2026-12-04"], now)).toEqual([
			{ day: "2026-12-05", count: 200 },
			{ day: "2026-12-06", count: 234 },
		]);
	});

	it("counts the field it is given", () => {
		const rows = [
			{ date: "2026-12-01T00:00:00", successfulInstallCount: 7, acquisitionQuantity: 1 },
		];
		expect(storeDaysToSend(rows, [], now, "successfulInstallCount")).toEqual([
			{ day: "2026-12-01", count: 7 },
		]);
	});
});

describe("starDaysFromTotal", () => {
	const now = new Date("2026-12-04T00:17:00Z");

	it("sends yesterday's gain once", () => {
		expect(starDaysFromTotal("2026-12-02", 8640, 8700, now)).toEqual([
			{ day: "2026-12-03", gained: 60, total: 8700, days_covered: 1 },
		]);
		expect(starDaysFromTotal("2026-12-03", 8700, 8710, now)).toEqual([]);
	});

	it("puts missed days on the last one and needs a starting total", () => {
		expect(starDaysFromTotal("2026-12-01", 8561, 8700, now)[0]).toMatchObject({
			gained: 139,
			days_covered: 2,
		});
		expect(starDaysFromTotal(null, null, 8700, now)).toEqual([]);
	});
});

describe("historyStarDays", () => {
	it("adds the running total", () => {
		expect(historyStarDays({ "2026-06-18": 3, "2026-06-17": 2 })).toEqual([
			{ day: "2026-06-17", gained: 2, total: 2 },
			{ day: "2026-06-18", gained: 3, total: 5 },
		]);
	});
});

describe("historyDownloadEvents", () => {
	it("sends each old total with a stable id and the change since the one before", () => {
		const events = historyDownloadEvents(
			[
				{ at: "2026-10-03T06:00:00.000Z", downloads: { "windows:exe": 150 } },
				{ at: "2026-10-01T06:00:00.000Z", downloads: { "windows:exe": 100 } },
			],
			{},
		);
		expect(events.map((e) => e.properties.delta)).toEqual([null, 50]);
		expect(events[1]).toMatchObject({
			timestamp: "2026-10-03T06:00:00.000Z",
			properties: { os: "windows", includes_updates: true, total: 150, hours_since_previous: 48 },
		});
		expect(events[0].uuid).not.toBe(events[1].uuid);
		expect(
			historyDownloadEvents(
				[{ at: "2026-10-01T06:00:00.000Z", downloads: { "windows:exe": 1 } }],
				{},
			)[0].uuid,
		).toBe(events[0].uuid);
	});
});

describe("buildEvents", () => {
	const now = new Date("2026-12-10T06:00:00Z");
	const downloads = {
		"windows:exe": { os: "windows", file_type: "exe", includes_updates: true, total: 1000 },
	};

	it("sends totals without deltas on the first run", () => {
		const { events, snapshot } = buildEvents({
			downloads,
			stars: 8500,
			previous: null,
			now,
		});
		expect(events.map((e) => e.event)).toEqual(["github_downloads", "github_stars"]);
		expect(events[0].properties).toMatchObject({
			total: 1000,
			delta: null,
			$process_person_profile: false,
		});
		expect(snapshot).toMatchObject({
			downloads: { "windows:exe": 1000 },
			stars: 8500,
			storeSentDays: [],
		});
	});

	it("sends the change since the previous snapshot and remembers the Store days sent", () => {
		const previous = {
			at: "2026-12-09T06:00:00Z",
			downloads: { "windows:exe": 400 },
			stars: 8490,
			storeSentDays: ["2026-10-01", "2026-12-05"],
		};
		const { events, snapshot } = buildEvents({
			downloads,
			stars: 8500,
			store: {
				msstore_acquisitions: [{ day: "2026-12-06", count: 234 }],
				msstore_installs: [{ day: "2026-12-06", count: 900 }],
			},
			storeProductId: "9MXQ1HQJL5G5",
			previous,
			now,
		});
		expect(events[0].properties).toMatchObject({ delta: 600, hours_since_previous: 24 });
		expect(events[1].properties.delta).toBe(10);
		expect(events[2]).toMatchObject({
			event: "msstore_acquisitions",
			timestamp: "2026-12-06T12:00:00.000Z",
			uuid: storeDayUuid("9MXQ1HQJL5G5", "2026-12-06"),
			properties: { delta: 234 },
		});
		expect(events[3]).toMatchObject({
			event: "msstore_installs",
			uuid: storeDayUuid("9MXQ1HQJL5G5", "2026-12-06", "msstore_installs"),
			properties: { delta: 900 },
		});
		expect(events[3].uuid).not.toBe(events[2].uuid);
		expect(snapshot.storeInstallSentDays).toEqual(["2026-12-06"]);
		// Days older than sixty days drop out of the snapshot.
		expect(snapshot.storeSentDays).toEqual(["2026-12-05", "2026-12-06"]);
	});

	it("sends the past once and remembers it", () => {
		const { events, snapshot } = buildEvents({
			downloads,
			stars: 8500,
			starHistory: [{ day: "2026-12-09", gained: 12, total: 8500 }],
			downloadHistory: [{ at: "2026-10-01T06:00:00.000Z", downloads: { "windows:exe": 100 } }],
			storeHistoryDone: true,
			previous: null,
			now,
		});
		expect(events.map((e) => e.event)).toEqual([
			"github_downloads",
			"github_downloads",
			"github_stars",
			"github_stars_daily",
		]);
		expect(events[0].properties.backfill).toBe(true);
		expect(events[3]).toMatchObject({
			timestamp: "2026-12-09T12:00:00.000Z",
			properties: { delta: 12, total: 8500 },
		});
		expect(snapshot).toMatchObject({
			starsDailyThrough: "2026-12-09",
			starsDailyTotal: 8500,
			downloadHistorySent: true,
			storeHistorySent: true,
		});
	});
});

describe("storeDayUuid", () => {
	it("is a stable UUID per product and day", () => {
		const id = storeDayUuid("9MXQ1HQJL5G5", "2026-12-06");
		expect(id).toMatch(/^[0-9a-f]{8}-[0-9a-f]{4}-5[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/);
		expect(storeDayUuid("9MXQ1HQJL5G5", "2026-12-06")).toBe(id);
		expect(storeDayUuid("9MXQ1HQJL5G5", "2026-12-07")).not.toBe(id);
	});
});
