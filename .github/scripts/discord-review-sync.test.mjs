import { describe, expect, it } from "vitest";
import { reviewStateOf } from "./discord-pr-shared.mjs";
import {
	notYetPosted,
	reviewMessage,
	reviewsToPost,
	reviewWindow,
} from "./discord-review-sync.mjs";

const at = (time) => `2026-12-23T${time}Z`;

describe("review window", () => {
	it("starts where the previous successful run stopped", () => {
		expect(reviewWindow(at("10:00:00"), at("10:30:00"))).toEqual({
			since: Date.parse(at("10:00:00")),
			until: Date.parse(at("10:30:00")),
		});
	});

	it("looks back a day at most", () => {
		const day = Date.parse("2026-12-22T10:30:00Z");
		expect(reviewWindow(undefined, at("10:30:00")).since).toBe(day);
		expect(reviewWindow("2026-11-01T00:00:00Z", at("10:30:00")).since).toBe(day);
	});
});

describe("reviews to post", () => {
	const window = reviewWindow(at("10:00:00"), at("10:30:00"));
	const review = (submitted_at, state = "APPROVED", body = "") => ({ submitted_at, state, body });

	it("posts a review on a window boundary exactly once", () => {
		const boundary = review(at("10:30:00"));
		const next = reviewWindow(at("10:30:00"), at("11:00:00"));
		expect(reviewsToPost([boundary], window)).toHaveLength(1);
		expect(reviewsToPost([boundary], next)).toHaveLength(0);
	});

	it("skips pending reviews and empty comment reviews", () => {
		const kept = review(at("10:10:00"), "COMMENTED", "Looks close");
		const all = [review(undefined, "PENDING"), review(at("10:10:00"), "COMMENTED"), kept];
		expect(reviewsToPost(all, window)).toEqual([kept]);
	});
});

describe("review message", () => {
	it("names the reviewer role on requested changes and pings nobody from the text", () => {
		const message = reviewMessage(
			{ number: 7, html_url: "https://example.test/7" },
			{ state: "CHANGES_REQUESTED", user: { login: "dana" }, body: "@everyone" },
			"42",
		);
		expect(message.content).toBe("🧪 Review CHANGES_REQUESTED by **dana** on PR #7 <@&42>");
		expect(message.allowed_mentions).toEqual({ parse: [] });
	});
});

describe("after an interrupted run", () => {
	it("sends only the reviews missing from the thread", () => {
		const sent = { state: "APPROVED", html_url: "https://example.test/7#review-1" };
		const missing = { state: "APPROVED", html_url: "https://example.test/7#review-2" };
		const thread = [{ content: "hello" }, reviewMessage({ number: 7 }, sent, "")];
		expect(notYetPosted([sent, missing], thread)).toEqual([missing]);
	});
});

describe("status tag", () => {
	it("keeps requested changes over a later approval", () => {
		expect(reviewStateOf([{ state: "CHANGES_REQUESTED" }, { state: "APPROVED" }])).toBe(
			"CHANGES_REQUESTED",
		);
	});
});
