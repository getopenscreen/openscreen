import { pathToFileURL } from "node:url";
import { info, setFailed, warning } from "@actions/core";
import { context, getOctokit } from "@actions/github";
import { listChannelMessages, patchChannel, postChannelMessage } from "./discord-bot-api.mjs";
import {
	cleanDescription,
	desiredStatusTag,
	extractThreadId,
	NO_MENTIONS,
	reviewStateOf,
	tagIdsFromLabels,
} from "./discord-pr-shared.mjs";
import { validateThreadChannel } from "./discord-thread-validator.mjs";

const WORKFLOW_FILE = "discord-review-sync.yml";
const MAX_LOOKBACK_MS = 24 * 60 * 60 * 1000;

/**
 * The window runs from the previous successful run's creation to this run's, so
 * consecutive windows touch without overlapping. A first run, or one after a long
 * outage, looks back a day at most rather than replaying old reviews.
 */
export function reviewWindow(previousCreatedAt, currentCreatedAt) {
	const until = Date.parse(currentCreatedAt);
	const oldest = until - MAX_LOOKBACK_MS;
	const previous = previousCreatedAt ? Date.parse(previousCreatedAt) : oldest;
	return { since: Math.max(previous, oldest), until };
}

/** Reviews worth a message. Replying to an inline comment creates an empty COMMENTED review. */
export function reviewsToPost(reviews, { since, until }) {
	return reviews.filter((review) => {
		const submitted = Date.parse(review.submitted_at || "");
		if (!(submitted > since && submitted <= until)) return false;
		return review.state !== "COMMENTED" || Boolean((review.body || "").trim());
	});
}

export function reviewMessage(pr, review, reviewerRoleId) {
	const state = (review.state || "commented").toUpperCase();
	const mention = state === "CHANGES_REQUESTED" && reviewerRoleId ? ` <@&${reviewerRoleId}>` : "";
	return {
		content: `🧪 Review ${state} by **${review.user?.login || "reviewer"}** on PR #${pr.number}${mention}`,
		embeds: [
			{
				title: `Review ${state} • PR #${pr.number}`,
				url: review.html_url || pr.html_url,
				description: cleanDescription(review.body || "No review note.", 1000),
				color: state === "APPROVED" ? 5763719 : state === "CHANGES_REQUESTED" ? 15158332 : 1998671,
				timestamp: review.submitted_at,
			},
		],
		...NO_MENTIONS,
	};
}

/** Reviews whose link is not in the thread yet, so a window can be read twice. */
export function notYetPosted(reviews, messages) {
	const posted = new Set(messages.flatMap((m) => (m.embeds || []).map((embed) => embed.url)));
	return reviews.filter((review) => !posted.has(review.html_url));
}

async function main() {
	const botToken = (process.env.DISCORD_BOT_TOKEN || "").trim();
	const forumChannelId = (process.env.DISCORD_PR_FORUM_CHANNEL_ID || "").trim();
	const reviewerRoleId = (process.env.DISCORD_REVIEWER_ROLE_ID || "").trim();
	if (!botToken || !forumChannelId) {
		throw new Error("DISCORD_BOT_TOKEN and DISCORD_PR_FORUM_CHANNEL_ID must both be set.");
	}

	const octokit = getOctokit(process.env.GITHUB_TOKEN);
	const { owner, repo } = context.repo;
	const { data: run } = await octokit.rest.actions.getWorkflowRun({
		owner,
		repo,
		run_id: context.runId,
	});
	const { data: previous } = await octokit.rest.actions.listWorkflowRuns({
		owner,
		repo,
		workflow_id: WORKFLOW_FILE,
		branch: "main",
		status: "success",
		per_page: 1,
	});
	const window = reviewWindow(previous.workflow_runs[0]?.created_at, run.created_at);

	// Closed pull requests count too: one is often merged minutes after its approval.
	const pending = [];
	for await (const { data: prs } of octokit.paginate.iterator(octokit.rest.pulls.list, {
		owner,
		repo,
		state: "all",
		sort: "updated",
		direction: "desc",
		per_page: 100,
	})) {
		const recent = prs.filter((pr) => Date.parse(pr.updated_at) > window.since);
		for (const pr of recent) {
			const threadId = extractThreadId(pr.body);
			if (!threadId) continue;
			const reviews = await octokit.paginate(octokit.rest.pulls.listReviews, {
				owner,
				repo,
				pull_number: pr.number,
				per_page: 100,
			});
			const fresh = reviewsToPost(reviews, window);
			if (fresh.length) pending.push({ number: pr.number, threadId, all: reviews, fresh });
		}
		if (recent.length < prs.length) break;
	}

	// A failure fails the run, so the next one starts from the same point and tries
	// again; what did get through is recognised in the thread and not sent twice.
	// The archive state and the tag are written on every attempt, so a retry mends them.
	const failures = [];
	for (const { number, threadId, all, fresh } of pending) {
		if (!(await validateThreadChannel(threadId, number, { botToken, forumChannelId }))) continue;
		try {
			const messages = await listChannelMessages({ botToken, channelId: threadId });
			const unsent = notYetPosted(fresh, messages);

			// Read again: the list above can be minutes old, and the thread of a merged
			// pull request is archived and locked, which refuses new messages.
			const { data: pr } = await octokit.rest.pulls.get({ owner, repo, pull_number: number });
			if (pr.merged && unsent.length) {
				await patchChannel({ botToken, channelId: threadId, payload: { archived: false } });
			}
			try {
				for (const review of unsent) {
					await postChannelMessage({
						botToken,
						channelId: threadId,
						payload: reviewMessage(pr, review, reviewerRoleId),
					});
					info(`Posted review ${review.id} on PR #${number}.`);
				}
			} finally {
				if (pr.merged) {
					await patchChannel({
						botToken,
						channelId: threadId,
						payload: { archived: true, locked: true },
					});
				}
			}

			const reviewState = reviewStateOf(all);
			if (pr.state !== "open" || reviewState === "NONE") continue;
			const statusTag = desiredStatusTag({
				draft: pr.draft,
				reviewState,
				merged: false,
				closed: false,
			});
			const labelTags = tagIdsFromLabels((pr.labels || []).map((label) => label.name));
			const appliedTags = [...new Set([statusTag, ...labelTags].filter(Boolean))].slice(0, 5);
			await patchChannel({
				botToken,
				channelId: threadId,
				payload: { applied_tags: appliedTags },
			});
		} catch (err) {
			failures.push(number);
			warning(`Reviews of PR #${number} were not all posted: ${err?.message ?? err}`);
		}
	}
	if (failures.length) {
		throw new Error(`Reviews left to post on PR ${failures.map((n) => `#${n}`).join(", ")}.`);
	}
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	main().catch((err) => setFailed(err?.message ?? String(err)));
}
