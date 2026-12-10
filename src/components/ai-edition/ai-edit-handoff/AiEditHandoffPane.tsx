import { ArrowUpRight, ChevronRight, FileText, Folder, Sparkles } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import { Tooltip } from "@/components/ui/tooltip";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import type { AxcutDocument } from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { useHasRecordedCursor } from "../recordedCursorTypes";
import styles from "./AiEditHandoffPane.module.css";
import {
	buildHandoffTask,
	HANDOFF_ACTION_GROUPS,
	type HandoffAction,
	includesFileDelivery,
	projectCapabilities,
	projectFileBasename,
} from "./buildHandoffTask";
import { getHandoffCopy, type HandoffCopy } from "./handoffCopy";

export function AiEditHandoffPane({ onClose }: { onClose: () => void }) {
	const copy = getHandoffCopy(useI18n().locale);
	const te = useScopedT("editor");
	const document = useProjectStore((state) => state.document);
	const projectId = useProjectStore((state) => state.projectId);
	return (
		<section aria-label={copy.title} className={styles.panel}>
			<header className={styles.header}>
				<span className={styles.headerIcon} aria-hidden="true">
					<Sparkles size={16} />
				</span>
				<h2>{copy.title}</h2>
				<Tooltip content={te("inspector.collapseInspector")}>
					<button
						type="button"
						className={styles.collapse}
						aria-label={te("inspector.collapseInspector")}
						onClick={onClose}
					>
						<ChevronRight size={16} aria-hidden="true" />
					</button>
				</Tooltip>
			</header>
			{document && document.project.id === projectId ? (
				<HandoffForm key={projectId} document={document} copy={copy} />
			) : (
				<div className={styles.body}>
					<p className={styles.muted}>{copy.openProject}</p>
				</div>
			)}
		</section>
	);
}

function HandoffContext({
	document,
	projectPath,
	copy,
}: {
	document: AxcutDocument;
	projectPath: string | null | undefined;
	copy: HandoffCopy;
}) {
	const [expanded, setExpanded] = useState(false);
	const hasCursor = useHasRecordedCursor() === true;
	const caps = projectCapabilities(document);

	const pathLabel = projectPath
		? expanded
			? projectPath
			: projectFileBasename(projectPath)
		: projectPath === undefined
			? copy.pathLoading
			: copy.pathUnavailable;

	const transcriptBadge =
		caps.transcript === "ready"
			? { text: copy.badges.transcribed, ready: true }
			: caps.transcript === "partial"
				? { text: copy.badges.partialTranscript, ready: true }
				: { text: copy.badges.needsTranscript, ready: false };

	const badges = [
		{
			text:
				caps.clipCount > 0
					? copy.badges.clips(caps.clipCount)
					: copy.badges.assets(caps.assetCount),
			ready: caps.clipCount > 0,
		},
		transcriptBadge,
		...(hasCursor ? [{ text: copy.badges.cursorTrack, ready: true }] : []),
		...(caps.hasWebcam ? [{ text: copy.badges.webcam, ready: true }] : []),
		...(caps.hasVocabulary ? [{ text: copy.badges.vocabulary, ready: true }] : []),
	];

	return (
		<div className={styles.context}>
			<div className={styles.contextHead}>
				<strong className={styles.projectTitle}>{document.project.title}</strong>
				<span className={styles.mcpTag}>MCP</span>
			</div>
			<Tooltip content={copy.togglePathTip}>
				<button
					type="button"
					className={styles.pathToggle}
					aria-expanded={expanded}
					disabled={!projectPath}
					onClick={() => setExpanded((value) => !value)}
				>
					<FileText size={13} aria-hidden="true" />
					<code>{pathLabel}</code>
				</button>
			</Tooltip>
			<div className={styles.badges}>
				{badges.map(({ text, ready }) => (
					<span key={text} className={`${styles.badge} ${ready ? styles.badgeReady : ""}`}>
						{text}
					</span>
				))}
			</div>
		</div>
	);
}

function HandoffForm({ document, copy }: { document: AxcutDocument; copy: HandoffCopy }) {
	const [goal, setGoal] = useState("");
	const [actions, setActions] = useState<HandoffAction[]>([]);
	const [projectPath, setProjectPath] = useState<string | null>();
	const [outputDirectory, setOutputDirectory] = useState<string | null>(null);
	const [showMissingGoal, setShowMissingGoal] = useState(false);
	const [previewText, setPreviewText] = useState<string | null>(null);
	const [copyError, setCopyError] = useState(false);
	const [copying, setCopying] = useState(false);
	const [choosing, setChoosing] = useState(false);
	const trigger = useRef<HTMLButtonElement | null>(null);
	const previewRef = useRef<HTMLTextAreaElement | null>(null);
	const projectId = document.project.id;
	const chooseFolder = window.electronAPI?.chooseAiEditDeliveryFolder;
	const { hasWebcam } = projectCapabilities(document);

	useEffect(() => {
		let current = true;
		async function loadProjectPath() {
			try {
				const file = await window.electronAPI?.getAiEditHandoffProjectPath?.(projectId);
				if (current) setProjectPath(file ?? null);
			} catch {
				if (current) setProjectPath(null);
			}
		}
		void loadProjectPath();
		return () => {
			current = false;
		};
	}, [projectId]);

	useEffect(() => {
		if (!hasWebcam) {
			setActions((previous) => previous.filter((item) => item !== "layout"));
		}
	}, [hasWebcam]);

	useEffect(() => {
		if (previewText !== null && previewRef.current) {
			previewRef.current.scrollTop = 0;
		}
	}, [previewText]);

	function taskText() {
		const text = buildHandoffTask(document, { goal, actions, projectPath, outputDirectory }, copy);
		setShowMissingGoal(text === null);
		return text;
	}

	async function selectOutputDirectory() {
		if (!chooseFolder) return;
		setChoosing(true);
		try {
			const chosen = await chooseFolder();
			if (chosen !== null) setOutputDirectory(chosen);
		} catch {
			toast.error(copy.chooseFailed);
		} finally {
			setChoosing(false);
		}
	}

	async function copyTask(text: string) {
		setCopying(true);
		setCopyError(false);
		try {
			const bridge = window.electronAPI?.copyToClipboard;
			await (bridge ? bridge(text) : navigator.clipboard.writeText(text));
			setPreviewText(null);
			toast.success(copy.copied);
		} catch {
			setPreviewText(text);
			setCopyError(true);
		} finally {
			setCopying(false);
		}
	}

	const busy = copying || projectPath === undefined;
	return (
		<>
			<div className={styles.body}>
				<HandoffContext document={document} projectPath={projectPath} copy={copy} />
				<label className={styles.field}>
					{copy.goal}
					<textarea
						rows={3}
						value={goal}
						placeholder={copy.goalPlaceholder}
						onChange={(event) => {
							setGoal(event.target.value);
							setShowMissingGoal(false);
						}}
					/>
				</label>
				<fieldset className={styles.actions}>
					<legend className={styles.actionsLegend}>
						<span>{copy.actions}</span>
						<span className={styles.actionsHint}>{copy.actionsHint}</span>
					</legend>
					{HANDOFF_ACTION_GROUPS.map((group) => (
						<div key={group.id} className={styles.actionGroup}>
							<span className={styles.actionGroupTitle}>{copy.groupLabels[group.id]}</span>
							<div className={styles.actionGrid}>
								{group.actions.map((action) => {
									const disabled = action === "layout" && !hasWebcam;
									const tip = disabled ? copy.layoutUnavailableTip : copy.actionTips[action];
									return (
										<Tooltip key={action} content={tip}>
											<label
												className={styles.actionChip}
												data-disabled={disabled ? "true" : undefined}
											>
												<input
													type="checkbox"
													disabled={disabled}
													checked={!disabled && actions.includes(action)}
													onChange={({ target: { checked } }) => {
														setActions((previous) =>
															checked
																? [...previous, action]
																: previous.filter((item) => item !== action),
														);
														setShowMissingGoal(false);
													}}
												/>
												<span>{copy.actionLabels[action]}</span>
											</label>
										</Tooltip>
									);
								})}
							</div>
						</div>
					))}
				</fieldset>
				{chooseFolder && includesFileDelivery(actions) && (
					<div className={styles.output}>
						<div className={styles.outputControls}>
							<span>{copy.optionalDelivery}</span>
							<Button
								type="button"
								size="sm"
								variant="outline"
								disabled={choosing}
								onClick={() => void selectOutputDirectory()}
							>
								<Folder size={14} aria-hidden="true" />
								{copy.chooseDirectory}
							</Button>
							{outputDirectory && (
								<Button
									type="button"
									size="sm"
									variant="ghost"
									disabled={choosing}
									onClick={() => setOutputDirectory(null)}
								>
									{copy.clearDirectory}
								</Button>
							)}
						</div>
						{outputDirectory && <code>{outputDirectory}</code>}
					</div>
				)}
				{showMissingGoal && (
					<p className={styles.error} role="alert">
						{copy.missingGoal}
					</p>
				)}
				<p className={styles.hint}>{copy.handoffHint}</p>
			</div>
			<footer className={styles.footer}>
				<Button
					type="button"
					size="sm"
					variant="outline"
					disabled={busy}
					onClick={(event) => {
						trigger.current = event.currentTarget;
						const text = taskText();
						if (text) {
							setCopyError(false);
							setPreviewText(text);
						}
					}}
				>
					{copy.preview}
				</Button>
				<Button
					type="button"
					size="sm"
					className={styles.copy}
					disabled={busy}
					onClick={(event) => {
						trigger.current = event.currentTarget;
						const text = taskText();
						if (text) void copyTask(text);
					}}
				>
					{copy.copy}
					<ArrowUpRight size={14} aria-hidden="true" />
				</Button>
			</footer>
			<Dialog open={previewText !== null} onOpenChange={(open) => !open && setPreviewText(null)}>
				<DialogContent
					className={styles.previewDialog}
					onCloseAutoFocus={(event) => {
						event.preventDefault();
						trigger.current?.focus();
					}}
				>
					<DialogHeader>
						<DialogTitle>{copy.preview}</DialogTitle>
						<DialogDescription>{copy.previewDescription}</DialogDescription>
					</DialogHeader>
					<textarea
						ref={previewRef}
						className={styles.preview}
						aria-label={copy.preview}
						readOnly
						spellCheck={false}
						value={previewText ?? ""}
						rows={16}
					/>
					{copyError && (
						<p className={styles.error} role="alert">
							{copy.copyFailed}
						</p>
					)}
					<DialogFooter>
						<Button
							type="button"
							className={styles.copy}
							disabled={copying}
							onClick={() => previewText && void copyTask(previewText)}
						>
							{copy.copy}
							<ArrowUpRight size={14} aria-hidden="true" />
						</Button>
					</DialogFooter>
				</DialogContent>
			</Dialog>
		</>
	);
}
