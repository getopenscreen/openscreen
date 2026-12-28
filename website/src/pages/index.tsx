import Head from "@docusaurus/Head";
import Link from "@docusaurus/Link";
import Translate, { translate } from "@docusaurus/Translate";
import useDocusaurusContext from "@docusaurus/useDocusaurusContext";
import Heading from "@theme/Heading";
import Layout from "@theme/Layout";
import { Star } from "lucide-react";
import { useEffect, useState } from "react";

import DemoPrompt from "../components/DemoPrompt";
import Films from "../components/Films";
import LaunchFilm from "../components/LaunchFilm";
import { OpenNews } from "../components/LaunchFilm/NewsLink";
import PlatformDownload from "../components/PlatformDownload";
import type { AppLanguage } from "../lib/release";
import { jsonLd, softwareApplicationLd } from "../lib/structured-data";
import styles from "./index.module.css";

function StarLink({ className }: { className: string }) {
	return (
		<a
			className={className}
			href="https://github.com/getopenscreen/openscreen"
			target="_blank"
			rel="noopener"
		>
			<Star size="1.1em" aria-hidden="true" />
			<Translate id="home.github.star">Star on GitHub</Translate>
		</a>
	);
}

export default function Home() {
	const { siteConfig } = useDocusaurusContext();
	const languages = (siteConfig.customFields?.appLanguages ?? []) as AppLanguage[];
	const [newsOpen, setNewsOpen] = useState(false);
	const [downloadRequested, setDownloadRequested] = useState(false);
	const [pastTitle, setPastTitle] = useState(false);

	useEffect(() => {
		const title = document.querySelector("[data-home-hero] h1");
		const navbar = document.querySelector<HTMLElement>(".navbar");
		if (!title || !navbar) return;

		// The sticky navbar covers part of the viewport. Its height changes with the layout.
		let observer: IntersectionObserver | undefined;
		const resize = new ResizeObserver(() => {
			observer?.disconnect();
			const height = navbar.offsetHeight;
			observer = new IntersectionObserver(
				([entry]) => setPastTitle(!entry.isIntersecting && entry.boundingClientRect.top < height),
				{ rootMargin: `-${height}px 0px 0px` },
			);
			observer.observe(title);
		});
		resize.observe(navbar);
		return () => {
			resize.disconnect();
			observer?.disconnect();
		};
	}, []);

	return (
		<OpenNews.Provider value={() => setNewsOpen(true)}>
			<Layout
				title={translate({
					id: "home.meta.title",
					message: "Free open-source screen recorder & video editor",
				})}
				description={translate({
					id: "home.meta.description",
					message:
						"Turn screen recordings into polished demos with automatic zooms, styled backgrounds and an editable cursor. Free and open source for Windows, macOS and Linux. No watermark.",
				})}
			>
				<Head>
					{/* The product entity, distinct from the Organization/WebSite pair
				    emitted site-wide from docusaurus.config.ts. */}
					<script type="application/ld+json">
						{jsonLd(softwareApplicationLd(undefined, languages))}
					</script>
				</Head>
				<main>
					<div className={styles.opening}>
						<header className={styles.hero} data-home-hero="" data-past-title={pastTitle}>
							<Heading as="h1" className={styles.title}>
								OpenScreen
							</Heading>
							<p className={styles.promise}>
								<Translate id="home.promise">
									Turn screen recordings into polished videos.
								</Translate>{" "}
								<span>
									<Translate id="home.open">Free and open source.</Translate>
								</span>
							</p>
							<div className={styles.actions}>
								<PlatformDownload
									className={styles.primaryCta}
									onDownload={() => setDownloadRequested(true)}
								/>
								<DemoPrompt source="home" />
							</div>
							<div className={styles.afterDownload} role="status" aria-atomic="true">
								<div className={styles.invitation} data-visible={downloadRequested}>
									<Translate id="home.download.thanks">Thank you!</Translate>
									<StarLink className={styles.starLink} />
								</div>
							</div>
						</header>
						<LaunchFilm newsOpen={newsOpen} closeNews={() => setNewsOpen(false)} />
					</div>
					<Films />
					<section className={styles.download} id="download" tabIndex={-1}>
						<Heading as="h2">
							<Translate id="home.download.title">Get OpenScreen</Translate>
						</Heading>
						<p>
							<Translate id="home.download.platforms">
								Native capture and GPU rendering on Windows, macOS and Linux.
							</Translate>
							<span>
								<Translate id="home.download.local">
									Record and export locally. No account or watermark.
								</Translate>
							</span>
						</p>
						<div className={styles.actions}>
							<PlatformDownload className={styles.primaryCta} />
							<StarLink className={styles.star} />
						</div>
						<Link className={styles.install} to="/docs/installation/">
							<Translate id="home.download.guide">Installation guide</Translate>
						</Link>
					</section>
				</main>
			</Layout>
		</OpenNews.Provider>
	);
}
