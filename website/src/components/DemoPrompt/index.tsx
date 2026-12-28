import Translate from "@docusaurus/Translate";
import { Check, Copy } from "lucide-react";
import { useEffect, useRef, useState } from "react";

import { copyDemoPrompt, DEMO_PROMPT } from "../../lib/demo-prompt";
import { StarInvitation } from "../StarInvitation";
import styles from "./styles.module.css";

type Props =
	| { source: "home"; onCopied: () => void }
	| { source: "guide" | "feature"; onCopied?: never };

export default function DemoPrompt({ source, onCopied }: Props) {
	const [state, setState] = useState<"idle" | "copied" | "manual">("idle");
	const [showStar, setShowStar] = useState(false);
	const inviteToStar = onCopied ?? (() => setShowStar(true));
	const fallback = useRef<HTMLTextAreaElement>(null);
	const timer = useRef<number | undefined>(undefined);

	useEffect(() => () => window.clearTimeout(timer.current), []);

	async function copy() {
		window.clearTimeout(timer.current);
		if (!(await copyDemoPrompt(navigator.clipboard))) {
			setState("manual");
			requestAnimationFrame(() => {
				fallback.current?.focus();
				fallback.current?.select();
			});
			return;
		}
		setState("copied");
		inviteToStar();
		document.dispatchEvent(new CustomEvent("openscreen:prompt-copied", { detail: source }));
		timer.current = window.setTimeout(() => setState("idle"), 4000);
	}

	const copied = state === "copied";
	return (
		<div className={styles.prompt}>
			<button type="button" className={styles.agentBadge} onClick={copy} data-demo-prompt={source}>
				{copied ? <Check size={18} aria-hidden="true" /> : <Copy size={18} aria-hidden="true" />}
				<span className={styles.labels} aria-live="polite" aria-atomic="true">
					<span aria-hidden={copied}>
						<Translate id="demoPrompt.copy">Copy prompt for your agent</Translate>
					</span>
					<span aria-hidden={!copied}>
						<Translate id="demoPrompt.copied">Copied! Paste in your chat</Translate>
					</span>
				</span>
			</button>
			{state === "manual" && (
				<label className={styles.manual}>
					<Translate id="demoPrompt.manual">
						Copy this prompt and paste it into your agent.
					</Translate>
					<textarea
						ref={fallback}
						readOnly
						rows={5}
						value={DEMO_PROMPT}
						onFocus={(event) => event.currentTarget.select()}
						onCopy={(event) => {
							const { selectionStart, selectionEnd } = event.currentTarget;
							if (selectionStart === 0 && selectionEnd === DEMO_PROMPT.length) inviteToStar();
						}}
					/>
				</label>
			)}
			{showStar && <StarInvitation visible />}
		</div>
	);
}
