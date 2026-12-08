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
import { encodeGifBytes, encodeTiffBytes } from "./editor/io/anim";
import { base64OfBytes, encodeBmpBytes } from "./editor/io/bmp";
import { encodeImage } from "./editor/io/codecs";
import type { CropRect } from "./editor/model/types";
import { EditorStage, type EditorStageHandle } from "./editor/render/EditorStage";
import { EditorSession } from "./editor/session/EditorSession";
import { EditorSessionProvider, useEditor } from "./editor/session/sessionStore";
import { EditorShell } from "./editor/ui/EditorShell";
import OcrTextOverlay from "./OcrTextOverlay";
import styles from "./ScreenshotEditor.module.css";

export interface ScreenshotEditorProps {
	image: ScreenshotImage;
	/** A session built before this editor mounted; tabs keep one per image. */
	session?: EditorSession;
	/** Whether this tab answers the keyboard; hidden tabs stay quiet. */
	active?: boolean;
	/** A counter the workspace bumps to ask every tab to save what changed. */
	saveAllSignal?: number;
	/** Hands the workspace this tab's flattened picture, for the PDF merge. */
	registerExport?: (exporter: (() => string) | null) => void;
	onBack: () => void;
	/** Writes a PNG or JPEG the main process encodes; quality tunes the JPEG. */
	onSave: (dataUrl: string, format: ScreenshotFormat, quality?: number) => Promise<boolean>;
	/** Writes bytes the renderer encoded, for the formats the main process cannot. */
	onSaveBytes?: (base64: string, format: ScreenshotFormat) => Promise<boolean>;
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

/** The part of a rendered image a chosen region covers, at its own resolution. */
function cropCanvas(source: HTMLCanvasElement, bounds: CropRect): HTMLCanvasElement {
	const cropped = document.createElement("canvas");
	cropped.width = bounds.width;
	cropped.height = bounds.height;
	const context = cropped.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.drawImage(source, -bounds.x, -bounds.y);
	return cropped;
}

export default function ScreenshotEditor({
	image,
	session: presetSession,
	active = true,
	saveAllSignal = 0,
	registerExport,
	onBack,
	onSave,
	onSaveBytes,
	onCopy,
	onRecognize,
}: ScreenshotEditorProps) {
	const t = useScopedT("screenshot");

	const [format, setFormat] = useState<ScreenshotFormat>("png");
	const [quality, setQuality] = useState(92);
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

	// One session per opened image; a tab hands its session in already open.
	const [builtSession, setBuiltSession] = useState<EditorSession | null>(null);
	const [loadError, setLoadError] = useState("");
	useEffect(() => {
		if (presetSession) {
			setBuiltSession(null);
			setLoadError("");
			return;
		}
		let cancelled = false;
		setBuiltSession(null);
		setLoadError("");
		EditorSession.open(image.dataUrl, image.name).then(
			(opened) => {
				if (!cancelled) setBuiltSession(opened);
			},
			() => {
				if (!cancelled) setLoadError(t("editor.loadError"));
			},
		);
		return () => {
			cancelled = true;
		};
	}, [image.dataUrl, image.name, presetSession, t]);
	const session = presetSession ?? builtSession;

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
		(target: "png" | "jpeg") => {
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
			if (format !== "png" && format !== "jpeg") {
				// WEBP and BMP are encoded here; the main process only writes bytes.
				const canvas = stageRef.current?.exportCanvas();
				if (!canvas) throw new Error(t("editor.exportError"));
				const base64 =
					format === "webp"
						? (canvas.toDataURL("image/webp", quality / 100).split(",")[1] ?? "")
						: format === "gif"
							? base64OfBytes(encodeGifBytes(canvas, 100))
							: format === "tiff"
								? base64OfBytes(encodeTiffBytes(canvas))
								: base64OfBytes(encodeBmpBytes(canvas));
				if (!base64) throw new Error(t("editor.exportError"));
				const written = await onSaveBytes?.(base64, format);
				if (written) {
					session.markSaved();
					session.setMessage(t("editor.saved"));
					return true;
				}
				return false;
			}
			if (await onSave(exportDataUrl(format), format, quality)) {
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
	}, [exportDataUrl, format, onSave, onSaveBytes, quality, session, t]);

	// The workspace collects each tab's flattened picture through this, even
	// while the tab is hidden, for the PDF merge.
	useEffect(() => {
		if (!registerExport) return;
		registerExport(() => exportDataUrl("png"));
		return () => registerExport(null);
	}, [exportDataUrl, registerExport]);

	// The workspace's save-all asks every tab at once; each saves only itself.
	const saveRef = useRef(save);
	useEffect(() => {
		saveRef.current = save;
	}, [save]);
	useEffect(() => {
		if (saveAllSignal > 0) void saveRef.current();
	}, [saveAllSignal]);

	/** Prints the picture — the chosen regions' flattening when there is one. */
	const printImage = useCallback(async () => {
		if (!session || busyRef.current) return;
		const bounds = session.selectionBounds();
		const source = stageRef.current?.exportCanvas();
		if (!source) return;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			const canvas = bounds ? cropCanvas(source, bounds) : source;
			await nativeBridgeClient.screenshot.printImage(encodeImage(canvas, "png"));
			session.setMessage(t("editor.printed"));
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [session, t]);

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

	/** The clipboard of the working image: the chosen regions give and take their pixels. */
	const clipboard = {
		cut: () => void cutSelection(),
		copy: () => void copySelection(),
		paste: () => void pasteFromClipboard(),
	};

	const copySelection = useCallback(async () => {
		if (!session || busyRef.current) return;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			const bounds = session.selectionBounds();
			const source = stageRef.current?.exportCanvas();
			if (!source) throw new Error(t("editor.exportError"));
			await onCopy(encodeImage(bounds ? cropCanvas(source, bounds) : source, "png"));
			session.setMessage(t("editor.copied"));
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [onCopy, session, t]);

	const cutSelection = useCallback(async () => {
		if (!session || busyRef.current) return;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			const bounds = session.selectionBounds();
			const source = stageRef.current?.exportCanvas();
			if (!bounds || !source) throw new Error(t("editor.exportError"));
			await onCopy(encodeImage(cropCanvas(source, bounds), "png"));
			session.deleteSelection();
			session.setMessage(t("editor.cut"));
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [onCopy, session, t]);

	const pasteFromClipboard = useCallback(async () => {
		if (!session || busyRef.current) return;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			const dataUrl = await nativeBridgeClient.screenshot.pasteImage();
			if (!dataUrl) {
				session.setMessage(t("editor.pasteEmpty"));
				return;
			}
			await session.insertImageFromDataUrl(dataUrl, { choose: true });
			session.setMessage(t("editor.pasted"));
		} catch (failure) {
			session.setError(failure instanceof Error ? failure.message : t("editor.exportError"));
		} finally {
			busyRef.current = false;
			session.setBusy(false);
		}
	}, [session, t]);

	const saveSelection = useCallback(async () => {
		if (!session || busyRef.current) return false;
		const bounds = session.selectionBounds();
		const source = stageRef.current?.exportCanvas();
		if (!bounds || !source) return false;
		busyRef.current = true;
		session.setBusy(true);
		session.setError("");
		try {
			// The file holds only what the regions cover; the image itself stays unsaved.
			if (await onSave(encodeImage(cropCanvas(source, bounds), "png"), "png")) {
				session.setMessage(t("editor.savedSelection"));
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
	}, [onSave, session, t]);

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
		// The Edit menu's Cut/Copy/Paste/Select All reach here only on macOS, where
		// the menu is the only route the keys have; elsewhere the keydown handler
		// answers first and the menu accelerator never fires.
		const removeCut = api?.onMenuCut?.(() => void cutSelection());
		const removeCopy = api?.onMenuCopy?.(() => void copySelection());
		const removePaste = api?.onMenuPaste?.(() => void pasteFromClipboard());
		const removeSelectAll = api?.onMenuSelectAll?.(() => session?.selectAll());
		return () => {
			removeSave?.();
			removeSaveAs?.();
			removeLoad?.();
			removeCut?.();
			removeCopy?.();
			removePaste?.();
			removeSelectAll?.();
		};
	}, [copySelection, cutSelection, pasteFromClipboard, requestLeave, save, session]);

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
			{(format === "jpeg" || format === "webp") && (
				<input
					type="number"
					data-testid="screenshot-quality"
					className={styles.format}
					aria-label={t("editor.quality")}
					min={10}
					max={100}
					value={quality}
					disabled={busy}
					onChange={(event) => setQuality(Number(event.target.value))}
				/>
			)}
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
				<option value="webp">WEBP</option>
				<option value="bmp">BMP</option>
				<option value="gif">GIF</option>
				<option value="tiff">TIFF</option>
			</select>
		</>
	);

	return (
		<div
			className={styles.holder}
			style={active ? undefined : { display: "none" }}
			aria-hidden={!active}
		>
			<EditorSessionProvider session={session}>
				<EditorShell
					onSave={save}
					onSaveSelection={saveSelection}
					clipboard={clipboard}
					actions={actions}
					active={active}
					onSaveAll={() => void save()}
					onPrint={() => void printImage()}
				>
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
		</div>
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
