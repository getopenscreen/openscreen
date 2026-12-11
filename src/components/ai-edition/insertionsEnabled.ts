/**
 * Whether a word can be inserted or edited in the transcript.
 *
 * Enabled in DEV builds OR whenever at least one cloud or local TTS provider is ready
 * (configured Google/ElevenLabs/HeyGen credential or downloaded Kokoro/Piper model).
 * Release builds with no TTS provider configured remain gated so dead placeholder media
 * is never silently written to a project.
 */

let ttsInsertionAvailable = false;

export function setTtsInsertionAvailable(available: boolean): void {
	ttsInsertionAvailable = available;
}

export function isTtsInsertionAvailable(): boolean {
	return ttsInsertionAvailable;
}

export function insertionsEnabled(ttsAvailable = ttsInsertionAvailable): boolean {
	return Boolean(import.meta.env.DEV || ttsAvailable);
}
