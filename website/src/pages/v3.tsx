import Link from "@docusaurus/Link";
import Translate, { translate } from "@docusaurus/Translate";
import { PageMetadata } from "@docusaurus/theme-common";
import useBaseUrl from "@docusaurus/useBaseUrl";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import Heading from "@theme/Heading";
import Layout from "@theme/Layout";
import {
	ArrowDown,
	ArrowRight,
	ArrowUp,
	ArrowUpRight,
	AudioLines,
	Download,
	Mic,
	Scissors,
} from "lucide-react";

import PlatformIcon from "../components/PlatformDownload/PlatformIcon";
import TranscriptDemo from "../components/TranscriptDemo";
import { NATIVE_PREVIEW_NUMBER, NATIVE_PREVIEW_TAG } from "../lib/native-preview";
import styles from "./v3.module.css";

const REPO = "https://github.com/getopenscreen/openscreen";
const RELEASES = `${REPO}/releases`;
const SCREENSHOT = "/img/native-preview.png";

function PreviewLink({ url }: { url: string | null }) {
	return (
		<a href={url ?? "#preview"} className={styles.primary}>
			<PlatformIcon os="windows" />
			{url ? (
				<Translate id="v3.download">Download preview for Windows x64</Translate>
			) : (
				<Translate id="v3.details">Windows x64 preview</Translate>
			)}
			{url ? <Download size={17} aria-hidden="true" /> : <ArrowDown size={17} aria-hidden="true" />}
		</a>
	);
}

function Workflow({ alt }: { alt: string }) {
	const image = useBaseUrl(SCREENSHOT);
	return (
		<section className={styles.workflow}>
			<div className={styles.description}>
				<Heading as="h2">
					<Translate id="v3.workflow.title">One transcript across all your clips.</Translate>
				</Heading>
				<p>
					<Translate id="v3.workflow.summary">
						Whisper transcribes your recording on your PC. The words follow the playhead from clip
						to clip, and your edits carry over to the captions.
					</Translate>
				</p>
			</div>
			<a href={image} className={styles.screenshot} target="_blank" rel="noopener">
				<img src={image} alt={alt} loading="lazy" width={1270} height={760} />
			</a>
			<div className={styles.steps}>
				<div>
					<Mic size={21} aria-hidden="true" />
					<h3>
						<Translate id="v3.record.title">Type or speak a new line</Translate>
					</h3>
					<p>
						<Translate id="v3.record.body">
							Insert freezes the frame while you add narration. Overtype uses the time already
							there. With the mic, keep just the text or keep your recording too.
						</Translate>
					</p>
				</div>
				<div>
					<Scissors size={21} aria-hidden="true" />
					<h3>
						<Translate id="v3.trim.title">Remove a stumble</Translate>
					</h3>
					<p>
						<Translate id="v3.trim.body">
							Select a word. Backspace silences it without changing the timing. Ctrl + Backspace
							cuts the matching video too.
						</Translate>
					</p>
				</div>
				<div>
					<AudioLines size={21} aria-hidden="true" />
					<h3>
						<Translate id="v3.voice.title">Keep your voice or regenerate it</Translate>
					</h3>
					<p>
						<Translate id="v3.voice.body">
							Voice regeneration and camera lip-sync are optional. OpenScreen asks for confirmation
							before sending text, audio or video to fal.ai, a paid service.
						</Translate>
					</p>
				</div>
			</div>
		</section>
	);
}

function Preview({ url }: { url: string | null }) {
	return (
		<section className={styles.preview} id="preview">
			<div>
				<div className={styles.kicker}>OpenScreen 3</div>
				<Heading as="h2">
					<Translate id="v3.details">Windows x64 preview</Translate>
				</Heading>
				<p>
					{url ? (
						<Translate id="v3.ready">
							Portable ZIP with an unsigned executable. No installation required.
						</Translate>
					) : (
						<Translate id="v3.pending">
							The preview ZIP is currently unavailable here. You can try the interactive demo on
							this page and check GitHub for new builds.
						</Translate>
					)}
				</p>
				<div className={styles.actions}>
					{url ? (
						<PreviewLink url={url} />
					) : (
						<a href="#demo" className={styles.primary}>
							<Translate id="v3.demo.title">Interactive demo</Translate>
							<ArrowUp size={16} aria-hidden="true" />
						</a>
					)}
					<a href={url ? `${RELEASES}/tag/${NATIVE_PREVIEW_TAG}` : RELEASES}>
						{url ? (
							<Translate id="v3.notes">Release notes</Translate>
						) : (
							<Translate id="v3.releases">All releases on GitHub</Translate>
						)}
						<ArrowUpRight size={16} aria-hidden="true" />
					</a>
				</div>
			</div>
			<div className={styles.setup}>
				<h3>
					<Translate id="v3.before">Before you try it</Translate>
				</h3>
				<p>
					<Translate id="v3.requirements">
						Use a Windows 11 x64 PC with Direct3D 11, Media Foundation and current graphics drivers.
						Local Whisper needs AVX2, the Vulkan loader and a model you download in the app.
					</Translate>
				</p>
				<p>
					<Translate id="v3.install" values={{ exe: <code>openscreen-win.exe</code> }}>
						{
							"Extract the entire ZIP and run {exe} from the extracted folder. Start a new recording or work on a copy of your project."
						}
					</Translate>
				</p>
				<a href={`${REPO}/issues/new/choose`}>
					<Translate id="v3.feedback">Send feedback on GitHub</Translate>
					<ArrowUpRight size={16} aria-hidden="true" />
				</a>
			</div>
		</section>
	);
}

export default function NativePreview() {
	const { siteConfig } = useDocusaurusContext();
	const url = (siteConfig.customFields?.previewUrl ?? null) as string | null;
	const alt = translate({
		id: "v3.screenshot",
		message:
			"OpenScreen 3 editor with a transcript line highlighted at the playhead above a six-clip timeline.",
	});
	return (
		<Layout
			wrapperClassName={styles.wrapper}
			title={translate({
				id: "v3.meta.title",
				message: "OpenScreen 3 preview — edit screen recordings as text",
			})}
			description={translate({
				id: "v3.meta.description",
				message:
					"Try transcript editing in OpenScreen 3, a free, open-source screen recorder and editor. Interactive demo and native Windows x64 preview.",
			})}
		>
			<PageMetadata image={SCREENSHOT}>
				<meta property="og:image:alt" content={alt} />
				<meta name="twitter:image:alt" content={alt} />
			</PageMetadata>
			<main className={styles.page}>
				<header className={styles.hero}>
					<div className={styles.intro}>
						<div className={styles.version}>
							OpenScreen 3
							<span className={styles.kicker}>
								<Translate id="v3.badge">Preview</Translate> {NATIVE_PREVIEW_NUMBER}
							</span>
						</div>
						<Heading as="h1">
							<Translate id="v3.title">Edit your demo</Translate>{" "}
							<span>
								<Translate id="v3.emphasis">like a document.</Translate>
							</span>
						</Heading>
						<p>
							<Translate id="v3.summary">
								Record your screen, then fix a sentence or cut a pause right in the transcript. No
								need for another take.
							</Translate>
						</p>
						<div className={styles.actions}>
							<PreviewLink url={url} />
							<Link to="/download/">
								<Translate id="v3.stable">Stable release</Translate>
								<ArrowRight size={15} aria-hidden="true" />
							</Link>
						</div>
						<div className={styles.note}>
							<Translate id="v3.free">Free and open source. Built natively in Rust.</Translate>
						</div>
					</div>
					<TranscriptDemo />
				</header>
				<Workflow alt={alt} />
				<Preview url={url} />
			</main>
		</Layout>
	);
}
