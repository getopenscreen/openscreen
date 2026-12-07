import { ArrowLeft, Copy, Eye, EyeOff, ScanText } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import {
	Dialog,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogTitle,
} from "@/components/ui/dialog";
import { useScopedT } from "@/contexts/I18nContext";
import { nativeBridgeClient } from "@/native";
import type {
	EditorWheelMode,
	ScreenshotFormat,
	ScreenshotImage,
	ScreenshotOcrBlock,
	ScreenshotOcrResult,
} from "@/native/contracts";
import { encodeImage } from "./editor/io/codecs";
import { EditorStage, type EditorStageHandle } from "./editor/render/EditorStage";
import { EditorSession } from "./editor/session/EditorSession";
import { EditorSessionProvider, useEditor } from "./editor/session/sessionStore";
import { EditorShell } from "./editor/ui/EditorShell";
import OcrTextOverlay from "./OcrTextOverlay";
import styles from "./ScreenshotEditor.module.css";

export interface ScreenshotEditorProps {
	image: ScreenshotImage;
	onBack: () => void;
	onSave: (dataUrl: string, format: ScreenshotFormat) => Promise<boolean>;
	onCopy: (dataUrl: string) => Promise<void>;
	onRecognize: (dataUrl: string) => Promise<ScreenshotOcrResult>;
}

/** The base image as a data URL, which is what OCR reads; annotations are not part of it. */
function baseImageDataUrl(session: EditorSession): string | null {
	const bitmap = session.bitmap();
	if (!bitmap) return null;
	const canvas = document.createElement("canvas");
	canvas.width = bitmap.width;
	canvas.height = bitmap.height;
	const context = canvas.getContext("2d");
	if (!context) return null;
	context.drawImage(bitmap, 0, 0);
	return canvas.toDataURL("image/png");
}

export default function ScreenshotEditor({
	image,
	onBack,
	onSave,
	onCopy,
	onRecognize,
}: ScreenshotEditorProps) {
	const t = useScopedT("screenshot");
	const [session, setSession] = useState<EditorSession | null>(null);
	const [loadError, setLoadError] = useState("");
	const [format, setFormat] = useState<ScreenshotFormat>("png");
	const [ocrBlocks, setOcrBlocks] = useState<ScreenshotOcrBlock[]>([]);
	const [ocrVisible, setOcrVisible] = useState(false);
	const [ocrLoading, setOcrLoading] = useState(false);
	const [showDiscard, setShowDiscard] = useState(false);
	const [leaveIntent, setLeaveIntent] = useState<"back" | "close">("back");
	const [wheelMode, setWheelMode] = useState<EditorWheelMode>("zoom");
	const stageRef = useRef<EditorStageHandle>(null);
	const busyRef = useRef(false);
	const allowCloseRef = useRef(false);
	const ocrRequestRef = useRef(0);

	// One session per opened image; opening takes a tick to decode.
	useEffect(() => {
		let cancelled = false;
		setSession(null);
		setLoadError("");
		EditorSession.open(image.dataUrl, image.name).then(
			(opened) => {
				if (!cancelled) setSession(opened);
			},
			() => {
				if (!cancelled) setLoadError(t("editor.loadError"));
			},
		);
		return () => {
			cancelled = true;
		};
	}, [image.dataUrl, image.name, t]);

	useEffect(
		() => () => {
			ocrRequestRef.current += 1;
		},
		[],
	);
	// The wheel behaviour lives in the app's settings; a failure leaves the default.
	useEffect(() => {
		let cancelled = false;
		nativeBridgeClient.editorPreferences
			.get()
			.then((preferences) => {
				if (!cancelled) setWheelMode(preferences.wheelMode);
			})
			.catch(() => undefined);
		return () => {
			cancelled = true;
		};
	}, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: dropping the OCR of an image that is no longer shown is the point
	useEffect(() => {
		setOcrBlocks([]);
		setOcrVisible(false);
		setOcrLoading(false);
	}, [image.dataUrl]);

	const dirty = session?.dirty ?? false;
	const busy = session?.snapshot.busy ?? false;
	busyRef.current = busy;

	useEffect(() => {
		window.electronAPI.setHasUnsavedChanges(dirty || busy);
	}, [busy, dirty]);
	useEffect(
		() => () => {
			window.electronAPI.setHasUnsavedChanges(false);
		},
		[],
	);

	// A drawing tool chosen while the OCR overlay shows takes the pointer; the overlay steps aside.
	// A crop or a turn moves the image under the blocks, so their boxes stop meaning anything.
	useEffect(() => {
		if (!session) return;
		let last = session.snapshot.tool;
		let size = `${session.document.width}x${session.document.height}`;
		return session.subscribe(() => {
			const tool = session.snapshot.tool;
			if (tool !== last) {
				if (tool !== "select") setOcrVisible(false);
				last = tool;
			}
			const next = `${session.document.width}x${session.document.height}`;
			if (next !== size) {
				size = next;
				ocrRequestRef.current += 1;
				setOcrBlocks([]);
				setOcrVisible(false);
				setOcrLoading(false);
			}
		});
	}, [session]);

	const exportDataUrl = useCallback(
		(target: ScreenshotFormat) => {
			const canvas = stageRef.current?.exportCanvas();
			if (!canvas) throw new Error(t("editor.exportError"));
			return encodeImage(canvas, target);
		},
		[t],
	);

	const save = useCallback(async () => {
		if (!session || busyRef.current) return false;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			if (await onSave(exportDataUrl(format), format)) {
				session.markSaved();
				session.setMessage(t("editor.saved"));
				return true;
			}
			return false;
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
			return false;
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [exportDataUrl, format, onSave, session, t]);

	const copy = useCallback(async () => {
		if (!session || busyRef.current) return;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			await onCopy(exportDataUrl("png"));
			session.setMessage(t("editor.copied"));
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [exportDataUrl, onCopy, session, t]);

	const recognizeText = useCallback(async () => {
		if (!session || busyRef.current || ocrLoading) return;
		const requestId = ++ocrRequestRef.current;
		const sourceDataUrl = baseImageDataUrl(session);
		if (!sourceDataUrl) return;
		setOcrLoading(true);
		session.setError("");
		try {
			const result = await onRecognize(sourceDataUrl);
			if (requestId !== ocrRequestRef.current) return;
			setOcrBlocks(result.blocks);
			setOcrVisible(result.blocks.length > 0 && session.snapshot.tool === "select");
			session.setMessage(
				result.blocks.length > 0
					? t("editor.ocr.found", { count: result.blocks.length })
					: t("editor.ocr.empty"),
			);
		} catch (failure) {
			if (requestId !== ocrRequestRef.current) return;
			session.setError(
				failure instanceof Error && failure.message ? failure.message : t("editor.ocr.error"),
			);
		} finally {
			if (requestId === ocrRequestRef.current) setOcrLoading(false);
		}
	}, [ocrLoading, onRecognize, session, t]);

	const toggleOcrOverlay = useCallback(() => {
		setOcrVisible((visible) => {
			if (visible) return false;
			if (session) {
				session.selectObject(null);
				session.setTool("select");
			}
			return true;
		});
	}, [session]);

	const requestLeave = useCallback(
		(intent: "back" | "close") => {
			if (busyRef.current) {
				if (intent === "close") window.electronAPI.cancelPendingExit();
				return;
			}
			if (dirty) {
				setLeaveIntent(intent);
				setShowDiscard(true);
			} else if (intent === "back") onBack();
			else {
				allowCloseRef.current = true;
				window.close();
			}
		},
		[dirty, onBack],
	);
	const handleDiscardOpenChange = useCallback(
		(open: boolean) => {
			setShowDiscard(open);
			if (!open && leaveIntent === "close" && !allowCloseRef.current) {
				window.electronAPI.cancelPendingExit();
			}
		},
		[leaveIntent],
	);

	useEffect(() => {
		const beforeUnload = (event: BeforeUnloadEvent) => {
			if (allowCloseRef.current || (!dirty && !busyRef.current)) return;
			event.preventDefault();
			event.returnValue = "";
			requestLeave("close");
		};
		window.addEventListener("beforeunload", beforeUnload);
		return () => window.removeEventListener("beforeunload", beforeUnload);
	}, [dirty, requestLeave]);

	useEffect(() => {
		const api = window.electronAPI;
		const removeSave = api?.onMenuSaveProject?.(() => void save());
		const removeSaveAs = api?.onMenuSaveProjectAs?.(() => void save());
		const removeLoad = api?.onMenuLoadProject?.(() => requestLeave("back"));
		return () => {
			removeSave?.();
			removeSaveAs?.();
			removeLoad?.();
		};
	}, [requestLeave, save]);

	if (!session) {
		return (
			<main className={styles.holder} role="status">
				{loadError || t("editor.loading")}
			</main>
		);
	}

	const actions: ReactNode = (
		<>
			<button
				type="button"
				className={styles.back}
				onClick={() => requestLeave("back")}
				disabled={busy}
			>
				<ArrowLeft size={17} /> {t("editor.back")}
			</button>
			<button
				type="button"
				data-testid="screenshot-ocr-run"
				className={styles.tool}
				disabled={busy || ocrLoading}
				onClick={() => void recognizeText()}
			>
				<ScanText size={18} /> {t(ocrLoading ? "editor.ocr.running" : "editor.ocr.run")}
			</button>
			{ocrBlocks.length > 0 && (
				<button
					type="button"
					data-testid="screenshot-ocr-toggle"
					className={`${styles.tool} ${ocrVisible ? styles.active : ""}`}
					aria-pressed={ocrVisible}
					disabled={busy}
					onClick={toggleOcrOverlay}
				>
					{ocrVisible ? <EyeOff size={18} /> : <Eye size={18} />}
					{t(ocrVisible ? "editor.ocr.hide" : "editor.ocr.show")}
				</button>
			)}
			<button
				type="button"
				data-testid="screenshot-copy"
				className={styles.tool}
				disabled={busy}
				onClick={() => void copy()}
			>
				<Copy size={17} /> {t("editor.copy")}
			</button>
			<select
				data-testid="screenshot-format"
				className={styles.format}
				aria-label={t("editor.format")}
				value={format}
				disabled={busy}
				onChange={(event) => setFormat(event.target.value as ScreenshotFormat)}
			>
				<option value="png">PNG</option>
				<option value="jpeg">JPEG</option>
			</select>
		</>
	);

	return (
		<EditorSessionProvider session={session}>
			<EditorShell onSave={save} actions={actions}>
				<EditorStage ref={stageRef} wheelMode={wheelMode}>
					<OcrFrame show={ocrVisible}>
						<OcrTextOverlay
							blocks={ocrBlocks}
							renderedHeight={session.document.height * session.snapshot.zoom}
							label={t("editor.ocr.overlayLabel")}
						/>
					</OcrFrame>
				</EditorStage>
			</EditorShell>
			<Dialog open={showDiscard} onOpenChange={handleDiscardOpenChange}>
				<DialogContent className="border-white/10 bg-[#141619] text-white">
					<DialogTitle>{t("editor.discardTitle")}</DialogTitle>
					<DialogDescription>{t("editor.discardDescription")}</DialogDescription>
					<DialogFooter>
						<button
							type="button"
							className={styles.tool}
							onClick={() => {
								handleDiscardOpenChange(false);
							}}
						>
							{t("editor.keepEditing")}
						</button>
						<button
							type="button"
							className={`${styles.tool} ${styles.danger}`}
							onClick={() => {
								if (leaveIntent === "back") onBack();
								else {
									allowCloseRef.current = true;
									window.close();
								}
							}}
						>
							{t("editor.discard")}
						</button>
					</DialogFooter>
				</DialogContent>
			</Dialog>
		</EditorSessionProvider>
	);
}

/** Sits the OCR overlay exactly over the image, wherever the view has panned and zoomed it. */
function OcrFrame({ show, children }: { show: boolean; children: ReactNode }) {
	const zoom = useEditor((snapshot) => snapshot.zoom);
	const panX = useEditor((snapshot) => snapshot.panX);
	const panY = useEditor((snapshot) => snapshot.panY);
	const width = useEditor((snapshot) => snapshot.history.present.width);
	const height = useEditor((snapshot) => snapshot.history.present.height);

	if (!show) return null;
	return (
		<div
			className={styles.ocrFrame}
			style={{
				left: -panX * zoom,
				top: -panY * zoom,
				width: width * zoom,
				height: height * zoom,
			}}
		>
			{children}
		</div>
	);
}
