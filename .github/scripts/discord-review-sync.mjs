import { pathToFileURL } from "node:url";
import { info, setFailed, warning } from "@actions/core";
import { context, getOctokit } from "@actions/github";
import { postChannelMessage } from "./discord-bot-api.mjs";
import {
	cleanDescription,
	desiredStatusTag,
	extractThreadId,
	NO_MENTIONS,
	safePatchChannel,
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

	// Read everything before posting: a failed read then posts nothing, and the next
	// run covers the same window without sending any review twice.
	const pending = [];
	for await (const { data: prs } of octokit.paginate.iterator(octokit.rest.pulls.list, {
		owner,
		repo,
		state: "open",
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
			if (fresh.length) pending.push({ pr, threadId, reviews: fresh });
		}
		if (recent.length < prs.length) break;
	}

	for (const { pr, threadId, reviews } of pending) {
		if (!(await validateThreadChannel(threadId, pr.number, { botToken, forumChannelId }))) continue;
		for (const review of reviews) {
			try {
				await postChannelMessage({
					botToken,
					channelId: threadId,
					payload: reviewMessage(pr, review, reviewerRoleId),
				});
				info(`Posted review ${review.id} on PR #${pr.number}.`);
			} catch (err) {
				warning(`Review ${review.id} on PR #${pr.number} was not posted: ${err?.message ?? err}`);
			}
		}

		const verdict = reviews.findLast((r) => ["APPROVED", "CHANGES_REQUESTED"].includes(r.state));
		if (!verdict) continue;
		const statusTag = desiredStatusTag({
			draft: pr.draft,
			reviewState: verdict.state,
			merged: false,
			closed: false,
		});
		const labelTags = tagIdsFromLabels((pr.labels || []).map((label) => label.name));
		const appliedTags = [...new Set([statusTag, ...labelTags].filter(Boolean))].slice(0, 5);
		await safePatchChannel(
			{ botToken, channelId: threadId, payload: { applied_tags: appliedTags } },
			`review ${verdict.state}`,
		);
	}
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
	main().catch((err) => setFailed(err?.message ?? String(err)));
}
