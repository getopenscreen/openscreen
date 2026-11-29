// The optional "Made with OpenScreen" credit an export can carry: a small caption in the
// bottom-right corner over the last seconds of the video. Off unless the user turns it on in
// the export dialog. OpenScreen never watermarks a video on its own (README, site).
//
// It is an ordinary text annotation added to a copy of the document for the export only, so
// it goes through the same scene, the same compositor and the same text renderer as any
// callout the user places, and the project on disk never sees it.

import type { AxcutAnnotationRegion, AxcutDocument } from "@/lib/ai-edition/schema";
import { resolveClipSourceEndSec } from "@/lib/ai-edition/timeline/clipDuration";
import { anchoredToRawSpanSec } from "@/lib/ai-edition/timeline/timelineMap";
import { findRawClipForSegment } from "@/lib/ai-edition/timeline/virtual-preview";
import { resolveVisibleClips } from "@/native/sceneDescription";

/** The brand name, so the same in every locale. */
export const MADE_WITH_CREDIT_TEXT = "Made with OpenScreen";

/** How long the credit stays on screen, in source seconds of the last kept segment. */
export const MADE_WITH_CREDIT_SECONDS = 3;

export const MADE_WITH_CREDIT_ID = "openscreen-made-with-credit";

/** Where a visit from a shared video lands. `ref=made-with` is what the site's analytics count;
 *  `utm_source` names the place it was shared to. Nothing about the user rides along. */
export function madeWithLink(source: string): string {
	return `https://getopenscreen.com/?ref=made-with&utm_source=${encodeURIComponent(source)}`;
}

/** The text an "X" share opens with: the user attaches the video and edits the rest. */
export function madeWithShareText(): string {
	return `🎬 ${MADE_WITH_CREDIT_TEXT} ${madeWithLink("app-x")}`;
}

/** X's composer, prefilled. It cannot attach a file: the user drops the exported video in. */
export function madeWithShareUrl(): string {
	return `https://x.com/intent/post?text=${encodeURIComponent(madeWithShareText())}`;
}

// Sized in pixels at the 1080-pixel reference height the annotation font size is measured
// against (`annotationScale.ts`), then turned into percentages of the output frame.
const FONT_SIZE = 26;
const BOX_HEIGHT = 48;
// A proportional sans averages a little over half an em per character; the box is the text's
// width plus room on both sides, so the background never clips a glyph.
const BOX_WIDTH = MADE_WITH_CREDIT_TEXT.length * FONT_SIZE * 0.56 + 40;
const MARGIN = 28;
const REFERENCE_HEIGHT = 1080;

/**
 * `document` with the credit added over the end of its last kept segment, in a frame of
 * `aspect` (width / height). The same document when there is nothing to put it on.
 */
export function withMadeWithCredit(document: AxcutDocument, aspect: number): AxcutDocument {
	const segments = resolveVisibleClips(document);
	const last = segments[segments.length - 1];
	if (!last) return document;
	const rawClip = findRawClipForSegment(last, document.timeline.clips);
	if (!rawClip) return document;
	const asset = document.assets.find((a) => a.id === last.assetId);
	const sourceEndSec = resolveClipSourceEndSec(last, asset);
	const sourceStartSec = Math.max(last.sourceStartSec, sourceEndSec - MADE_WITH_CREDIT_SECONDS);
	if (!(sourceEndSec > sourceStartSec)) return document;

	const frameWidth = REFERENCE_HEIGHT * (Number.isFinite(aspect) && aspect > 0 ? aspect : 16 / 9);
	const width = Math.min(90, (BOX_WIDTH / frameWidth) * 100);
	const height = (BOX_HEIGHT / REFERENCE_HEIGHT) * 100;
	const marginX = (MARGIN / frameWidth) * 100;
	const marginY = (MARGIN / REFERENCE_HEIGHT) * 100;

	const anchor = { clipId: rawClip.id, sourceStartSec, sourceEndSec };
	const span = anchoredToRawSpanSec(anchor, document.timeline.clips);
	if (!span) return document;
	const annotations = document.annotations ?? [];
	const credit: AxcutAnnotationRegion = {
		id: MADE_WITH_CREDIT_ID,
		startMs: Math.round(span.startSec * 1000),
		endMs: Math.round(span.endSec * 1000),
		...anchor,
		type: "text",
		content: MADE_WITH_CREDIT_TEXT,
		space: "frame",
		position: {
			x: Math.max(0, 100 - width - marginX),
			y: Math.max(0, 100 - height - marginY),
		},
		size: { width, height },
		style: {
			color: "#ffffff",
			backgroundColor: "rgba(0, 0, 0, 0.55)",
			fontSize: FONT_SIZE,
			fontFamily: "Inter",
			fontWeight: "bold",
			fontStyle: "normal",
			textDecoration: "none",
			textAlign: "center",
			textAnimation: "fade",
		},
		// Above every annotation of the user's, so a callout at the end never hides it.
		zIndex: annotations.reduce((max, a) => Math.max(max, a.zIndex + 1), 0),
	};
	return { ...document, annotations: [...annotations, credit] };
}
