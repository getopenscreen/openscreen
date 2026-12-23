/** The recorder and export panels sit alongside clips of captions and agent editing. */

import { translate } from "@docusaurus/Translate";

import type { LoopName } from "../../lib/demo-loop";

export type Feature = {
	id: string;
	kicker: string;
	claim: string;
	body: string;
	fact: string;
	/** The docs page that backs the claim, first. A drawing asks nobody to
	 *  believe it; the reference is where the specification line can be
	 *  checked. A feature page, where one exists, follows it. */
	links: { to: string; label: string }[];
	/** What the drawn panel depicts, for anyone who cannot see it. Only on a
	 *  drawn band: a filmed one carries its loop's own label. */
	label?: string;
	/** A loop of the app in place of the drawing. */
	video?: LoopName;
	/** Layout only — the copy stays first in the DOM either way. */
	flip?: boolean;
};

// For translators, on every drawing's label: the panels are drawn in English,
// so the text the label quotes from them stays as drawn.
const DRAWING =
	"Describes a drawing of the app for screen readers. The drawing is in English: keep the quoted words as drawn.";

/**
 * The four bands, built at render: translate() answers in the locale being
 * rendered, so the copy cannot be a module-level constant.
 */
export function getFeatures(): Feature[] {
	return [
		{
			id: "record",
			kicker: translate({ id: "showcase.record.kicker", message: "record" }),
			claim: translate({
				id: "showcase.record.claim",
				message: "It records with the operating system, not around it.",
			}),
			body: translate({
				id: "showcase.record.body",
				message:
					"Choose a window or a screen. OpenScreen uses ScreenCaptureKit on macOS, Windows Graphics Capture on Windows, and PipeWire with the ScreenCast portal on Linux. It records the cursor separately so you can change its appearance after recording.",
			}),
			fact: translate({
				id: "showcase.record.fact",
				message:
					"ScreenCaptureKit · Windows Graphics Capture · PipeWire · system audio without an extra driver",
			}),
			links: [
				{
					to: "/docs/recording/",
					label: translate({ id: "showcase.record.link.docs", message: "Screen recording docs" }),
				},
			],
			label: translate({
				id: "showcase.record.label",
				description: DRAWING,
				message:
					"A drawing of the recorder: two capture targets side by side, Display 1 selected and a window titled Terminal beside it, then the settings for the take — ScreenCaptureKit, system audio, 1920 × 1080 at 60 fps — a microphone and a system-audio toggle, and a Start recording button.",
			}),
		},
		{
			id: "export",
			kicker: translate({ id: "showcase.export.kicker", message: "export" }),
			claim: translate({ id: "showcase.export.claim", message: "Then it writes the file." }),
			body: translate({
				id: "showcase.export.body",
				message:
					"MP4 from 720p up to source, at 24, 30 or 60, in H.264 — or a GIF. The encode runs on your machine and counts frames while it does. No queue, no account, no watermark, and the file is on disk when the bar fills.",
			}),
			fact: translate({
				id: "showcase.export.fact",
				message: "H.264 · 24, 30, 60 fps · no watermark",
			}),
			links: [
				{
					to: "/docs/export/",
					label: translate({ id: "showcase.export.link.docs", message: "Video export docs" }),
				},
			],
			label: translate({
				id: "showcase.export.label",
				description: DRAWING,
				message:
					"A drawing of the export panel: recording-1783066227227.mp4 going out as MP4 at 1080p and 60 fps, with the quality and frame rate rows above a progress bar 62 percent along reading frame 1 488 of 2 400, writing to the Movies folder.",
			}),
			flip: true,
		},
		{
			id: "captions",
			kicker: translate({ id: "showcase.captions.kicker", message: "captions" }),
			claim: translate({
				id: "showcase.captions.claim",
				message: "Transcription runs on your machine.",
			}),
			body: translate({
				id: "showcase.captions.body",
				message:
					"whisper.cpp ships with the app, and the model downloads once on first use — after that it works with the network off. The audio never leaves the laptop, and what comes back is editable text: set the typeface, the size, the color and the position, then burn it into the render.",
			}),
			// 100: the whisper.cpp codes the "Regenerate as" picker offers
			// (TRANSCRIPT_LANGUAGE_CODES in src/lib/ai-edition/schema, less "auto").
			fact: translate({
				id: "showcase.captions.fact",
				message: "whisper.cpp · 100 languages · offline after first run",
			}),
			links: [
				{
					to: "/docs/captions/",
					label: translate({
						id: "showcase.captions.link.docs",
						message: "Captions and transcript docs",
					}),
				},
				{
					to: "/features/captions/",
					label: translate({
						id: "showcase.captions.link.feature",
						message: "How local captions compare",
						description: "Link label under the panel.",
					}),
				},
			],
			video: "automatic-subtitles",
		},
		{
			id: "agent",
			kicker: translate({ id: "showcase.agent.kicker", message: "agent" }),
			claim: translate({
				id: "showcase.agent.claim",
				message: "Describe the edit. The agent makes it.",
			}),
			body: translate({
				id: "showcase.agent.body",
				message:
					"Automatic zooms follow your clicks. The agent reads the transcript and timeline to show you which passages it would cut, their timecodes and how much time you’d save. You can undo every edit. The agent stays off until you provide your own API key.",
			}),
			fact: translate({
				id: "showcase.agent.fact",
				message: "bring your own key · off by default · every edit is undoable",
			}),
			links: [
				{
					to: "/docs/ai-editing/",
					label: translate({ id: "showcase.agent.link.docs", message: "AI editing docs" }),
				},
				{
					to: "/features/auto-zoom/",
					label: translate({
						id: "showcase.agent.link.feature",
						message: "How automatic zooms work",
						description: "Link label under the panel.",
					}),
				},
			],
			video: "ask-the-agent",
			flip: true,
		},
	];
}
