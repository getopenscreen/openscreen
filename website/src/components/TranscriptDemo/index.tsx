import Translate from "@docusaurus/Translate";
import useBaseUrl from "@docusaurus/useBaseUrl";
import {
	AudioLines,
	Delete,
	Mic,
	Monitor,
	MousePointer2,
	RotateCcw,
	Scissors,
	VolumeX,
} from "lucide-react";
import { useState } from "react";

import { demoShortcut, demoTimeline, type Edit } from "./model";
import styles from "./styles.module.css";

// Illustration of the five seconds of speech. Precomputed paths keep the SVG small.
const waves = [
	[2, 2, 3, 5, 6, 12, 8, 15, 11, 6, 8, 5, 3, 2, 5, 4, 10, 4, 5, 3],
	[2, 4, 6, 14, 11, 8, 15, 12, 6, 7, 10, 8, 4, 3, 5, 2, 3, 2, 1, 1],
	[1, 2, 3, 6, 9, 8, 11, 8, 13, 9, 12, 9, 8, 6, 3, 3, 2, 2, 1, 1],
	[2, 4, 6, 12, 7, 10, 6, 4, 3, 5, 10, 13, 9, 15, 8, 5, 12, 8, 4, 2],
	[2, 3, 7, 4, 3, 6, 5, 9, 11, 14, 12, 7, 5, 7, 3, 4, 3, 2, 1, 1],
].map((heights) => heights.map((h, i) => `M${i * 5 + 2.5} ${16 - h}v${2 * h}`).join(""));

function Timeline({ edit }: { edit: Edit }) {
	const blocks = demoTimeline(edit);
	const frame = useBaseUrl("/img/walkthrough/wp-13.jpg");
	return (
		<div aria-hidden="true" className={styles.timeline}>
			<div className={styles.icons}>
				<Monitor size={15} />
				<Mic size={15} />
			</div>
			<div className={styles.tracks}>
				<div className={styles.ruler}>
					{[0, 1, 2, 3, 4, 5].map((time) => (
						<span key={time}>0:0{time}</span>
					))}
				</div>
				<div className={styles.blocks}>
					{blocks.map(({ second, visible, audible }) => (
						<div className={styles.block} key={second} data-cut={!visible}>
							<div className={styles.frames}>
								{/* The share menu opens, then the pointer moves to the copy button. */}
								{[0, 1].map((index) => (
									<div
										className={styles.frame}
										style={{ backgroundImage: `url(${frame})` }}
										key={index}
									>
										<div className={styles.dialog} data-open={second > 0} />
										<MousePointer2 size={9} style={{ left: `${28 + 4 * (second * 2 + index)}%` }} />
									</div>
								))}
							</div>
							<div className={styles.audio} data-muted={!audible}>
								{audible ? (
									<svg viewBox="0 0 100 32" preserveAspectRatio="none">
										<path
											d={waves[second]}
											stroke="currentColor"
											strokeWidth="2.6"
											strokeLinecap="round"
										/>
									</svg>
								) : (
									<VolumeX size={15} />
								)}
							</div>
						</div>
					))}
					<div className={styles.selection} data-edit={edit} />
				</div>
			</div>
		</div>
	);
}

function Result({ edit }: { edit: Edit }) {
	if (edit === "mute") {
		return (
			<Translate id="v3.demo.muted">
				One second of silence. The video still runs for five seconds.
			</Translate>
		);
	}
	if (edit === "cut") {
		return (
			<Translate id="v3.demo.cut">
				Voice and video cut together. The demo now runs for four seconds.
			</Translate>
		);
	}
	return <Translate id="v3.demo.prompt">Try both edits on the highlighted word.</Translate>;
}

export default function TranscriptDemo() {
	const [edit, setEdit] = useState<Edit>("original");
	const wallpaper = useBaseUrl("/img/walkthrough/canvas-bg-1.jpg");
	return (
		<section
			className={styles.scene}
			style={{ backgroundImage: `url(${wallpaper})` }}
			id="demo"
			aria-labelledby="demo-title"
			onKeyDown={(event) => {
				const action = demoShortcut(event);
				if (action && !event.nativeEvent.isComposing) {
					event.preventDefault();
					setEdit(action);
				}
			}}
		>
			<div className={styles.editor}>
				<div className={styles.toolbar}>
					<h2 id="demo-title">
						<AudioLines size={18} aria-hidden="true" />
						<Translate id="v3.demo.title">Interactive demo</Translate>
					</h2>
					<button
						type="button"
						className={styles.reset}
						aria-keyshortcuts="Escape"
						onClick={() => setEdit("original")}
					>
						<RotateCcw size={14} aria-hidden="true" />
						<Translate id="v3.demo.reset">Reset</Translate>
					</button>
				</div>
				<div className={styles.workspace}>
					<p className={styles.transcript}>
						<span>
							<Translate
								id="v3.demo.line"
								description="{word} is a hesitation that disappears after editing. Keep the sentence grammatical with or without it."
								values={{
									word:
										edit === "original" ? (
											<mark>
												<Translate id="v3.demo.word">um,</Translate>
											</mark>
										) : (
											""
										),
								}}
							>
								{"Click Share, {word} then copy the link."}
							</Translate>
						</span>
					</p>
					<div className={styles.actions}>
						<button
							type="button"
							aria-pressed={edit === "mute"}
							aria-keyshortcuts="Backspace"
							onClick={() => setEdit("mute")}
						>
							<VolumeX size={17} aria-hidden="true" />
							<Translate id="v3.demo.muteButton">Erase voice</Translate>
							<kbd aria-hidden="true">
								<Delete size={15} />
							</kbd>
						</button>
						<button
							type="button"
							aria-pressed={edit === "cut"}
							aria-keyshortcuts="Control+Backspace"
							onClick={() => setEdit("cut")}
						>
							<Scissors size={17} aria-hidden="true" />
							<Translate id="v3.demo.cutButton">Cut video too</Translate>
							<kbd aria-hidden="true">
								Ctrl <Delete size={15} />
							</kbd>
						</button>
					</div>
					<Timeline edit={edit} />
					<p className={styles.status} role="status">
						<Result edit={edit} />
					</p>
				</div>
			</div>
		</section>
	);
}
