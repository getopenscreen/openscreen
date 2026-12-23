/**
 * A stage with several loops plays them in turn. Each plays once, its tab
 * filling as it goes, then hands over to the next; a click on a tab jumps
 * there and loops the chosen clip. Everything about loading and playback (nothing fetched before the
 * stage is near, 720p or 1080p from the real width, pause off screen, no
 * autoplay under reduced motion, a pause button) is DemoLoop's.
 */

import Link from "@docusaurus/Link";
import Translate, { translate } from "@docusaurus/Translate";
import Heading from "@theme/Heading";
import { ArrowRight } from "lucide-react";
import { type KeyboardEvent, useCallback, useRef, useState } from "react";

import DemoLoop, { LoopSchema } from "../DemoLoop";
import { getExamples } from "./content";
import styles from "./styles.module.css";

function RecordingExamples() {
	const examples = getExamples();
	const [index, setIndex] = useState(0);
	const [pinned, setPinned] = useState(false);
	const bar = useRef<HTMLSpanElement>(null);
	const tabs = useRef<(HTMLButtonElement | null)[]>([]);
	const stage = useRef<HTMLDivElement>(null);
	const current = examples[index];

	// Let the examples rotate until the reader chooses one. Keep that example
	// on screen, even if they select the one that is already playing.
	const select = (i: number) => {
		setPinned(true);
		setIndex(i);
	};

	const advance = () => {
		const next = (index + 1) % examples.length;
		const hadFocus = stage.current?.contains(document.activeElement);
		setIndex(next);
		if (hadFocus) tabs.current[next]?.focus({ preventScroll: true });
	};

	const onProgress = useCallback((p: number) => {
		bar.current?.style.setProperty("--p", String(p));
	}, []);

	const onKeyDown = (e: KeyboardEvent) => {
		const n = examples.length;
		const to =
			e.key === "ArrowRight"
				? (index + 1) % n
				: e.key === "ArrowLeft"
					? (index - 1 + n) % n
					: e.key === "Home"
						? 0
						: e.key === "End"
							? n - 1
							: null;
		if (to === null) return;
		e.preventDefault();
		select(to);
		tabs.current[to]?.focus();
	};

	return (
		<div ref={stage}>
			<LoopSchema names={examples.map((t) => t.loop)} />
			<div
				className={styles.tabs}
				role="tablist"
				aria-labelledby="record-title"
				onKeyDown={onKeyDown}
			>
				{examples.map((tab, i) => (
					<button
						key={tab.loop}
						type="button"
						role="tab"
						id={`record-tab-${i}`}
						aria-selected={i === index}
						aria-controls="record-panel"
						tabIndex={i === index ? 0 : -1}
						ref={(el) => {
							tabs.current[i] = el;
						}}
						className={styles.tab}
						onClick={() => select(i)}
					>
						{tab.label}
						{i === index && (
							<span
								ref={bar}
								className={pinned ? styles.pinned : styles.tabProgress}
								aria-hidden="true"
							/>
						)}
					</button>
				))}
			</div>
			<div
				id="record-panel"
				role="tabpanel"
				aria-labelledby={`record-tab-${index}`}
				className={styles.frame}
			>
				{/* Replace the previous frame at the same time as the tab label. */}
				<DemoLoop
					key={current.loop}
					name={current.loop}
					schema={false}
					loop={pinned}
					onProgress={pinned ? undefined : onProgress}
					onEnded={pinned ? undefined : advance}
				/>
				<p className={styles.caption}>{current.caption}</p>
			</div>
		</div>
	);
}

export default function Films() {
	return (
		<div className={styles.paths}>
			<section className={styles.row} id="record" aria-labelledby="record-title">
				<div className={styles.copy}>
					<Heading as="h2" id="record-title" className={styles.title}>
						<Translate id="home.record.title">Record your screen</Translate>
					</Heading>
					<p>
						<Translate id="home.record.body">
							Pick a window and show each step, with or without your camera. OpenScreen frames the
							shot and zooms in on your clicks. Export your tutorial as an MP4.
						</Translate>
					</p>
					<Link className={styles.guide} to="/docs/guides/product-demo-video/">
						<Translate id="home.record.guide">Make your first demo</Translate>
						<ArrowRight size={17} aria-hidden="true" />
					</Link>
				</div>
				<RecordingExamples />
			</section>
			<section
				className={`${styles.row} ${styles.reverse}`}
				id="coding-agents"
				aria-labelledby="agent-title"
			>
				<div className={styles.copy}>
					<Heading as="h2" id="agent-title" className={styles.title}>
						<Translate id="home.agent.title">Let your agent make the demo</Translate>
					</Heading>
					<p>
						<Translate id="home.agent.body">
							Just shipped a feature? Ask the agent you already use to try it out, write the script,
							record the steps and edit the demo with OpenScreen.
						</Translate>
					</p>
					<p>
						<Translate id="home.agent.presenter">
							Record a few seconds on camera. OpenScreen creates your avatar and narrates the demo
							in your voice.
						</Translate>
					</p>
					<Link className={styles.guide} to="/docs/guides/agent-demo/">
						<Translate id="home.agent.guide">Connect your agent via MCP</Translate>
						<ArrowRight size={17} aria-hidden="true" />
					</Link>
					<small className={styles.disclosure}>
						<Translate id="home.agent.note">
							Your agent needs access to your app. Optional avatar and voice services may charge a
							fee.
						</Translate>
					</small>
				</div>
				<DemoLoop
					file={{
						src: "/film/agent.mp4",
						poster: "/film/agent.jpg",
						label: translate({
							id: "home.agent.video",
							message:
								"An agent plans three shots, records a bike route in Atlas, then edits the demo in OpenScreen with a voiceover and an avatar.",
						}),
					}}
				/>
			</section>
		</div>
	);
}
