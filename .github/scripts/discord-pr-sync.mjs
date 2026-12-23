import { info, warning } from "@actions/core";
import { context, getOctokit } from "@actions/github";
import { createForumThread, postChannelMessage } from "./discord-bot-api.mjs";
import {
	cleanDescription,
	desiredStatusTag,
	extractThreadId,
	NO_MENTIONS,
	safePatchChannel,
	tagIdsFromLabels,
	trimThreadName,
	upsertThreadMarker,
} from "./discord-pr-shared.mjs";
import { validateThreadChannel } from "./discord-thread-validator.mjs";

const botToken = (process.env.DISCORD_BOT_TOKEN || "").trim();
const reviewerRoleId = (process.env.DISCORD_REVIEWER_ROLE_ID || "").trim();
const forumChannelId = (process.env.DISCORD_PR_FORUM_CHANNEL_ID || "").trim();
const alertChannelId = (process.env.DISCORD_ALERT_CHANNEL_ID || "").trim();

async function getPullRequest(octokit) {
	if (context.eventName === "pull_request_target") {
		return context.payload.pull_request || null;
	}
	if (context.eventName === "issue_comment") {
		const issue = context.payload.issue;
		if (!issue?.pull_request) return null;
		const { data } = await octokit.rest.pulls.get({
			owner: context.repo.owner,
			repo: context.repo.repo,
			pull_number: issue.number,
		});
		return data;
	}
	return null;
}

async function getReviewState(octokit, owner, repo, pullNumber) {
	const { data } = await octokit.rest.pulls.listReviews({
		owner,
		repo,
		pull_number: pullNumber,
		per_page: 100,
	});
	let hasChanges = false;
	let hasApproved = false;
	for (const r of data) {
		const s = (r.state || "").toUpperCase();
		if (s === "CHANGES_REQUESTED") hasChanges = true;
		if (s === "APPROVED") hasApproved = true;
	}
	if (hasChanges) return "CHANGES_REQUESTED";
	if (hasApproved) return "APPROVED";
	return "NONE";
}

async function main() {
	try {
		const octokit = getOctokit(process.env.GITHUB_TOKEN);

		const pr = await getPullRequest(octokit);
		if (!pr) {
			info("No PR context found. Skipping.");
			return;
		}

		if (!botToken || !forumChannelId) {
			warning(
				`Discord sync skipped: bot token or forum channel id unavailable for event '${context.eventName}'. ` +
					"Set DISCORD_BOT_TOKEN (secret) and DISCORD_PR_FORUM_CHANNEL_ID (variable).",
			);
			return;
		}

		const action = context.payload.action || "";
		const owner = context.repo.owner;
		const repo = context.repo.repo;
		const number = pr.number;
		const title = pr.title;
		const author = pr.user?.login || "unknown";
		const url = pr.html_url;
		const authorUrl = pr.user?.html_url || "";
		const authorAvatar = pr.user?.avatar_url || "";
		const base = pr.base?.ref || "";
		const head = pr.head?.ref || "";
		const repoFullName = pr.base?.repo?.full_name || `${owner}/${repo}`;
		const labels = (pr.labels || []).map((l) => l.name);
		const body = (pr.body || "").trim();
		const reviewState = await getReviewState(octokit, owner, repo, number);

		let threadId = extractThreadId(body);
		const shouldCreateThread =
			context.eventName === "pull_request_target" &&
			["opened", "reopened", "ready_for_review"].includes(action) &&
			!threadId;

		if (shouldCreateThread) {
			const fields = [
				{ name: "PR", value: `[#${number}](${url})`, inline: true },
				{ name: "Author", value: `[${author}](${authorUrl || url})`, inline: true },
				{ name: "Status", value: pr.draft ? "Draft" : "Open", inline: true },
				{ name: "Branches", value: `\`${head}\` -> \`${base}\``, inline: true },
				{ name: "Changes", value: `+${pr.additions} / -${pr.deletions}`, inline: true },
				{ name: "Files Changed", value: String(pr.changed_files), inline: true },
			];

			if (labels.length) {
				fields.push({
					name: "Labels",
					value: labels.map((l) => `\`${l}\``).join(" "),
					inline: false,
				});
			}

			const statusTag = desiredStatusTag({
				draft: pr.draft,
				reviewState,
				merged: false,
				closed: false,
			});
			const mappedLabelTags = tagIdsFromLabels(labels);
			const appliedTags = [...new Set([statusTag, ...mappedLabelTags].filter(Boolean))].slice(0, 5);

			const createPayload = {
				name: trimThreadName(`PR #${number} - ${title}`),
				auto_archive_duration: 4320,
				applied_tags: appliedTags,
				message: {
					content:
						action === "ready_for_review"
							? "🔔 PR is now ready for review"
							: "🔔 New pull request opened",
					embeds: [
						{
							title: `PR #${number}: ${title}`,
							url,
							description: cleanDescription(body),
							color: pr.draft ? 15105570 : 1998671,
							author: {
								name: author,
								url: authorUrl || undefined,
								icon_url: authorAvatar || undefined,
							},
							fields,
							footer: { text: repoFullName },
							timestamp: new Date().toISOString(),
						},
					],
					allowed_mentions: { parse: [] },
				},
			};

			const thread = await createForumThread({
				botToken,
				forumChannelId,
				payload: createPayload,
			});
			const createdThreadId = thread?.id || null;
			if (createdThreadId) {
				const updatedBody = upsertThreadMarker(body, createdThreadId);
				await octokit.rest.pulls.update({
					owner,
					repo,
					pull_number: number,
					body: updatedBody,
				});
				info(`Created Discord thread ${createdThreadId} and stored mapping.`);
			} else {
				warning("Discord thread created but id missing in response.");
			}
			return;
		}

		if (!threadId) {
			info("No mapped Discord thread ID found; skipping update event.");
			return;
		}

		if (!(await validateThreadChannel(threadId, number, { botToken, forumChannelId }))) {
			info("Thread ID in PR body failed channel validation; ignoring marker.");
			return;
		}

		if (
			context.eventName === "pull_request_target" &&
			["edited", "labeled", "unlabeled", "ready_for_review", "converted_to_draft"].includes(action)
		) {
			const statusTag = desiredStatusTag({
				draft: action === "converted_to_draft" ? true : pr.draft,
				reviewState,
				merged: false,
				closed: false,
			});
			const mappedLabelTags = tagIdsFromLabels(labels);
			const appliedTags = [...new Set([statusTag, ...mappedLabelTags].filter(Boolean))].slice(0, 5);
			await safePatchChannel(
				{
					botToken,
					channelId: threadId,
					payload: {
						name: trimThreadName(`PR #${number} - ${title}`),
						...(appliedTags.length ? { applied_tags: appliedTags } : {}),
					},
				},
				`tag refresh on ${action}`,
			);
		}

		let updateMessage = null;
		let updateEmbed = null;

		if (context.eventName === "pull_request_target") {
			if (action === "synchronize") {
				const { data: commits } = await octokit.rest.pulls.listCommits({
					owner,
					repo,
					pull_number: number,
					per_page: 5,
				});
				const list =
					commits
						.map((c) => `- \`${c.sha.slice(0, 7)}\` ${c.commit.message.split("\n")[0]}`)
						.join("\n") || "- No commit details";
				updateMessage = `🧩 New commits pushed to PR #${number}`;
				updateEmbed = {
					title: `Commit Update • PR #${number}`,
					url: `${url}/files`,
					description: `${list}`,
					color: 1998671,
					footer: { text: repoFullName },
					timestamp: new Date().toISOString(),
				};
			} else if (action === "edited") {
				updateMessage = `✏️ PR #${number} details were edited`;
				updateEmbed = {
					title: `PR Updated • #${number}`,
					url,
					description: cleanDescription(body, 1200),
					color: 1998671,
					timestamp: new Date().toISOString(),
				};
			} else if (action === "closed") {
				const isMerged = !!pr.merged;
				const statusTag = desiredStatusTag({
					draft: false,
					reviewState,
					merged: isMerged,
					closed: true,
				});
				const mappedLabelTags = tagIdsFromLabels(labels);
				const appliedTags = [...new Set([statusTag, ...mappedLabelTags].filter(Boolean))].slice(
					0,
					5,
				);
				await safePatchChannel(
					{
						botToken,
						channelId: threadId,
						payload: {
							...(appliedTags.length ? { applied_tags: appliedTags } : {}),
							...(isMerged ? { archived: true, locked: true } : {}),
						},
					},
					`close (${isMerged ? "merged" : "closed without merge"})`,
				);

				updateMessage = isMerged
					? `✅ PR #${number} was merged`
					: `🛑 PR #${number} was closed without merge`;
				updateEmbed = {
					title: isMerged ? `Merged • PR #${number}` : `Closed • PR #${number}`,
					url,
					description: isMerged
						? "This PR has been merged into the base branch."
						: "This PR was closed before merge.",
					color: isMerged ? 5763719 : 15158332,
					timestamp: new Date().toISOString(),
				};
			} else if (action === "ready_for_review") {
				updateMessage = `🚀 PR #${number} moved from draft to ready for review`;
				if (reviewerRoleId) updateMessage += ` <@&${reviewerRoleId}>`;
			} else if (action === "converted_to_draft") {
				updateMessage = `📝 PR #${number} converted to draft`;
			}
		} else if (context.eventName === "issue_comment") {
			const comment = context.payload.comment;
			if (comment) {
				const commenter = comment.user?.login || "user";
				updateMessage = `💬 New comment by **${commenter}** on PR #${number}`;
				updateEmbed = {
					title: `New PR Comment • #${number}`,
					url: comment.html_url || url,
					description: cleanDescription(comment.body || "No comment body.", 1000),
					color: 1998671,
					timestamp: new Date().toISOString(),
				};
			}
		}

		if (!updateMessage && !updateEmbed) {
			info("No Discord update message for this event/action. Skipping.");
			return;
		}

		const payload = { content: updateMessage || "", ...NO_MENTIONS };
		if (updateEmbed) payload.embeds = [updateEmbed];
		await postChannelMessage({ botToken, channelId: threadId, payload });
		info(`Posted update to Discord thread ${threadId}.`);
	} catch (err) {
		const msg = err && err.message ? err.message : String(err);
		warning(
			`Discord sync failed, but this optional automation will not block PR validation: ${msg}`,
		);

		if (alertChannelId) {
			try {
				await postChannelMessage({
					botToken,
					channelId: alertChannelId,
					payload: {
						content: `⚠️ PR->Discord sync failed\n${msg}\nRun: ${context.serverUrl}/${context.repo.owner}/${context.repo.repo}/actions/runs/${context.runId}`,
						...NO_MENTIONS,
					},
				});
			} catch (alertErr) {
				warning(
					`Failed to send alert message: ${alertErr && alertErr.message ? alertErr.message : alertErr}`,
				);
			}
		}
	}
}

main();
