import Link from "@docusaurus/Link";
import Translate, { translate } from "@docusaurus/Translate";
import { ArrowUpRight, Pause, Play, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import styles from "./styles.module.css";

const filmUrl = "/film/OpenScreen-web.mp4";
const poster = "/film/poster.jpg";

function PlayLabel({ children }: { children: React.ReactNode }) {
	return (
		<span className={styles.playLabel}>
			<Play size={16} fill="currentColor" aria-hidden="true" />
			{children}
			<span className={styles.duration}>0:44</span>
		</span>
	);
}

export default function LaunchFilm({
	newsOpen,
	closeNews,
}: {
	newsOpen: boolean;
	closeNews: () => void;
}) {
	const dialog = useRef<HTMLDialogElement>(null);
	const frame = useRef<HTMLDivElement>(null);
	const preview = useRef<HTMLVideoElement>(null);
	const movie = useRef<HTMLVideoElement>(null);
	const watch = useRef<HTMLAnchorElement>(null);
	const [showMovie, setShowMovie] = useState(false);
	const [playing, setPlaying] = useState(false);
	const [wanted, setWanted] = useState<boolean | null>(null);
	const [failed, setFailed] = useState(false);

	useEffect(() => {
		const el = dialog.current;
		if (newsOpen && el && !el.open) {
			movie.current?.pause();
			el.showModal();
			el.scrollTop = 0;
		}
	}, [newsOpen]);

	// The poster is in the server HTML. Leave both video files out of the
	// initial request, including the preview for people who prefer less motion.
	useEffect(() => {
		const video = preview.current;
		if (!video) return;
		const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
		const connection = (navigator as Navigator & { connection?: { saveData?: boolean } })
			.connection;
		let visible = false;
		const sync = () => {
			const auto = !motion.matches && !connection?.saveData;
			if (newsOpen || showMovie || document.hidden || !visible || !(wanted ?? auto)) {
				video.pause();
				return;
			}
			if (document.readyState !== "complete" && !wanted) return;
			if (!video.src) video.src = "/film/preview.mp4";
			video.play().catch(() => setPlaying(false));
		};
		const observer = new IntersectionObserver(([entry]) => {
			visible = entry.isIntersecting;
			sync();
		});
		observer.observe(video);
		window.addEventListener("load", sync);
		document.addEventListener("visibilitychange", sync);
		motion.addEventListener("change", sync);
		return () => {
			observer.disconnect();
			window.removeEventListener("load", sync);
			document.removeEventListener("visibilitychange", sync);
			motion.removeEventListener("change", sync);
		};
	}, [wanted, newsOpen, showMovie]);

	// The native close event is queued. Update state immediately so the other
	// shortcut can reopen the dialog even before that event is delivered.
	const dismissNews = () => {
		dialog.current?.close();
		closeNews();
	};

	const start = () => {
		const video = movie.current;
		if (!video) return;
		if (dialog.current?.open) dismissNews();
		preview.current?.pause();
		setFailed(false);
		setShowMovie(true);
		// Play in the click's own user activation so Safari can start with sound.
		if (!video.src) video.src = filmUrl;
		video.currentTime = 0;
		void video.play().catch(() => {
			// A browser may require its own Play button. Leave native controls available.
			if (video.error) setFailed(true);
		});
		requestAnimationFrame(() => {
			video.focus({ preventScroll: true });
			frame.current?.scrollIntoView({ block: "center" });
		});
	};

	const leave = () => {
		movie.current?.pause();
		setShowMovie(false);
		requestAnimationFrame(() => watch.current?.focus({ preventScroll: true }));
	};
	return (
		<>
			<div className={styles.frame} id="demo" ref={frame}>
				<video
					className={styles.preview}
					aria-hidden="true"
					ref={preview}
					hidden={showMovie}
					muted
					preload="none"
					loop
					playsInline
					poster={poster}
					onPlay={() => setPlaying(true)}
					onPause={() => setPlaying(false)}
				/>
				<a
					ref={watch}
					className={styles.watch}
					hidden={showMovie}
					href={filmUrl}
					onClick={(event) => {
						if (event.ctrlKey || event.metaKey || event.shiftKey || event.altKey) return;
						event.preventDefault();
						start();
					}}
				>
					<PlayLabel>
						<Translate id="home.film.watch">See how it’s made</Translate>
					</PlayLabel>
				</a>
				<button
					type="button"
					className={styles.toggle}
					hidden={showMovie}
					aria-label={
						playing
							? translate({ id: "home.film.pause", message: "Pause preview" })
							: translate({ id: "home.film.play", message: "Play preview" })
					}
					onClick={() => setWanted(!playing)}
				>
					{playing ? (
						<Pause size={17} fill="currentColor" />
					) : (
						<Play size={17} fill="currentColor" />
					)}
				</button>
				<video
					aria-label={translate({
						id: "home.film.label",
						message: "How I made my demo with OpenScreen (English)",
					})}
					controls
					ref={movie}
					hidden={!showMovie || failed}
					playsInline
					preload="none"
					poster={poster}
					onError={() => setFailed(true)}
					onKeyDown={(e) => {
						if (e.key === "Escape" && !document.fullscreenElement) leave();
					}}
				>
					<track
						kind="captions"
						src="/film/openscreen-en.vtt"
						srcLang="en"
						label="English"
						default
					/>
				</video>
				{showMovie && failed && (
					<a className={styles.fallback} href={filmUrl}>
						<Translate id="home.film.open">Open the video file</Translate>
					</a>
				)}
				<button
					type="button"
					hidden={!showMovie}
					className={styles.close}
					aria-label={translate({ id: "home.film.close", message: "Close video" })}
					onKeyDown={(e) => {
						if (e.key === "Escape") leave();
					}}
					onClick={leave}
				>
					<X size={18} />
				</button>
			</div>
			<dialog
				ref={dialog}
				onCancel={closeNews}
				className={styles.news}
				aria-labelledby="release-title"
			>
				<div className={styles.newsHead}>
					<span>
						<Translate id="home.news.kicker">Release news</Translate> · v3
					</span>
					<button
						type="button"
						className={styles.dismiss}
						onClick={dismissNews}
						aria-label={translate({ id: "home.news.close", message: "Close release news" })}
					>
						<X size={19} />
					</button>
				</div>
				<h2 id="release-title">
					<Translate id="home.news.title">Your avatar, your voice</Translate>
				</h2>
				<p>
					<Translate id="home.news.avatar">
						Record a short clip. OpenScreen creates your avatar and turns your script into narration
						in your own voice. You or your agent can change a line without recording again.
					</Translate>
				</p>
				<p>
					<Translate id="home.news.native">
						On Windows, macOS and Linux, OpenScreen uses native GPU rendering for smooth previews
						and fast exports.
					</Translate>
				</p>
				<button type="button" className={styles.newsCover} onClick={start}>
					<img src="/film/release.jpg" width="896" height="504" alt="" loading="lazy" />
					<PlayLabel>
						<Translate id="home.news.watch">Watch the demo</Translate>
					</PlayLabel>
				</button>
				<div className={styles.links}>
					<Link to="/docs/guides/agent-demo/">
						<Translate id="home.news.guide">Read the guide</Translate>
					</Link>
					<a
						href="https://github.com/getopenscreen/openscreen/releases"
						target="_blank"
						rel="noopener"
					>
						<Translate id="home.news.notes">All release notes</Translate>
						<ArrowUpRight size={16} aria-hidden="true" />
					</a>
				</div>
			</dialog>
		</>
	);
}
