import { warning } from "@actions/core";
import { patchChannel } from "./discord-bot-api.mjs";

const THREAD_MARKER_REGEX = /<!--\s*discord-thread-id:(\d+)\s*-->/i;

const TAGS = {
	open: "1493976692967080096",
	draft: "1493976782028935279",
	ready: "1493976833626996756",
	changes: "1493976909875515564",
	approved: "1493976951038152764",
	merged: "1493977049709281320",
	closed: "1493977108102516786",
};

const labelTagMap = {
	bug: "1493977562773458975",
	enhancement: "1493977619216207993",
	documentation: "1493978565153394830",
};

export function cleanDescription(text, maxLen = 3500) {
	if (!text) return "No description provided.";
	const normalized = text
		.replace(/\r\n/g, "\n")
		.replace(/\n{3,}/g, "\n\n")
		.trim();
	if (normalized.length <= maxLen) return normalized;
	return `${normalized.slice(0, maxLen - 1)}…`;
}

export function trimThreadName(name) {
	return name.length > 95 ? name.slice(0, 95) : name;
}

export function extractThreadId(body) {
	if (!body) return null;
	const match = body.match(THREAD_MARKER_REGEX);
	return match ? match[1] : null;
}

export function upsertThreadMarker(body, threadId) {
	const cleaned = (body || "").replace(THREAD_MARKER_REGEX, "").trim();
	return `${cleaned}\n\n<!-- discord-thread-id:${threadId} -->`.trim();
}

export const NO_MENTIONS = { allowed_mentions: { parse: [] } };

export async function safePatchChannel(args, contextLabel) {
	try {
		await patchChannel(args);
	} catch (err) {
		warning(
			`Discord thread patch failed for ${contextLabel} (continuing): ${err && err.message ? err.message : err}`,
		);
	}
}

export function desiredStatusTag(prState) {
	if (prState.merged && TAGS.merged) return TAGS.merged;
	if (prState.closed && !prState.merged && TAGS.closed) return TAGS.closed;
	if (prState.reviewState === "CHANGES_REQUESTED" && TAGS.changes) return TAGS.changes;
	if (prState.reviewState === "APPROVED" && TAGS.approved) return TAGS.approved;
	if (prState.draft && TAGS.draft) return TAGS.draft;
	if (!prState.draft && TAGS.ready) return TAGS.ready;
	return TAGS.open || null;
}

export function tagIdsFromLabels(labels) {
	const out = [];
	for (const label of labels) {
		const mapped = labelTagMap[label.toLowerCase()] || labelTagMap[label];
		if (mapped) out.push(String(mapped));
	}
	return out;
}

/** Each reviewer's latest verdict counts; a comment leaves their verdict as it was. */
export function reviewStateOf(reviews) {
	const verdicts = new Map();
	for (const review of reviews) {
		const state = (review.state || "").toUpperCase();
		if (["APPROVED", "CHANGES_REQUESTED", "DISMISSED"].includes(state)) {
			verdicts.set(review.user?.login, state);
		}
	}
	const states = new Set(verdicts.values());
	if (states.has("CHANGES_REQUESTED")) return "CHANGES_REQUESTED";
	if (states.has("APPROVED")) return "APPROVED";
	return "NONE";
}
