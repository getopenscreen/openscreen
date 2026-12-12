// Silent stretches of a recording's audio, for the editor's "cut the silences" offer
// (issue #1552). The audio is decoded the way the waveform and the transcript decode it
// (`streamMono16kPcm`: media clock, every audio stream summed), so a silence found here
// lines up with what the timeline draws and what the export plays.
//
// WHY NOT A FIXED FLOOR. `electron/mcp/audio-report.ts` calls anything under -60 dBFS
// "nothing is heard", which is right for a rendered export, where a pause is digital
// zero. A real microphone is never at zero: the pause between two sentences sits at room
// tone, around -50 to -40 dBFS, so a fixed -60 floor almost never fires on a recording.
// The floor has to come from the recording itself, which is why the threshold below is
// placed between that recording's own quietest and loudest windows.
//
// MEMORY. One level per 20 ms window is kept (180 000 floats an hour), never the samples:
// the PCM for that hour would be ~230 MB.

import path from "node:path";
import {
	FfmpegUnavailableError,
	MediaUnreadableError,
	NoAudioTrackError,
	SAMPLE_RATE,
	streamMono16kPcm,
} from "../stt/extractAudio";
import { STT_MEDIA_UNREADABLE } from "../stt/transcriptionContract";

export interface SilentStretch {
	startSec: number;
	endSec: number;
}

/** IPC reply. */
export interface DetectSilencesResult {
	success: boolean;
	/** Silent stretches of the file's own audio, in its source seconds (the media clock),
	 *  sorted, disjoint, each at least MIN_SILENCE_SEC long, NOT padded. Empty when the file has
	 *  no audio track or nothing audible to measure a pause against. */
	silences?: SilentStretch[];
	/** Length of the decoded audio in seconds. */
	durationSec?: number;
	message?: string;
}

/** The same definition of dead air as `electron/mcp/audio-report.ts`: shorter is a breath
 *  between two words. */
export const MIN_SILENCE_SEC = 0.5;

/** Level is measured per window of this length: short enough that an edge lands within
 *  20 ms of the truth, long enough for a stable RMS (320 samples). */
const WINDOW_SAMPLES = Math.round(SAMPLE_RATE * 0.02);
const MIN_SILENCE_SAMPLES = Math.round(MIN_SILENCE_SEC * SAMPLE_RATE);

/** Under this a window is digital silence: ffmpeg's padding for audio that starts late, a
 *  muted source, an encoder's exact zeros. It is silent whatever the rest of the file does,
 *  and it is left out of the percentiles so a long run of zeros cannot drag the floor down
 *  to nothing. 16-bit quantisation noise is around -98 dBFS, so this clears it. */
const DIGITAL_SILENCE_DB = -90;

/** The quietest and loudest ends of what is audible: the floor is room tone when pauses and
 *  breaths are at least 5% of the windows, and the loud end is the speech.
 *
 *  The loud end is the 99th percentile, not the 95th, because a clip is not always mostly
 *  sound: two seconds of speech in a minute of room tone (3% of the windows) put the 95th
 *  percentile on the room tone itself, found no spread, and reported nothing, where the
 *  99th lands on the speech and finds both silences around it. */
const FLOOR_PERCENTILE = 0.05;
const LOUD_PERCENTILE = 0.99;

/** Less than this between the floor and the loud end and no pause stands out: continuous
 *  music or speech, or noise alone. Cutting inside that would be cutting content. */
const MIN_SPREAD_DB = 15;

/** Where a pause stops and sound begins: this far above the floor, a quarter of the spread
 *  but never under 6 dB or over 10.
 *
 *  What the threshold has to clear is the room tone's own fluctuation, a few dB, and nothing
 *  else; it must stay below the soft tail of a word. The loud end follows speech peaks, so a
 *  fixed share of the spread climbs into soft speech whenever the speech is loud. Measured
 *  on real TTS speech at about -20 dBFS: over room tone at -42 dBFS, with the floor at -43.6
 *  and the loud end at -11.9, 35% of the spread put the threshold at -32.5, above word tails
 *  at -33.5 and -33.2, so two silences began 65-75 ms early and a cut kept 75-85 ms of air
 *  instead of 150. Over room tone at -50 dBFS the tails stood above that fixture's threshold
 *  (-37.7) and the edges were within 5 ms. Now the same two recordings give -35.7 and -41.7. */
const MIN_MARGIN_DB = 6;
const MAX_MARGIN_DB = 10;
const MARGIN_FRACTION = 0.25;

function percentile(sorted: Float32Array, p: number): number {
	return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

/**
 * Finds the silent stretches of a mono 16 kHz signal fed to it in chunks of any size.
 *
 * The rule: a window is silent when it is digital silence, or when it is under a
 * threshold a margin above the file's own floor (a quarter of its spread, from
 * `MIN_MARGIN_DB` to `MAX_MARGIN_DB`). A silence is a run of silent windows of at least
 * `MIN_SILENCE_SEC`.
 *
 * When the floor and the loud end are less than `MIN_SPREAD_DB` apart nothing in the file
 * is a pause against the rest, and then only digital silence counts. Reporting nothing at
 * all there lost real silences: speech with gaps of exact zeros and no room tone has its
 * breaths at zero too, so the percentiles see only speech, the spread comes out under the
 * limit, and a 2 s gap of zeros went unreported. Zeros are not a judgement about loudness,
 * so they stay silence whatever the rest of the file does. Noise alone and sound with no
 * pause in it contain no zeros, so for them this still reports nothing.
 */
export class SilenceDetector {
	/** dBFS of every closed window, grown by doubling. */
	private levels = new Float32Array(4096);
	private windows = 0;
	/** The window being filled. */
	private sumSquares = 0;
	private filled = 0;
	/** Every sample seen, the unclosed window's included. */
	private samples = 0;

	push(chunk: Float32Array): void {
		let at = 0;
		while (at < chunk.length) {
			const take = Math.min(chunk.length - at, WINDOW_SAMPLES - this.filled);
			let sum = this.sumSquares;
			for (const end = at + take; at < end; at++) {
				const v = chunk[at];
				sum += v * v;
			}
			this.sumSquares = sum;
			this.filled += take;
			this.samples += take;
			if (this.filled === WINDOW_SAMPLES) this.closeWindow();
		}
	}

	/** Safe to call more than once. */
	finish(): { silences: SilentStretch[]; durationSec: number } {
		// A tail under half a window is too few samples to rate; one over it is a window of its own.
		if (this.filled * 2 >= WINDOW_SAMPLES) this.closeWindow();
		const durationSec = this.samples / SAMPLE_RATE;
		const levels = this.levels.subarray(0, this.windows);

		// Exact zeros are stored as -Infinity, so they fall under the line with everything else there.
		const audible = levels.filter((db) => db >= DIGITAL_SILENCE_DB);
		// Nothing above digital silence: a silent clip (a still image's, a muted capture). There is
		// no pause to find in it, and offering to cut all of it would be offering to delete the clip.
		if (audible.length === 0) return { silences: [], durationSec };
		audible.sort();
		const floor = percentile(audible, FLOOR_PERCENTILE);
		const loud = percentile(audible, LOUD_PERCENTILE);
		const threshold =
			loud - floor >= MIN_SPREAD_DB
				? floor + Math.min(MAX_MARGIN_DB, Math.max(MIN_MARGIN_DB, MARGIN_FRACTION * (loud - floor)))
				: DIGITAL_SILENCE_DB;

		const silences: SilentStretch[] = [];
		let runStart = -1;
		for (let w = 0; w <= this.windows; w++) {
			if (w < this.windows && !(levels[w] >= threshold)) {
				if (runStart < 0) runStart = w;
				continue;
			}
			if (runStart < 0) continue;
			const startSample = runStart * WINDOW_SAMPLES;
			// A run that reaches the last window goes to the end of the audio, not to the end of a
			// window that may be only part there.
			const endSample = w === this.windows ? this.samples : w * WINDOW_SAMPLES;
			if (endSample - startSample >= MIN_SILENCE_SAMPLES) {
				silences.push({ startSec: startSample / SAMPLE_RATE, endSec: endSample / SAMPLE_RATE });
			}
			runStart = -1;
		}
		return { silences, durationSec };
	}

	private closeWindow(): void {
		if (this.windows === this.levels.length) {
			const grown = new Float32Array(this.levels.length * 2);
			grown.set(this.levels);
			this.levels = grown;
		}
		const meanSquare = this.sumSquares / this.filled;
		this.levels[this.windows++] = meanSquare > 0 ? 10 * Math.log10(meanSquare) : -Infinity;
		this.sumSquares = 0;
		this.filled = 0;
	}
}

/**
 * What ffmpeg prints when it could not open the input at all (n8.1: `Error opening input: No
 * such file or directory`, `moov atom not found`, `Invalid data found when processing input`;
 * older builds print `<file>: No such file or directory`), as opposed to opening it and
 * finding no audio in it (`Output file does not contain any stream`).
 *
 * The decoder files both under `NoAudioTrackError`, because for a transcript they mean the
 * same thing. Here they must not: a recording that was moved, deleted or damaged has to
 * say so, not report "no silences".
 */
const INPUT_UNUSABLE =
	/No such file|Invalid data found|moov atom not found|Permission denied|Operation not permitted|Is a directory|Input\/output error|Error opening input\b/i;

/**
 * What ffmpeg prints when it opened the input and found no audio stream to decode: a video-only
 * file (n8.1: `Output file does not contain any stream`) or a stream map that selects nothing
 * (`Stream map '0:a' matches no streams`). Only this is evidence that there is nothing to cut;
 * the decoder files every other exit with nothing decoded under `NoAudioTrackError` too, a
 * kill from outside with an empty stderr among them.
 */
const NO_AUDIO_STREAM = /does not contain any stream|matches no streams/i;

/** The stderr tail an error carries after the file it names; the decoder's own wording. */
function detailOf(error: Error, filePath: string): string {
	const named = [
		`No decodable audio in ${filePath}`,
		`${STT_MEDIA_UNREADABLE}: cannot read ${filePath}`,
	].find((prefix) => error.message.startsWith(prefix));
	return named ? error.message.slice(named.length).replace(/^:\s*/, "") : error.message;
}

/** One line a person can read: the line that says why, without ffmpeg's `[in#0 @ 000…]`
 *  prefix, and the file named by its base name. */
function reasonOf(detail: string, filePath: string): string {
	const base = path.basename(filePath);
	const lines = detail
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter(Boolean);
	const line = lines.find((l) => INPUT_UNUSABLE.test(l)) ?? lines[0] ?? "";
	const reason = line
		.replace(/^\[[^\]]*\]\s*/, "")
		.replace(/^Error opening input:\s*/, "")
		.split(filePath)
		.join(base)
		.trim();
	// Older ffmpeg leads with the file name: `a.mp4: No such file or directory`.
	const unnamed = reason.startsWith(`${base}:`) ? reason.slice(base.length + 1).trim() : reason;
	// Nothing left to say: an ffmpeg killed from outside prints nothing, and "could not be
	// opened" would be wrong for it.
	return unnamed || "ffmpeg stopped without saying why";
}

/**
 * The failure as a sentence for the editor's toast: no internal prefixes, and the file by its
 * base name, because the message is shown to a person and may be pasted into a report.
 */
function failureMessage(error: unknown, filePath: string): string {
	if (error instanceof FfmpegUnavailableError) {
		return "ffmpeg is missing: reinstall OpenScreen, or set OPENSCREEN_FFMPEG_PATH to an ffmpeg executable.";
	}
	const base = path.basename(filePath);
	if (error instanceof NoAudioTrackError || error instanceof MediaUnreadableError) {
		return `Cannot read ${base}: ${reasonOf(detailOf(error, filePath), filePath)}`;
	}
	const message = error instanceof Error ? error.message : String(error);
	return message.split(filePath).join(base);
}

/**
 * Silent stretches of `filePath`, streamed through ffmpeg so the audio is never held:
 * an hour of it would be ~230 MB of samples against 700 KB of levels.
 */
export async function detectSilences(filePath: string): Promise<DetectSilencesResult> {
	const detector = new SilenceDetector();
	try {
		// Clean exit required: transcription keeps the samples of a file whose decode died halfway,
		// but silences for the decoded prefix would be offered as the whole file's.
		await streamMono16kPcm(filePath, (chunk) => detector.push(chunk), { requireCleanExit: true });
	} catch (error) {
		// A clip with no audio track is not a failure: there is simply nothing to cut. That is
		// said only by ffmpeg's own wording for it. A file that could not be opened is a failure,
		// and so is an exit with nothing decoded that says neither, though the decoder reports
		// all three the same way.
		if (error instanceof NoAudioTrackError) {
			const detail = detailOf(error, filePath);
			if (NO_AUDIO_STREAM.test(detail) && !INPUT_UNUSABLE.test(detail)) {
				return { success: true, silences: [], durationSec: 0 };
			}
		}
		return { success: false, message: failureMessage(error, filePath) };
	}
	const { silences, durationSec } = detector.finish();
	return { success: true, silences, durationSec };
}
