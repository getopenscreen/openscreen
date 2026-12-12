export const VOICE_PREVIEW_SECONDS = 8;

export const voiceTreatmentModes = ["fast", "quality", "enhance", "elevenlabs-isolation"] as const;
export type VoiceTreatmentMode = (typeof voiceTreatmentModes)[number];
export type VoiceTreatment = { path: string; mode: VoiceTreatmentMode };

// False is a rejection before saving. An interrupted save may have reached disk and must
// keep its derivative until the project can be read again.
export type CommitVoiceTreatment = (
	projectId: string | null,
	asset: { id: string; originalPath: string; voiceTreatment?: VoiceTreatment },
	treatment?: VoiceTreatment,
	resetAudio?: boolean,
) => Promise<boolean | "uncertain">;

export function voicePlaybackPath(asset: {
	originalPath: string;
	voiceTreatment?: { path: string };
}): string {
	return asset.voiceTreatment?.path ?? asset.originalPath;
}

export interface VoiceTreatmentRequest {
	id: string;
	sourcePath: string;
	mode: VoiceTreatmentMode;
	preview: boolean;
	previewScope?: string;
	projectId?: string;
	video: boolean;
}

export interface VoiceTreatmentProgress {
	id: string;
	phase: "preparing" | "downloading" | "processing" | "finishing";
	fraction?: number;
}

export type VoiceTreatmentResult =
	| { success: true; path: string; originalPreviewPath?: string }
	| { success: false; cancelled?: boolean; code?: "unavailable" | "busy" | "unsupported" };
