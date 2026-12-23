/**
 * The four steps have individual captions. Their shared heading also
 * separates the static preview from the film when motion is reduced.
 */

import Translate from "@docusaurus/Translate";
import Heading from "@theme/Heading";

import Recreation from "../Recreation";
import styles from "./styles.module.css";

export default function Editor() {
	return (
		<section className={styles.section} aria-labelledby="editor-title">
			<div className={styles.head}>
				<a className={styles.skip} href="#download">
					<Translate id="editor.skipLink">Skip the editor — go to downloads</Translate>
				</a>

				<Heading as="h2" id="editor-title" className={styles.title}>
					<Translate
						id="editor.title"
						description="Heading for the editor steps, visible in the static layout"
					>
						Inside the editor
					</Translate>
				</Heading>
			</div>

			<Recreation />
		</section>
	);
}
