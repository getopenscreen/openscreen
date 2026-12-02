import { rm } from "node:fs/promises";
import { ipcMain } from "electron";
import {
	type VoiceTreatmentProgress,
	type VoiceTreatmentRequest,
	type VoiceTreatmentResult,
	voiceTreatmentModes,
} from "../../src/lib/ai-edition/voiceTreatment";
import {
	availableVoiceTreatments,
	processVoiceTreatment,
	VoiceTreatmentError,
} from "./voiceTreatment";

interface Options {
	readableApprovedPath(path: string): string | null;
	approveFilePath(path: string): void;
	outputRoot(): string;
	measurePreviewGain(path: string): Promise<number | null>;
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
		typeof input.preview === "boolean"
	);
}

export function registerVoiceTreatment(options: Options) {
	let active: { id: string; owner: number; abort: AbortController } | undefined;
	const previews = new Map<number, string>();
	const owners = new Set<number>();
	const discard = async (owner: number) => {
		const directory = previews.get(owner);
		previews.delete(owner);
		if (directory) await rm(directory, { recursive: true, force: true }).catch(() => undefined);
	};

	ipcMain.handle("available-voice-treatments", () => availableVoiceTreatments());
	ipcMain.handle("cancel-voice-treatment", (event, id: unknown) => {
		if (active && active.owner === event.sender.id && active.id === id) active.abort.abort();
	});
	ipcMain.handle("discard-voice-preview", (event) => discard(event.sender.id));
	ipcMain.handle(
		"run-voice-treatment",
		async (event, request: unknown): Promise<VoiceTreatmentResult> => {
			if (!validRequest(request)) return { success: false, code: "unsupported" };
			const sourcePath = options.readableApprovedPath(request.sourcePath);
			if (!sourcePath) return { success: false, code: "unsupported" };
			if (active) return { success: false, code: "busy" };

			const owner = event.sender.id;
			const abort = new AbortController();
			active = { owner, id: request.id, abort };
			if (!owners.has(owner)) {
				owners.add(owner);
				event.sender.once("destroyed", () => {
					if (active?.owner === owner) active.abort.abort();
					void discard(owner);
					owners.delete(owner);
				});
			}
			let lastPhase: VoiceTreatmentProgress["phase"] | undefined;
			let lastUpdate = 0;
			try {
				if (request.preview) await discard(owner);
				const result = await processVoiceTreatment(
					{ ...request, sourcePath },
					options.outputRoot(),
					abort.signal,
					{
						measurePreviewGain: options.measurePreviewGain,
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
					previews.set(owner, result.directory);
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
