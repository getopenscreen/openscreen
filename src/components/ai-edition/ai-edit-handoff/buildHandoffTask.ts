import type { AxcutDocument } from "@/lib/ai-edition/schema";
import { formatSeconds } from "@/lib/ai-edition/timeline/format";
import { HANDOFF_ACTIONS, type HandoffAction, type HandoffCopy } from "./handoffCopy";

export { HANDOFF_ACTION_GROUPS, HANDOFF_ACTIONS, type HandoffAction } from "./handoffCopy";

export function includesFileDelivery(actions: readonly HandoffAction[]) {
	return actions.some((action) => action === "translate" || action === "export");
}

function relevantAssets(document: AxcutDocument) {
	const referencedIds = new Set([
		...document.timeline.clips.map((clip) => clip.assetId),
		...document.audioTracks.map((track) => track.assetId),
	]);
	return referencedIds.size > 0
		? document.assets.filter((asset) => referencedIds.has(asset.id))
		: document.assets;
}

export function projectHasCamera(document: AxcutDocument): boolean {
	return relevantAssets(document).some((asset) => asset.cameraTrack != null);
}

export type TranscriptReadiness = "ready" | "partial" | "none";

export interface ProjectCapabilities {
	clipCount: number;
	assetCount: number;
	transcript: TranscriptReadiness;
	hasWebcam: boolean;
	hasVocabulary: boolean;
}

export function projectCapabilities(document: AxcutDocument): ProjectCapabilities {
	const assets = relevantAssets(document);
	const transcriptAssetIds = new Set(document.transcripts.map((t) => t.assetId));
	const transcribedCount = assets.filter((asset) => transcriptAssetIds.has(asset.id)).length;
	const transcript: TranscriptReadiness =
		assets.length > 0 && transcribedCount === assets.length
			? "ready"
			: transcribedCount > 0
				? "partial"
				: "none";
	return {
		clipCount: document.timeline.clips.length,
		assetCount: document.assets.length,
		transcript,
		hasWebcam: projectHasCamera(document),
		hasVocabulary: Boolean(document.project.vocabulary?.trim()),
	};
}

export function projectFileBasename(filePath: string): string {
	const parts = filePath.split(/[\\/]/);
	return parts[parts.length - 1] || filePath;
}

function clipOverviewText(document: AxcutDocument, copy: HandoffCopy): string {
	const clips = document.timeline.clips;
	if (clips.length === 0) return copy.task.noClips;
	const assetLabels = new Map(document.assets.map((asset) => [asset.id, asset.label]));
	return clips
		.map((clip, index) => {
			const label = clip.reason?.trim() || assetLabels.get(clip.assetId) || clip.assetId;
			const durationSec = Math.max(0, clip.timelineEndSec - clip.timelineStartSec);
			return `#${index + 1} ${label} (${formatSeconds(durationSec)})`;
		})
		.join(" → ");
}

interface HandoffDraft {
	goal: string;
	actions: readonly HandoffAction[];
	outputDirectory: string | null;
	projectPath: string | null | undefined;
}

export function buildHandoffTask(
	document: AxcutDocument,
	draft: HandoffDraft,
	copy: HandoffCopy,
): string | null {
	const goal = draft.goal.trim();
	const hasWebcam = projectHasCamera(document);
	const actions = HANDOFF_ACTIONS.filter(
		(action) => draft.actions.includes(action) && (action !== "layout" || hasWebcam),
	);
	if (!goal && actions.length === 0) return null;

	const { task } = copy;
	const projectFileValue = draft.projectPath
		? JSON.stringify(draft.projectPath)
		: copy.pathUnavailable;
	const vocabulary = document.project.vocabulary?.trim();

	const headerLines = [
		task.intro,
		`- ${task.projectTitle}: ${document.project.title}`,
		`- ${task.projectId}: ${document.project.id}`,
		`- ${task.projectFile}: ${projectFileValue}`,
		`- ${task.timelineOverview}: ${clipOverviewText(document, copy)}`,
		...(vocabulary ? [`- ${task.vocabulary}: ${vocabulary}`] : []),
	];

	const sections = [headerLines.join("\n")];

	if (goal) {
		sections.push(`${task.goalHeading}\n${goal}`);
	}

	if (actions.length > 0) {
		const steps = actions.map((action, index) => `${index + 1}. ${task.actionsText[action]}`);
		sections.push(`${task.actionsHeading}\n${steps.join("\n")}`);
	}

	if (includesFileDelivery(actions)) {
		sections.push(
			draft.outputDirectory
				? `${task.deliveryHeading}\n${copy.outputDirectory}: ${JSON.stringify(draft.outputDirectory)}\n${task.outputInstructions}`
				: `${task.deliveryHeading}\n${task.noOutputDirectory}`,
		);
	}

	const checkRule = actions.includes("audio") ? task.ruleVisualAndAudioCheck : task.ruleVisualCheck;
	sections.push(
		[task.rulesHeading, task.ruleInspectAndCheckpoint, checkRule, task.ruleReport].join("\n"),
	);

	return sections.join("\n\n");
}
