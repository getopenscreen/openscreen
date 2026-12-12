import { rmSync } from "node:fs";
import { rm, writeFile } from "node:fs/promises";
import path from "node:path";
import { app, ipcMain } from "electron";
import {
	type VoiceTreatmentMode,
	type VoiceTreatmentProgress,
	type VoiceTreatmentRequest,
	type VoiceTreatmentResult,
	voiceTreatmentModes,
} from "../../src/lib/ai-edition/voiceTreatment";
import {
	availableVoiceTreatments,
	type ElevenLabsIsolateFn,
	processVoiceTreatment,
	VoiceTreatmentError,
} from "./voiceTreatment";

interface Options {
	readableApprovedPath(path: string): string | null;
	approveFilePath(path: string): void;
	outputRoot(): string;
	measurePreviewGain(path: string): Promise<number | null>;
	hasElevenLabsKey?: () => boolean;
	isolateWithElevenLabs?: ElevenLabsIsolateFn;
}

function validScope(scope: unknown): scope is string {
	return typeof scope === "string" && /^[a-zA-Z0-9-]{1,80}$/.test(scope);
}

function validRequest(value: unknown): value is VoiceTreatmentRequest {
	if (!value || typeof value !== "object") return false;
	const input = value as Partial<VoiceTreatmentRequest>;
	return (
		typeof input.id === "string" &&
		/^[a-zA-Z0-9-]{1,80}$/.test(input.id) &&
		typeof input.sourcePath === "string" &&
		voiceTreatmentModes.some((mode) => mode === input.mode) &&
		typeof input.video === "boolean" &&
		typeof input.preview === "boolean" &&
		(!input.preview || validScope(input.previewScope)) &&
		(input.projectId === undefined ||
			(typeof input.projectId === "string" && /^[a-zA-Z0-9_-]{1,120}$/.test(input.projectId)))
	);
}

export function registerVoiceTreatment(options: Options) {
	let active:
		| { id: string; owner: number; abort: AbortController; previewScope?: string }
		| undefined;
	const previews = new Map<string, Map<VoiceTreatmentMode, string>>();
	const owners = new Set<number>();
	const pendingOutputs = new Map<string, string>();
	async function discard(key: string) {
		const directories = previews.get(key);
		previews.delete(key);
		if (directories) {
			await Promise.all(
				[...directories.values()].map((directory) =>
					rm(directory, { recursive: true, force: true }).catch(() => undefined),
				),
			);
		}
	}

	// Electron can exit immediately after the last window closes. Finish removing these
	// small, tracked preview files before the process goes away.
	function discardClosingPreviews(owner?: number) {
		for (const [key, directories] of previews) {
			if (owner !== undefined && !key.startsWith(owner + ":")) continue;
			previews.delete(key);
			for (const directory of directories.values()) {
				try {
					rmSync(directory, { recursive: true, force: true, maxRetries: 2, retryDelay: 25 });
				} catch {
					// A file still held by the renderer may be removed after it releases its handle.
					void rm(directory, { recursive: true, force: true }).catch(() => undefined);
				}
			}
		}
	}

	app.once("will-quit", () => discardClosingPreviews());

	ipcMain.handle("available-voice-treatments", () =>
		availableVoiceTreatments({ hasElevenLabsKey: options.hasElevenLabsKey }),
	);
	ipcMain.handle("cancel-voice-treatment", (event, id: unknown) => {
		if (active && active.owner === event.sender.id && active.id === id) active.abort.abort();
	});
	ipcMain.handle("discard-voice-preview", (event, scope: unknown) => {
		if (!validScope(scope)) return;
		if (active?.owner === event.sender.id && active.previewScope === scope) active.abort.abort();
		return discard(event.sender.id + ":" + scope);
	});
	ipcMain.handle("release-voice-treatment", async (event, id: unknown, adopted: unknown) => {
		if (!validScope(id) || typeof adopted !== "boolean") return;
		const key = event.sender.id + ":" + id;
		const directory = pendingOutputs.get(key);
		if (!directory) return;
		pendingOutputs.delete(key);
		if (!adopted) await rm(directory, { recursive: true, force: true });
	});

	ipcMain.handle(
		"run-voice-treatment",
		async (event, request: unknown): Promise<VoiceTreatmentResult> => {
			if (!validRequest(request)) return { success: false, code: "unsupported" };
			const sourcePath = options.readableApprovedPath(request.sourcePath);
			if (!sourcePath) return { success: false, code: "unsupported" };
			if (active) return { success: false, code: "busy" };

			const owner = event.sender.id;
			const abort = new AbortController();
			active = {
				owner,
				id: request.id,
				abort,
				previewScope: request.preview ? request.previewScope : undefined,
			};
			if (!owners.has(owner)) {
				owners.add(owner);
				event.sender.once("destroyed", () => {
					if (active?.owner === owner) active.abort.abort();
					discardClosingPreviews(owner);
					// An acknowledged save may already be on disk even if the renderer closed
					// before replying. Leave its files and drop only the in-memory IPC lease.
					for (const key of pendingOutputs.keys()) {
						if (key.startsWith(owner + ":")) pendingOutputs.delete(key);
					}
					owners.delete(owner);
				});
			}
			let lastPhase: VoiceTreatmentProgress["phase"] | undefined;
			let lastUpdate = 0;
			try {
				const result = await processVoiceTreatment(
					{ ...request, sourcePath },
					options.outputRoot(),
					abort.signal,
					{
						measurePreviewGain: options.measurePreviewGain,
						isolateWithElevenLabs: options.isolateWithElevenLabs,
						report: (phase, fraction) => {
							const now = performance.now();
							if (lastPhase === phase && now - lastUpdate < 100) return;
							if (event.sender.isDestroyed() || abort.signal.aborted) return;
							lastPhase = phase;
							lastUpdate = now;
							event.sender.send("voice-treatment-progress", {
								id: request.id,
								phase,
								fraction,
							} satisfies VoiceTreatmentProgress);
						},
					},
				);
				if (abort.signal.aborted) {
					await rm(result.directory, { recursive: true, force: true });
					return { success: false, cancelled: true };
				}
				options.approveFilePath(result.path);
				if (result.originalPreviewPath) {
					options.approveFilePath(result.originalPreviewPath);
					const key = owner + ":" + request.previewScope;
					const entries = previews.get(key) ?? new Map<VoiceTreatmentMode, string>();
					const previous = entries.get(request.mode);
					entries.set(request.mode, result.directory);
					previews.set(key, entries);
					if (previous) void rm(previous, { recursive: true, force: true }).catch(() => undefined);
				} else {
					if (request.projectId) {
						try {
							await writeFile(
								path.join(result.directory, "voice-project.json"),
								JSON.stringify({ projectId: request.projectId }),
							);
						} catch (error) {
							await rm(result.directory, { recursive: true, force: true }).catch(() => undefined);
							throw error;
						}
					}
					if (abort.signal.aborted) {
						await rm(result.directory, { recursive: true, force: true });
						return { success: false, cancelled: true };
					}
					pendingOutputs.set(owner + ":" + request.id, result.directory);
				}
				return {
					success: true,
					path: result.path,
					originalPreviewPath: result.originalPreviewPath,
				};
			} catch (error) {
				if (abort.signal.aborted) return { success: false, cancelled: true };
				console.error("Voice treatment failed:", error);
				return {
					success: false,
					code: error instanceof VoiceTreatmentError ? error.code : undefined,
				};
			} finally {
				active = undefined;
			}
		},
	);
}
