import { formatBytes } from "@/utils/formatBytes";

/** Approximate combined size of Whisper small q8_0 + Silero VAD (fallback if IPC fails). */
const DEFAULT_STT_DOWNLOAD_BYTES = 264_885_098;

/**
 * Ask the user for explicit approval before downloading the Whisper and Silero VAD
 * models, showing the approximate download size. Returns `true` immediately when the
 * models are already cached or when the preload bridge does not expose `getModelsInfo`.
 */
export async function confirmSttModelDownload(
	formatPrompt: (size: string) => string,
): Promise<boolean> {
	const getModelsInfo =
		typeof window !== "undefined" ? window.electronAPI?.stt?.getModelsInfo : undefined;
	if (typeof getModelsInfo !== "function") return true;

	const info = await getModelsInfo().catch(() => null);
	if (info?.modelsPresent) return true;

	const bytes = info?.downloadBytes ?? DEFAULT_STT_DOWNLOAD_BYTES;
	return window.confirm(formatPrompt(formatBytes(bytes)));
}
