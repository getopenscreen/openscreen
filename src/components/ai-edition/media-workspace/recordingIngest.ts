import type { AxcutAsset, AxcutDocument } from "@/lib/ai-edition/schema";
import { basename, findAssetByPath, normalizePathKey } from "./mediaWorkspaceTypes";

export interface ProjectStoreSnapshot {
	projectId: string | null;
	document: AxcutDocument | null;
}

export interface RecordingIngestDeps {
	getProjectState: () => ProjectStoreSnapshot;
	addAsset: (path: string, label?: string) => Promise<AxcutAsset | null>;
	onAddToTimeline: (assetId: string) => Promise<void>;
}

export type EnsureAssetResult =
	| { status: "ready"; asset: AxcutAsset; imported: boolean }
	| { status: "no_project" }
	| { status: "aborted" };

export type AddRecordingResult =
	| { status: "added"; asset: AxcutAsset; imported: boolean }
	| { status: "no_project" }
	| { status: "aborted" };

/**
 * Coordinates importing directory recordings into the active project and
 * appending them to the timeline without duplicate assets, race-condition
 * double imports, or cross-project writes.
 */
export function createRecordingIngestCoordinator() {
	const inFlightImports = new Map<string, Promise<EnsureAssetResult>>();
	const inFlightTimelineAdds = new Set<string>();

	async function ensureImported(
		filePath: string,
		deps: Pick<RecordingIngestDeps, "getProjectState" | "addAsset">,
		options?: { normalizedPath?: string; label?: string },
	): Promise<EnsureAssetResult> {
		const initial = deps.getProjectState();
		const originatingProjectId = initial.projectId;
		if (!originatingProjectId || !initial.document) {
			return { status: "no_project" };
		}

		const existing = findAssetByPath(initial.document, filePath, options?.normalizedPath);
		if (existing) {
			return { status: "ready", asset: existing, imported: false };
		}

		const dedupeKey = `${originatingProjectId}::${normalizePathKey(options?.normalizedPath ?? filePath)}`;
		const pending = inFlightImports.get(dedupeKey);
		if (pending) {
			return pending;
		}

		const job: Promise<EnsureAssetResult> = (async () => {
			const label = options?.label?.trim() || basename(filePath);
			const added = await deps.addAsset(filePath, label);
			const latest = deps.getProjectState();
			if (
				!added ||
				latest.projectId !== originatingProjectId ||
				!latest.document ||
				!latest.document.assets.some((asset) => asset.id === added.id)
			) {
				return { status: "aborted" };
			}
			return { status: "ready", asset: added, imported: true };
		})();

		inFlightImports.set(dedupeKey, job);
		try {
			return await job;
		} finally {
			if (inFlightImports.get(dedupeKey) === job) {
				inFlightImports.delete(dedupeKey);
			}
		}
	}

	async function addPathToTimeline(
		filePath: string,
		deps: RecordingIngestDeps,
		options?: { normalizedPath?: string; label?: string },
	): Promise<AddRecordingResult> {
		const initial = deps.getProjectState();
		const originatingProjectId = initial.projectId;
		if (!originatingProjectId || !initial.document) {
			return { status: "no_project" };
		}

		const pathKey = `${originatingProjectId}::${normalizePathKey(options?.normalizedPath ?? filePath)}`;
		// Prevent duplicate timeline submissions while the same recording is still being imported/added.
		if (inFlightTimelineAdds.has(pathKey)) {
			return { status: "aborted" };
		}

		inFlightTimelineAdds.add(pathKey);
		try {
			const ensured = await ensureImported(filePath, deps, options);
			if (ensured.status !== "ready") {
				return ensured;
			}
			const latest = deps.getProjectState();
			if (
				latest.projectId !== originatingProjectId ||
				!latest.document ||
				!latest.document.assets.some((asset) => asset.id === ensured.asset.id)
			) {
				return { status: "aborted" };
			}
			await deps.onAddToTimeline(ensured.asset.id);
			return { status: "added", asset: ensured.asset, imported: ensured.imported };
		} finally {
			inFlightTimelineAdds.delete(pathKey);
		}
	}

	return {
		ensureImported,
		addPathToTimeline,
		isPendingPath(projectId: string | null, filePath: string, normalizedPath?: string): boolean {
			if (!projectId) return false;
			const key = `${projectId}::${normalizePathKey(normalizedPath ?? filePath)}`;
			return inFlightImports.has(key) || inFlightTimelineAdds.has(key);
		},
	};
}

export type RecordingIngestCoordinator = ReturnType<typeof createRecordingIngestCoordinator>;
