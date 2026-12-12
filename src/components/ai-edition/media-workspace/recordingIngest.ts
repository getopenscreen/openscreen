import type { AxcutAsset, AxcutDocument } from "@/lib/ai-edition/schema";
import { basename, findAssetByPath, normalizePathKey } from "./mediaWorkspaceTypes";

export interface ProjectStoreSnapshot {
	projectId: string | null;
	document: AxcutDocument | null;
}

export interface RecordingIngestDeps {
	getProjectState: () => ProjectStoreSnapshot;
	addAsset: (path: string, label?: string) => Promise<AxcutAsset | null>;
	/**
	 * Append the resolved asset to the timeline. May return `false` when the
	 * insertion did not commit (e.g. save failed or was superseded).
	 */
	onAddToTimeline: (assetId: string) => Promise<boolean | undefined> | Promise<void>;
}

export type EnsureAssetResult =
	| { status: "ready"; asset: AxcutAsset; imported: boolean }
	| { status: "no_project" }
	| { status: "aborted" };

export type AddRecordingResult =
	| { status: "added"; asset: AxcutAsset; imported: boolean }
	| { status: "no_project" }
	| { status: "aborted" };

function identityKeysFor(projectId: string, filePath: string, normalizedPath?: string): string[] {
	const rawKey = `${projectId}::${normalizePathKey(filePath)}`;
	if (!normalizedPath) return [rawKey];
	const canonicalKey = `${projectId}::${normalizePathKey(normalizedPath)}`;
	return canonicalKey === rawKey ? [rawKey] : [rawKey, canonicalKey];
}

/**
 * Coordinates importing directory recordings into the active project and
 * appending them to the timeline without duplicate assets, race-condition
 * double imports, concurrent document clobbering, or cross-project writes.
 */
export function createRecordingIngestCoordinator() {
	const inFlightImports = new Map<string, Promise<EnsureAssetResult>>();
	const inFlightTimelineAdds = new Set<string>();
	const inFlightTimelineAssetIds = new Set<string>();
	const projectImportChain = new Map<string, Promise<unknown>>();

	function serializeProjectImport<T>(projectId: string, task: () => Promise<T>): Promise<T> {
		const previous = projectImportChain.get(projectId) ?? Promise.resolve();
		const next = previous.then(task);
		const settled = next.then(
			() => undefined,
			() => undefined,
		);
		projectImportChain.set(projectId, settled);
		void settled.finally(() => {
			if (projectImportChain.get(projectId) === settled) {
				projectImportChain.delete(projectId);
			}
		});
		return next;
	}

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

		const keys = identityKeysFor(originatingProjectId, filePath, options?.normalizedPath);
		for (const key of keys) {
			const pending = inFlightImports.get(key);
			if (pending) return pending;
		}

		const job: Promise<EnsureAssetResult> = serializeProjectImport(
			originatingProjectId,
			async () => {
				const beforeImport = deps.getProjectState();
				if (beforeImport.projectId !== originatingProjectId || !beforeImport.document) {
					return { status: "aborted" };
				}
				const alreadyThere = findAssetByPath(
					beforeImport.document,
					filePath,
					options?.normalizedPath,
				);
				if (alreadyThere) {
					return { status: "ready", asset: alreadyThere, imported: false };
				}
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
			},
		);

		for (const key of keys) {
			inFlightImports.set(key, job);
		}
		try {
			return await job;
		} finally {
			for (const key of keys) {
				if (inFlightImports.get(key) === job) {
					inFlightImports.delete(key);
				}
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

		const keys = identityKeysFor(originatingProjectId, filePath, options?.normalizedPath);
		// Prevent duplicate timeline submissions while the same recording is still being imported/added.
		if (keys.some((key) => inFlightTimelineAdds.has(key))) {
			return { status: "aborted" };
		}

		for (const key of keys) inFlightTimelineAdds.add(key);
		let pendingAssetKey: string | null = null;
		try {
			const ensured = await ensureImported(filePath, deps, options);
			if (ensured.status !== "ready") {
				return ensured;
			}
			pendingAssetKey = `${originatingProjectId}::${ensured.asset.id}`;
			inFlightTimelineAssetIds.add(pendingAssetKey);
			const latest = deps.getProjectState();
			if (
				latest.projectId !== originatingProjectId ||
				!latest.document ||
				!latest.document.assets.some((asset) => asset.id === ensured.asset.id)
			) {
				return { status: "aborted" };
			}
			const inserted = await deps.onAddToTimeline(ensured.asset.id);
			if (inserted === false) {
				return { status: "aborted" };
			}
			return { status: "added", asset: ensured.asset, imported: ensured.imported };
		} finally {
			for (const key of keys) inFlightTimelineAdds.delete(key);
			if (pendingAssetKey) inFlightTimelineAssetIds.delete(pendingAssetKey);
		}
	}

	return {
		ensureImported,
		addPathToTimeline,
		isPendingPath(projectId: string | null, filePath: string, normalizedPath?: string): boolean {
			if (!projectId) return false;
			return identityKeysFor(projectId, filePath, normalizedPath).some(
				(key) => inFlightImports.has(key) || inFlightTimelineAdds.has(key),
			);
		},
		isPendingAsset(projectId: string | null, assetId: string, originalPath?: string): boolean {
			if (!projectId) return false;
			if (inFlightTimelineAssetIds.has(`${projectId}::${assetId}`)) return true;
			if (
				originalPath &&
				inFlightTimelineAdds.has(`${projectId}::${normalizePathKey(originalPath)}`)
			) {
				return true;
			}
			return false;
		},
	};
}

export type RecordingIngestCoordinator = ReturnType<typeof createRecordingIngestCoordinator>;
