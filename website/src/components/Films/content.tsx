import { translate } from "@docusaurus/Translate";

import type { LoopName } from "../../lib/demo-loop";

type Example = { loop: LoopName; label: string; caption: string };

// The caption, poster, accessible name and clip all follow the same selection.
export function getExamples(): Example[] {
	return [
		{
			loop: "classic-zoom",
			label: translate({ id: "home.record.zoom", message: "Auto zoom" }),
			caption: translate({
				id: "home.record.zoomCaption",
				message: "The view follows your clicks, then pulls back to show the whole screen.",
			}),
		},
		{
			loop: "every-layout",
			label: translate({ id: "home.record.layout", message: "Layouts" }),
			caption: translate({
				id: "home.record.layoutCaption",
				message: "Show your camera in the corner or next to your screen.",
			}),
		},
		{
			loop: "edit-by-transcript",
			label: translate({ id: "home.record.transcript", message: "Transcript" }),
			caption: translate({
				id: "home.record.transcriptCaption",
				message: "Select a sentence and choose Cut video to remove it from the recording.",
			}),
		},
	];
}
