import Translate from "@docusaurus/Translate";
import { Star } from "lucide-react";
import styles from "./styles.module.css";

export function StarLink({ className }: { className: string }) {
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

export function StarInvitation({ visible }: { visible: boolean }) {
	return (
		<div role="status" aria-atomic="true">
			<div className={styles.invitation} data-visible={visible}>
				<Translate id="home.download.thanks">Thank you!</Translate>
				<StarLink className={styles.starLink} />
			</div>
		</div>
	);
}
