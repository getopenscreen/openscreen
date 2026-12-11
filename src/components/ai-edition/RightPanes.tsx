// Six right-rail panes matching design/openscreen-editor.html. Each control
// reads from + writes to the project document via `useEditorSettings`, so the
// design's UI is the canonical surface (no more "more options" link to a
// legacy panel — the legacy SettingsPanel is still available to the legacy
// VideoEditor and to per-region inspectors, but the panes here are
// self-sufficient).

import {
	AppWindow,
	AudioLines,
	Camera,
	Captions as CaptionsIcon,
	FileText,
	HelpCircle,
	ImagePlus,
	Laptop,
	Loader2,
	type LucideIcon,
	Mic,
	Monitor,
	MousePointerClick,
	Music,
	RefreshCw,
	RotateCcw,
	Sliders,
	Smartphone,
	SquareDashed,
	Trash2,
	Undo2,
	Video,
	X,
} from "lucide-react";

import {
	type ChangeEvent,
	type CSSProperties,
	Fragment,
	memo,
	type ClipboardEvent as ReactClipboardEvent,
	type KeyboardEvent as ReactKeyboardEvent,
	type ReactNode,
	type PointerEvent as ReactPointerEvent,
	useCallback,
	useEffect,
	useId,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { toast } from "sonner";
import { Tooltip, TooltipProvider } from "@/components/ui/tooltip";
import { toFileUrl } from "@/components/video-editor/projectPersistence";
import {
	WALLPAPER_MOTIONS,
	type WallpaperMotion,
	type WebcamBackgroundMode,
} from "@/components/video-editor/types";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import { resolveCaptionLane } from "@/lib/ai-edition/captions/settings";
import {
	AUDIO_FADE_MAX_MS,
	collapseTracksToPills,
	placeAudioTrackInDocument,
	trackGroupId,
} from "@/lib/ai-edition/document/audioTracks";
import { createId } from "@/lib/ai-edition/document/ids";
import { hostAsset } from "@/lib/ai-edition/document/insertion";
import { layoutRuns, setLayoutPreset } from "@/lib/ai-edition/document/layout";
import {
	collectNativeFormats,
	formatFillAvailability,
	isAutoFormatAvailable,
	pickOutputDims,
} from "@/lib/ai-edition/document/outputFormat";
import { PLACEHOLDER_DURATION_SEC } from "@/lib/ai-edition/document/timeline";
import type { InsertSide } from "@/lib/ai-edition/document/transcript";
import {
	type AxcutAsset,
	type AxcutAudioTrack,
	type AxcutClip,
	type AxcutDocument,
	type AxcutTranscript,
	type AxcutTrimRange,
	type AxcutWord,
	audioTrackDefaults,
	createAudioTrack,
} from "@/lib/ai-edition/schema";
import {
	AUDIO_GAIN_DB_LIMIT,
	AUDIO_TRACK_GAIN_DB_MAX,
	AUDIO_TRACK_GAIN_DB_MIN,
	DEFAULT_EDITOR_SETTINGS,
} from "@/lib/ai-edition/store/editorSettings";
import { PLAYBACK_VOLUME_LIMIT_DB, usePlaybackVolume } from "@/lib/ai-edition/store/playbackVolume";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { useCaptions } from "@/lib/ai-edition/store/useCaptions";
import { useEditorSettings } from "@/lib/ai-edition/store/useEditorSettings";
import type { useTimeline } from "@/lib/ai-edition/store/useTimeline";
import {
	buildAggregatedSections,
	type ClipSection,
	type ClipWord,
	findCueWordId,
	isInsertedWord,
	isSilenceWord,
	placementRawExtent,
	placementRawSec,
	type TranscriptLane,
	type TrimRun,
	voiceoverPlacements,
} from "@/lib/ai-edition/timeline/aggregated-transcript";
import { assetCameraSource, hasAnyClipWithCamera } from "@/lib/ai-edition/timeline/camera";
import { isStillAsset } from "@/lib/ai-edition/timeline/clip-parts";
import { breatheCut } from "@/lib/ai-edition/timeline/cut-breath";
import { formatMs, formatSec } from "@/lib/ai-edition/timeline/format";
import { removedRawSpans } from "@/lib/ai-edition/timeline/programme-time";
import {
	type AssetTranscriptionView,
	type TranscriptGateReason,
} from "@/lib/ai-edition/transcription/status";
import { type CommitVoiceTreatment, VOICE_PREVIEW_SECONDS } from "@/lib/ai-edition/voiceTreatment";
import { getAssetPath } from "@/lib/assetPath";
import { resolveWebcamLayoutPreset, supportsWebcamReactiveZoom } from "@/lib/compositeLayout";
import {
	CURSOR_KIND_IDS,
	CURSOR_KINDS,
	CURSOR_THEMES,
	type CursorKind,
	DEFAULT_CURSOR_SPRITES,
	DEFAULT_CURSOR_THEME_ID,
	resolveCursorSprites,
	themePickerPreviewAssets,
} from "@/lib/cursor/cursorThemes";
import { gradientSeedColor, oneColorGradient } from "@/lib/gradientBuilder";
import {
	DEFAULT_WEBCAM_ROUNDNESS,
	FRAME_THEMES,
	type FrameTheme,
	RECORDING_FRAMES,
	type RecordingFrame,
	SETTING_BOUNDS,
	WEBCAM_ANCHOR_GRID,
	WEBCAM_SIZE_MAX,
	WEBCAM_SIZE_MIN,
	type WebcamAnchor,
	type WebcamMask,
	webcamAnchorFractions,
} from "@/lib/projectDefaults";
import {
	classifyWallpaper,
	resolveImageWallpaperUrl,
	WALLPAPER_PATHS,
	WALLPAPER_THUMB_PATHS,
	wallpaperStyle,
} from "@/lib/wallpaper";
import { isNativeCompositorActive, setNativeParam } from "@/native";
import { nativeBridgeClient } from "@/native/client";
import {
	SEGMENTATION_HEIGHT,
	SEGMENTATION_WIDTH,
	segmentCameraFrame,
} from "@/native/compositorViewClient";
import { ROUNDNESS_SLIDER_MAX_PX } from "@/native/paramUnits";
import { wallpaperAcceptsMotion } from "@/native/sceneDescription";
import { ASPECT_RATIO_PRESETS, type AspectRatio } from "@/utils/aspectRatioUtils";
import { useClickSound } from "../../hooks/useClickSound";
import { useCanSegmentCamera } from "../../native/hooks/useSegmentationSupport";
import { CaptionsPane } from "./CaptionsPane";
import { ColorField } from "./ColorField";
import { insertionsEnabled } from "./insertionsEnabled";
import styles from "./NewEditorShell.module.css";
import { useRecordedCursorTypes } from "./recordedCursorTypes";
import { useTranscriptionLabel } from "./TranscriptionStatus";
import { transcriptionBusyLabel } from "./transcriptionBusyLabel";
import { useVoiceTreatment } from "./useVoiceTreatment";
import { VoiceTreatmentPreview } from "./VoiceTreatmentPreview";
import { VoiceTreatmentProgressBar } from "./VoiceTreatmentProgressBar";
import { LayoutPicker } from "./v4/LayoutPicker";

interface PaneProps {
	title: string;
	icon: ReactNode;
	// P3.3 — contextual help shown in a popover when the ? button is clicked.
	helpText: string;
	// A control that belongs to the pane as a whole rather than to any one of its
	// rows, sitting left of the Help button.
	actions?: ReactNode;
	onClose?: () => void;
	children: ReactNode;
}

function Pane({ title, icon, helpText, actions, onClose, children }: PaneProps) {
	const ts = useScopedT("settings");
	const tc = useScopedT("common");
	const helpLabel = ts("panes.help");
	const [helpOpen, setHelpOpen] = useState(false);
	// Its own provider, like `Toggle`: a pane renders without the app's root one in the tests,
	// and every icon-only control inside it has a tooltip.
	return (
		<TooltipProvider>
			<div className={`${styles.pane} ${styles.isActive}`}>
				<header
					className={styles.paneHead}
					style={{
						position: "relative",
						...(onClose ? { paddingRight: "var(--sp-4)" } : {}),
					}}
				>
					{icon ? (
						<span style={{ display: "inline-flex", alignItems: "center", color: "var(--muted)" }}>
							{icon}
						</span>
					) : null}
					<h2>{title}</h2>
					<span
						style={{ marginLeft: "auto", display: "inline-flex", gap: 4, alignItems: "center" }}
					>
						{actions}
						<Tooltip content={helpLabel}>
							<button
								type="button"
								className={styles.iconBtn}
								aria-label={helpLabel}
								aria-expanded={helpOpen}
								onClick={() => setHelpOpen((v) => !v)}
							>
								<HelpCircle size={16} />
							</button>
						</Tooltip>
						{onClose ? (
							<Tooltip content={tc("actions.close")}>
								<button
									type="button"
									className={styles.iconBtn}
									aria-label={tc("actions.close")}
									onClick={onClose}
								>
									<X size={16} />
								</button>
							</Tooltip>
						) : null}
					</span>
					{helpOpen ? (
						<div
							role="note"
							style={{
								position: "absolute",
								top: "calc(100% + 4px)",
								right: 8,
								zIndex: 60,
								maxWidth: 240,
								padding: "10px 12px",
								background: "var(--surface)",
								border: "1px solid var(--border)",
								borderRadius: "var(--r-md)",
								boxShadow: "var(--elev-pop)",
								color: "var(--fg-2)",
								font: "400 12px/1.5 var(--font-body)",
							}}
							onClick={() => setHelpOpen(false)}
						>
							{helpText}
						</div>
					) : null}
				</header>
				<div className={styles.paneBody}>{children}</div>
			</div>
		</TooltipProvider>
	);
}

// ─── Background (section of the Effects pane) ──────────────────────

// keep the gradient palette small and curated — every block renders
// in the picker and gets serialized to legacyEditor on save.
// Spans the same hues as COLOR_PALETTE below rather than leaning on the
// brand mint for half the grid — a wall of green reads as "we only
// have one color" rather than "pick a gradient."
const GRAD_PRESETS: readonly string[] = [
	"linear-gradient(135deg, #eaebed, #bcc0c6)",
	"linear-gradient(135deg, #3b82f6, #8b5cf6)",
	"linear-gradient(135deg, #8b5cf6, #ec4899)",
	"linear-gradient(135deg, #f97316, #ec4899)",
	"linear-gradient(135deg, #f59e0b, #f97316)",
	"linear-gradient(135deg, #10b981, #3b82f6)",
	"linear-gradient(135deg, #22c55e, #10b981)",
	"linear-gradient(135deg, #6b7280, #16171d)",
	"linear-gradient(135deg, #ec4899, #ef4444)",
	"linear-gradient(135deg, #3b82f6, #22c55e)",
	"linear-gradient(135deg, #8b5cf6, #3b82f6)",
	"linear-gradient(135deg, #f59e0b, #ef4444)",
	"linear-gradient(135deg, #16171d, #1e293b)",
	"linear-gradient(135deg, #34d399, #3b82f6)",
	"linear-gradient(135deg, #ef4444, #8b5cf6)",
	"linear-gradient(135deg, #bcc0c6, #eaebed)",
];

const COLOR_PALETTE: readonly string[] = [
	"#16171d",
	"#6b7280",
	"#bcc0c6",
	"#eaebed",
	"#ffffff",
	"#10b981",
	"#0ea371",
	"#34d399",
	"#f59e0b",
	"#ef4444",
	"#3b82f6",
	"#8b5cf6",
	"#ec4899",
	"#f97316",
	"#22c55e",
	"#1e293b",
];

// One source for the file dialog's filter AND the post-pick validation. They were separate
// before — the accept string was an inline copy of a constant living in a module whose
// extension fallback never got wired up, so the dialog offered files the handler then
// dropped on the floor.
const IMAGE_EXTENSIONS = [".jpg", ".jpeg", ".png"];
// `image/jpg` is not the registered type but real systems emit it, so accept it too.
const IMAGE_MIME_TYPES = ["image/jpeg", "image/jpg", "image/png"];
const IMAGE_ACCEPT = [...IMAGE_EXTENSIONS, ...IMAGE_MIME_TYPES].join(",");

/**
 * Whether a picked file is a background image we can use.
 *
 * A blank `type` falls back to the extension: the browser reports no MIME type for some
 * files and some locales on Windows, and a bare `file.type.startsWith("image/")` then
 * rejected perfectly good PNGs — silently, since the handler just returned. That is the
 * case "Allow PNG custom background uploads" fixed once already (its test named a real
 * one: `生成画像1.png`, arriving with no MIME type at all).
 *
 * An explicit non-image type is still a rejection. Only a blank one earns the fallback,
 * so `notes.txt` renamed to `notes.png` does not sneak through on its extension.
 */
export function isSupportedBackgroundImage(type: string, fileName: string): boolean {
	const mime = type.trim().toLowerCase();
	if (mime) {
		return IMAGE_MIME_TYPES.includes(mime);
	}
	const name = fileName.trim().toLowerCase();
	return IMAGE_EXTENSIONS.some((extension) => name.endsWith(extension));
}

/**
 * The "upload custom wallpaper" concern: a hidden `<input type=file>` plus the reader
 * that turns the pick into a `data:` URL.
 *
 * A hook rather than part of `WallpaperPicker` because WHERE the input may be mounted is
 * the caller's problem. `BackgroundSection` renders the picker inside a Popover, and
 * opening the OS file dialog takes focus, which closes the Popover — an input mounted
 * inside it would unmount mid-pick and drop the file. That caller mounts `input` outside
 * the Popover; inline callers mount it next to the picker.
 */
function useWallpaperFileInput(onPicked: (dataUrl: string) => void): {
	pick: () => void;
	input: ReactNode;
} {
	const ts = useScopedT("settings");
	const ref = useRef<HTMLInputElement | null>(null);

	const handleFileSelected = (e: ChangeEvent<HTMLInputElement>) => {
		const file = e.target.files?.[0];
		e.target.value = "";
		if (!file) return;
		if (!isSupportedBackgroundImage(file.type, file.name)) {
			toast.error(ts("background.unsupportedImage"));
			return;
		}
		const reader = new FileReader();
		reader.onload = () => {
			const dataUrl = typeof reader.result === "string" ? reader.result : "";
			if (!dataUrl) {
				toast.error(ts("background.imageReadFailed"));
				return;
			}
			onPicked(dataUrl);
		};
		reader.onerror = () => toast.error(ts("background.imageReadFailed"));
		reader.readAsDataURL(file);
	};

	return {
		pick: () => ref.current?.click(),
		input: (
			<input
				ref={ref}
				type="file"
				accept={IMAGE_ACCEPT}
				style={{ display: "none" }}
				onChange={handleFileSelected}
			/>
		),
	};
}

const WALLPAPER_MOTION_LABEL_KEYS: Record<WallpaperMotion, string> = {
	none: "background.motionNone",
	drift: "background.motionDrift",
	aurora: "background.motionAurora",
	waves: "background.motionWaves",
};

// Wallpaper picker — image / solid color / gradient tabs.
//
// Wallpapers round-trip through the legacyEditor envelope exactly as they did
// in the v2 editor: gradient strings stay as-is, colors as `#hex`, and image
// paths are restricted to `/wallpapers/...` or the user's own data: URLs from
// the upload custom flow.
function BackgroundSection() {
	const ts = useScopedT("settings");
	const { settings, set, setLive, commit, hasDocument } = useEditorSettings();
	const { pick: handlePickFile, input: fileInput } = useWallpaperFileInput((dataUrl) =>
		set({ wallpaper: dataUrl }),
	);

	return (
		<>
			<div className={styles.sectionLabel}>{ts("background.title")}</div>
			{/* Inline, the way Screen Studio sets it: the choice sits on the pane at a glance
			    instead of behind a trigger. Small swatches, eight to a row, are what keep it
			    from pushing the rest of the pane below the fold. */}
			<WallpaperPicker
				value={settings.wallpaper}
				hasDocument={hasDocument}
				onChange={(url) => void set({ wallpaper: url })}
				onLiveChange={(url) => setLive({ wallpaper: url })}
				onCommit={commit}
				onPickFile={handlePickFile}
			/>
			{fileInput}
			{/* Only a gradient or an image can move, so the row comes with one instead of sitting
			    greyed out under a solid colour. The stored choice is kept and comes back with the
			    next wallpaper that moves. */}
			{wallpaperAcceptsMotion(settings.wallpaper) ? (
				<div className={`${styles.field} ${styles.fieldStack}`}>
					<span className={styles.fieldLabel}>{ts("background.motion")}</span>
					<ChoiceRow<WallpaperMotion>
						label={ts("background.motion")}
						options={WALLPAPER_MOTIONS.map((motion) => ({
							value: motion,
							label: ts(WALLPAPER_MOTION_LABEL_KEYS[motion]),
						}))}
						value={settings.wallpaperMotion}
						disabled={!hasDocument}
						onChange={(motion) => void set({ wallpaperMotion: motion })}
					/>
				</div>
			) : null}
			{/* Reads in the order it acts: pick a background, then blur it. Lived under
			    "Effects" while that was a separate facet, which is how a control named
			    "Blur BG" ended up in the tab that doesn't say background. */}
			<div className={styles.sliderGrid}>
				<SliderCell
					label={ts("effects.blurBg")}
					value={settings.backgroundBlur * 100}
					min={0}
					max={100}
					defaultValue={DEFAULT_EDITOR_SETTINGS.backgroundBlur * 100}
					suffix="%"
					disabled={!hasDocument}
					onChange={(v) => {
						setLive({ backgroundBlur: v / 100 });
						if (isNativeCompositorActive()) {
							setNativeParam("backgroundBlur", v / 100);
						}
					}}
					onCommit={() => void commit()}
				/>
			</div>
		</>
	);
}

// keep the user's last data: URL after they switch tabs so the Image
// tab can keep showing it without immediately pushing it back through `set`.
function useMemoCustomWallpapers(current: string): string[] {
	const [cached, setCached] = useState<string[]>([]);
	const lastValue = useRef(current);
	useEffect(() => {
		if (current.startsWith("data:")) {
			setCached((prev) => {
				if (prev[0] === current) return prev;
				return [current, ...prev.filter((u) => u !== current)].slice(0, 6);
			});
		}
		lastValue.current = current;
	}, [current]);
	return cached;
}

/** The seed the one-colour gradient starts from when the wallpaper is not one of its own. */
const GRADIENT_SEED_FALLBACK = "#3b82f6";
const FULL_HEX = /^#[0-9a-f]{6}$/i;

/**
 * The free choice, folded behind the curated set: a "Custom" row under the swatches whose
 * picker holds the wheel, the hex value and the shared presets, like every other colour in
 * the inspector. Reachable in one click, never the first thing offered.
 */
function CustomBackgroundRow({
	label,
	value,
	swatch,
	hasDocument,
	onChange,
	onCommit,
}: {
	label: string;
	value: string;
	swatch?: string;
	hasDocument: boolean;
	onChange: (hex: string) => void;
	onCommit: () => void;
}) {
	const ts = useScopedT("settings");
	return (
		<div className={styles.paneRow}>
			<span className={styles.label}>{ts("background.custom")}</span>
			<ColorField
				label={label}
				value={value}
				swatch={swatch}
				disabled={!hasDocument}
				// Only a complete #rrggbb goes out. ColorField also emits "#abc" while the hex is
				// being typed; forwarding it wrote a value that came back normalised and replaced
				// the draft under the user's fingers.
				onChange={(hex) => {
					if (FULL_HEX.test(hex)) onChange(hex.toLowerCase());
				}}
				onCommit={onCommit}
			/>
		</div>
	);
}

function BackgroundColorTab({
	value,
	hasDocument,
	isSelected,
	onPick,
	onLive,
	onCommit,
	updateNative = true,
}: {
	value: string;
	hasDocument: boolean;
	isSelected: (v: string) => boolean;
	onPick: (next: string) => void;
	onLive: (next: string) => void;
	onCommit: () => void;
	updateNative?: boolean;
}) {
	const ts = useScopedT("settings");
	const pushNative = (color: string) => {
		if (updateNative && isNativeCompositorActive()) {
			setNativeParam("backgroundColor", color);
		}
	};
	const current = /^#[0-9a-f]{6}$/i.test(value) ? value : "#000000";
	return (
		<>
			<div className={styles.bgGrid} style={{ margin: "0 var(--sp-4) 12px" }}>
				{COLOR_PALETTE.map((c) => (
					<button
						type="button"
						key={c}
						className={`${styles.bgThumb} ${isSelected(c) ? styles.isActive : ""}`}
						style={{ background: c }}
						aria-label={ts("background.colorLabel", { color: c })}
						disabled={!hasDocument}
						onClick={() => {
							onPick(c);
							pushNative(c);
						}}
					/>
				))}
			</div>
			<CustomBackgroundRow
				label={ts("background.customColor")}
				value={current}
				hasDocument={hasDocument}
				onChange={onLive}
				onCommit={() => {
					onCommit();
					if (value.startsWith("#")) pushNative(value);
				}}
			/>
		</>
	);
}

export interface WallpaperPickerProps {
	value: string;
	hasDocument: boolean;
	onChange: (val: string) => void;
	onLiveChange?: (val: string) => void;
	onCommit?: () => void;
	updateNativeBackground?: boolean;
	/** Opens the OS file dialog. The hidden `<input>` it clicks belongs to the caller
	 *  (see `useWallpaperFileInput`): where it may be mounted depends on the caller. */
	onPickFile: () => void;
}

export function WallpaperPicker({
	value,
	hasDocument,
	onChange,
	onLiveChange,
	onCommit,
	updateNativeBackground = true,
	onPickFile,
}: WallpaperPickerProps) {
	const ts = useScopedT("settings");
	// Opens on the tab of what is in use, and follows it when the wallpaper changes kind: the
	// pane can mount before the project's wallpaper arrives, and a seed taken once read the
	// default image, so a reopened project with a solid colour showed Image. Browsing a tab
	// changes no wallpaper, so it is never undone.
	const kind = classifyWallpaper(value).kind;
	const [tab, setTab] = useState<"image" | "color" | "gradient">(kind);
	const [shownKind, setShownKind] = useState(kind);
	if (kind !== shownKind) {
		setShownKind(kind);
		setTab(kind);
	}
	// A drag in the colour wheel previews live; the write happens when the picker closes.
	const live = onLiveChange ?? onChange;
	const commit = () => void onCommit?.();
	const customUrls = useMemoCustomWallpapers(value);
	// The colour the user picked, kept as picked: the gradient's first stop is that colour held
	// inside 35–85% lightness, so reading it back would move a dark pick under the user. It only
	// stands while the wallpaper is still the gradient it made; a preset or undo replaces it.
	const [picked, setPicked] = useState<string | null>(null);
	const seed =
		picked && oneColorGradient(picked) === value
			? picked
			: (gradientSeedColor(value) ?? GRADIENT_SEED_FALLBACK);

	const isSelected = (candidate: string) => value === candidate;
	const tabs = [
		{ id: "image", label: ts("background.image") },
		{ id: "gradient", label: ts("background.gradient") },
		{ id: "color", label: ts("background.color") },
	] as const;

	return (
		<>
			{/* role="tab" + aria-selected are what make the tablist mean anything: without
			    them a screen reader announces three plain buttons and never says which one
			    is current. Browsing a tab changes nothing; a swatch does. */}
			<div className={styles.paneTabs} role="tablist">
				{tabs.map(({ id, label }) => (
					<button
						key={id}
						type="button"
						role="tab"
						aria-selected={tab === id}
						className={tab === id ? styles.isActive : ""}
						onClick={() => setTab(id)}
					>
						{label}
					</button>
				))}
			</div>
			{tab === "image" ? (
				<div className={styles.bgGrid}>
					{/* First, so it is found without scrolling past the bundled set. */}
					<Tooltip content={ts("background.uploadCustom")}>
						<button
							type="button"
							className={`${styles.bgThumb} ${styles.bgAdd}`}
							aria-label={ts("background.uploadCustom")}
							disabled={!hasDocument}
							onClick={onPickFile}
						>
							<ImagePlus size={15} />
						</button>
					</Tooltip>
					{customUrls.map((url) => (
						<button
							type="button"
							key={`custom-${url.slice(-32)}`}
							className={`${styles.bgThumb} ${isSelected(url) ? styles.isActive : ""}`}
							style={{ background: `center/cover no-repeat url(${url})` }}
							aria-label={ts("background.customWallpaper")}
							disabled={!hasDocument}
							onClick={() => onChange(url)}
						/>
					))}
					{WALLPAPER_PATHS.map((path, i) => {
						const previewUrl = resolveImageWallpaperUrl(WALLPAPER_THUMB_PATHS[i]);
						return (
							<button
								type="button"
								key={path}
								className={`${styles.bgThumb} ${isSelected(path) ? styles.isActive : ""}`}
								style={{ background: `center/cover no-repeat url(${previewUrl})` }}
								aria-label={ts("background.imageLabel", { index: i + 1 })}
								disabled={!hasDocument}
								onClick={() => onChange(path)}
							/>
						);
					})}
				</div>
			) : tab === "color" ? (
				<BackgroundColorTab
					value={value}
					hasDocument={hasDocument}
					isSelected={isSelected}
					onPick={(color) => onChange(color)}
					onLive={live}
					onCommit={commit}
					updateNative={updateNativeBackground}
				/>
			) : (
				<>
					<div className={styles.bgGrid}>
						{GRAD_PRESETS.map((bg, i) => (
							<button
								type="button"
								key={bg}
								className={`${styles.bgThumb} ${isSelected(bg) ? styles.isActive : ""}`}
								style={{ background: bg }}
								aria-label={ts("background.gradientLabel", { index: i + 1 })}
								disabled={!hasDocument}
								onClick={() => onChange(bg)}
							/>
						))}
					</div>
					<CustomBackgroundRow
						label={ts("background.customGradient")}
						value={seed}
						swatch={oneColorGradient(seed)}
						hasDocument={hasDocument}
						onChange={(hex) => {
							setPicked(hex);
							live(oneColorGradient(hex));
						}}
						onCommit={commit}
					/>
				</>
			)}
		</>
	);
}

// No `TrimTarget`. A cut used to name the thing it belonged to — an asset and a clip —
// which is how a cut authored from the voiceover lane came to be anchored on an audio
// FRAGMENT, where it removed precisely nothing while the word turned red (issue #560).
// A cut names a stretch of the RAW ruler; which clips carry it is worked out at the write
// site, from the clips actually under it.

// ─── Transcript ────────────────────────────────────────────────────
// Aggregated transcript view: one contentEditable region per clip on the
// timeline, in timeline order. Each word is rendered as a `<span
// data-word-id>` inside the editable div. Words inside any `trimRange`
// anchored to the clip are styled red+strikethrough and show a bin icon
// on hover (removing the skip restores them). User actions:
//
//   - Click on a word    → seek (timeline.playhead)
//   - Backspace / Delete → convert selection (or caret-adjacent word)
//                          into a new trimRange (the document's
//                          `timeline.trimRanges[]`, NOT the transcript
//                          text). The deleted word stays in the DOM as
//                          red text — nothing destructive.
//
// `data-word-id` carries the CLIP-SCOPED `ClipWord.id`, never the bare `word.id`. A
// transcript belongs to an asset, so two clips over the same media project the same
// words twice, and silence tokens are numbered from 1 per clip — a bare word id names
// a moment in the media, not a thing on screen. Everything that points at a rendered
// word (React key, cue highlight, caret anchor, the DOM helpers at the bottom of this
// file) goes through `ClipWord.id`. Those helpers treat it as an opaque string, so they
// needed no change beyond the ids they are handed.
//
// Mirrors axcut's apps/web/src/components/CurrentTranscriptView.tsx.
/**
 * Which lane's speech the transcript is read from (issue #560).
 *
 * Shown only when there is a voiceover to switch TO. A one-sided switch is worse
 * than no switch: it asks a question about a lane the project does not have, and
 * every project that never imports audio would carry it forever.
 *
 * A control, not a filter. Everything downstream — word edits, trims, the agent's
 * grounding, captions — consumes the aggregate, so this changes what the whole tab
 * IS rather than hiding part of it.
 */
function TranscriptLaneSwitch({
	lane,
	onChange,
}: {
	lane: TranscriptLane;
	onChange: (lane: TranscriptLane) => void;
}) {
	const ts = useScopedT("settings");
	return (
		<>
			<div className={styles.laneSwitch} role="group" aria-label={ts("transcript.laneLabel")}>
				<button
					type="button"
					className={`${styles.laneSwitchBtn} ${lane === "recording" ? styles.isActive : ""}`}
					aria-pressed={lane === "recording"}
					onClick={() => onChange("recording")}
				>
					<Video size={13} />
					{ts("transcript.laneRecording")}
				</button>
				<button
					type="button"
					className={`${styles.laneSwitchBtn} ${lane === "voiceover" ? styles.isActive : ""}`}
					aria-pressed={lane === "voiceover"}
					onClick={() => onChange("voiceover")}
				>
					<Mic size={13} />
					{ts("transcript.laneVoiceover")}
				</button>
			</div>
			{/* Said out loud, because the choice reaches further than this tab: it decides the
		    text burnt into the exported file. A user must never be surprised by which
		    lane their captions came from. */}
			<p className={styles.laneSwitchNote}>{ts("transcript.laneFeedsCaptions")}</p>
		</>
	);
}

/**
 * Caption settings, reached from the transcript tab (issue #560). Opening them swaps
 * the transcript pane for `CaptionsPane` in the same inspector card, so the settings
 * take the transcript's place and size instead of floating beside it.
 */
function CaptionSettingsButton({ onOpen }: { onOpen: () => void }) {
	const ts = useScopedT("settings");
	return (
		<button type="button" className={styles.paneHeadBtn} onClick={onOpen}>
			<CaptionsIcon size={14} />
			{ts("facets.captions")}
		</button>
	);
}

export function TranscriptPane({
	clips,
	audioTracks,
	transcripts,
	assets,
	trimRanges,
	busyAssetIds,
	transcriptions,
	busyView,
	onSeek,
	onTrimTimelineSpan,
	onRemoveTrimRanges,
	onSetWordText,
	onInsertWord,
	onRemoveWords,
	onRegenerateSpeechWord,
	heygenConnected,
	ttsVisualMode,
	onTtsVisualModeChange,
	onTranscribe,
	canTranscribe,
	isTranscribing,
	blocked,
}: {
	clips: AxcutClip[];
	/** Every audio track on the timeline. Only the voiceover ones can be read from;
	 *  music is not transcribed at all, so it never becomes a lane to choose. */
	audioTracks: AxcutAudioTrack[];
	transcripts: AxcutTranscript[];
	assets: AxcutAsset[];
	trimRanges: AxcutTrimRange[];
	/** Assets whose transcript is being (re)generated right now — their block is
	 *  read-only while the run is in flight, since it is about to be replaced.
	 *  PER ASSET on purpose: a timeline-wide flag made every other clip's word
	 *  stream silently swallow Backspace and hover-bin clicks for the whole
	 *  background pass, with nothing on screen to say why. */
	busyAssetIds: readonly string[];
	transcriptions?: Record<string, AssetTranscriptionView>;
	/** First busy view over the TIMELINE's assets (same scope as `blocked` and
	 *  `isTranscribing`) — the pane-level label reads this, never the whole
	 *  `transcriptions` record, so an off-timeline job cannot relabel controls
	 *  the gate keeps enabled. */
	busyView?: AssetTranscriptionView;
	onSeek: (sec: number) => void;
	onTrimTimelineSpan: (startSec: number, endSec: number, reason: string) => void;
	onRemoveTrimRanges: (trimIds: string[]) => void;
	/** Rewrite ONE word's text. Takes the bare `AxcutWord.id`, never the clip-scoped
	 *  `ClipWord.id`: the transcript belongs to the asset, so a correction lands on the
	 *  media and shows on every clip that plays it — which is the point. */
	onSetWordText: (assetId: string, wordId: string, text: string) => void;
	/** Add a word nobody said, beside the word the caret was resting on. Bare id, as above. */
	onInsertWord: (assetId: string, anchorWordId: string, side: InsertSide, text: string) => void;
	/** Delete inserted words. Only ever called with `source: "synth"` ids — a transcribed
	 *  word is cut with a trim, never deleted. */
	onRemoveWords: (assetId: string, wordIds: string[]) => void;
	onRegenerateSpeechWord?: (
		assetId: string,
		wordId: string,
		visualMode?: "freeze-frame" | "heygen-avatar",
	) => void;
	heygenConnected?: boolean;
	ttsVisualMode?: "freeze-frame" | "heygen-avatar";
	onTtsVisualModeChange?: (mode: "freeze-frame" | "heygen-avatar") => void;
	onTranscribe: () => void;
	canTranscribe: boolean;
	isTranscribing: boolean;
	/** Why no transcript can be had right now, resolved over the timeline's assets
	 *  (`resolveTranscriptGate`). Silent media disable the button; anything else
	 *  leaves it clickable. */
	blocked?: { reason: TranscriptGateReason; message?: string };
}) {
	const ts = useScopedT("settings");
	// Subscribed here, not passed down: the playhead is rewritten every animation
	// frame during playback, and reading it in NewEditorShell re-rendered the whole
	// editor (timeline included) once per frame — see NativePlaybackSync there. Only
	// the cue word derived below actually moves, and `TranscriptClipBlock` is memoised
	// on `cueWordId`, so a frame that doesn't cross a word boundary re-renders nothing
	// but this component's own (cheap) lookup.
	const currentTimeSec = useProjectStore((s) => s.currentTimeSec);

	// Stored in the document, through the caption settings (issue #560). It was local
	// state until the captions had to follow it — and the captions are burnt into the
	// exported file by a path that never runs React, so a lane living here would caption
	// the preview from one lane and the export from the other.
	//
	// `resolveCaptionLane` carries the fallback, in the pure layer for the same reason:
	// deleting the last voiceover pill while reading it must not leave the pane, the
	// preview and the exporter disagreeing about which lane that project has.
	const { settings: captionSettings, set: setCaptionSettings } = useCaptions();
	const document = useProjectStore((s) => s.document);
	// From the RECORDING clips and the whole trim set, never from `placements`: the
	// programme is one thing, and the voiceover lane is asking whether the film still
	// contains a moment — not whether some trim happens to name an audio fragment.
	const removed = useMemo(() => removedRawSpans(clips, trimRanges), [clips, trimRanges]);
	// The take's placements are fed the cuts AND its own insertions, so a word after a pause
	const voiceover = useMemo(
		() => voiceoverPlacements(audioTracks, removed),
		[audioTracks, removed],
	);
	const activeLane = resolveCaptionLane(document, captionSettings);
	const setLane = useCallback(
		(captionLane: TranscriptLane) => {
			void setCaptionSettings({ captionLane });
		},
		[setCaptionSettings],
	);
	const placements = activeLane === "voiceover" ? voiceover : clips;

	const sections = useMemo(
		() => buildAggregatedSections(placements, transcripts, assets, removed),
		[placements, transcripts, assets, removed],
	);

	// `currentTimeSec` is the RAW/document timeline (same referential as the ruler, see
	// NewEditorShell), which is exactly what `findCueWordId` now takes. It used to be
	// resolved through `locateVirtualPosition` into a clip id + source second, and a clip
	// id is something only the recording lane has — so the voiceover lane never
	// highlighted. Raw seconds are the coordinate both lanes share.
	const cueWordId = useMemo(
		() => findCueWordId(sections, currentTimeSec),
		[sections, currentTimeSec],
	);

	const laneSwitch =
		voiceover.length > 0 ? <TranscriptLaneSwitch lane={activeLane} onChange={setLane} /> : null;
	// Asked of the LANE, not the document: a project with a recording transcript and a
	// freshly imported voiceover has transcripts, and the voiceover lane still has
	// nothing to show — the empty state is what says so.
	const hasAnyTranscript = sections.some((section) => section.transcript !== null);
	// Only silence is a dead end: every other reason (a retryable failure, no
	// engine, nothing attempted) leaves the button worth pressing.
	const silentMedia = blocked?.reason === "no-audio";
	const transcriptionLabel = useTranscriptionLabel();
	const [captionsOpen, setCaptionsOpen] = useState(false);
	const paneBusyLabel = transcriptionBusyLabel(
		busyView ??
			(isTranscribing ? { assetId: "", status: "running", phase: "loading-model" } : undefined),
		transcriptionLabel,
	);

	// The insert gesture is dev-only until TTS (see openInsertion), so the copy follows
	// the same gate: release builds must not advertise a dead gesture.
	const helpText = ts("transcript.help");
	const editingHint = ts(
		insertionsEnabled() ? "transcript.editingHintDev" : "transcript.editingHint",
	);

	if (captionsOpen) return <CaptionsPane onClose={() => setCaptionsOpen(false)} />;

	if (placements.length === 0 || !hasAnyTranscript) {
		return (
			<Pane
				title={ts("transcript.title")}
				icon={<FileText size={16} />}
				helpText={helpText}
				actions={<CaptionSettingsButton onOpen={() => setCaptionsOpen(true)} />}
			>
				{laneSwitch}
				<div
					style={{
						display: "flex",
						flexDirection: "column",
						alignItems: "center",
						justifyContent: "center",
						padding: 32,
						gap: 12,
						color: "var(--muted)",
						textAlign: "center",
					}}
				>
					{/* --muted, not --dim: dark --dim is the panel's own colour, so the icon vanished. */}
					<FileText size={28} style={{ color: "var(--muted)" }} />
					<p style={{ font: "500 13px var(--font-body)", color: "var(--fg-2)" }}>
						{placements.length === 0
							? ts("transcript.noClips")
							: isTranscribing
								? (paneBusyLabel ?? ts("transcript.transcribing"))
								: silentMedia
									? ts("transcript.noAudio")
									: ts("transcript.noTranscript")}
					</p>
					<p style={{ font: "400 12px var(--font-body)", color: "var(--muted)", maxWidth: 260 }}>
						{blocked?.reason === "failed" && blocked.message
							? blocked.message
							: ts("transcript.whisperHint")}
					</p>
					<button
						type="button"
						className={`${styles.btn} ${styles.btnPrimary}`}
						onClick={onTranscribe}
						// Nothing to retry on a media with no audio track: the run would
						// fail on the same missing track every time.
						disabled={!canTranscribe || isTranscribing || silentMedia}
					>
						{paneBusyLabel ?? ts("transcript.transcribeNow")}
					</button>
				</div>
			</Pane>
		);
	}

	return (
		<Pane
			title={ts("transcript.title")}
			icon={<FileText size={16} />}
			helpText={helpText}
			actions={<CaptionSettingsButton onOpen={() => setCaptionsOpen(true)} />}
		>
			{laneSwitch}
			{/* The gestures are invisible until tried: nothing on a plain word stream says
			 * that double-click corrects and Backspace cuts. One muted line names them; the
			 * ? popover above carries the long version (amber inserts, hover-bin restore). */}
			<p
				style={{
					margin: 0,
					padding: "2px 4px 6px",
					font: "400 12px/1.5 var(--font-body)",
					color: "var(--muted)",
				}}
			>
				{editingHint}
			</p>
			{insertionsEnabled() && heygenConnected && onTtsVisualModeChange ? (
				<div className={styles.paneRow} style={{ padding: "0 4px 8px" }}>
					<span className={styles.label}>{ts("transcript.visualModeLabel")}</span>
					<div style={{ display: "flex", gap: 4 }}>
						{(["freeze-frame", "heygen-avatar"] as const).map((mode) => (
							<button
								key={mode}
								type="button"
								data-testid={`transcript-visual-mode-${mode}`}
								className={
									(ttsVisualMode ?? "freeze-frame") === mode
										? `${styles.btn} ${styles.btnPrimary}`
										: styles.secondaryBtn
								}
								style={{ padding: "3px 8px", fontSize: 11 }}
								onClick={() => onTtsVisualModeChange(mode)}
							>
								{mode === "heygen-avatar"
									? ts("transcript.heygenAvatar")
									: ts("transcript.freezeFrame")}
							</button>
						))}
					</div>
				</div>
			) : null}
			{sections.map((section, idx) => (
				<TranscriptClipBlock
					key={section.clip.id}
					index={idx}
					section={section}
					busy={busyAssetIds.includes(section.clip.assetId)}
					busyLabel={
						transcriptionBusyLabel(transcriptions?.[section.clip.assetId], transcriptionLabel) ??
						undefined
					}
					cueWordId={cueWordId}
					onSeek={onSeek}
					onTrimTimelineSpan={onTrimTimelineSpan}
					onRemoveTrimRanges={onRemoveTrimRanges}
					onSetWordText={onSetWordText}
					onInsertWord={onInsertWord}
					onRemoveWords={onRemoveWords}
					onRegenerateSpeechWord={onRegenerateSpeechWord}
				/>
			))}
		</Pane>
	);
}

// One contentEditable block per clip — header (vignette + filename +
// range) and a flowing word stream. The stream contains every transcript
// word inside the clip's source range, color-coded by whether the word
// is inside any trimRange. Backspace/Delete adds a new trimRange via
// onTrimTimelineSpan; hover-bin on a skip run removes it via onRemoveTrimRanges.
//
// `memo` matters here: this renders one DOM node per transcript word, and its
// parent now re-renders on every playhead tick (~60×/s during playback). The only
// prop that actually moves with the playhead is `cueWordId`, which changes at word
// boundaries — a few times per second, not sixty. Without the memo, every frame
// would re-render the entire word stream, and React commits all pending updates in
// one pass, so that cost would land on the playhead's own commit too.
const TranscriptClipBlock = memo(function TranscriptClipBlock({
	index,
	section,
	busy,
	busyLabel,
	cueWordId,
	onSeek,
	onTrimTimelineSpan,
	onRemoveTrimRanges,
	onSetWordText,
	onInsertWord,
	onRemoveWords,
	onRegenerateSpeechWord,
}: {
	index: number;
	section: ClipSection;
	busy: boolean;
	busyLabel?: string;
	cueWordId: string | null;
	onSeek: (sec: number) => void;
	onTrimTimelineSpan: (startSec: number, endSec: number, reason: string) => void;
	onRemoveTrimRanges: (trimIds: string[]) => void;
	onSetWordText: (assetId: string, wordId: string, text: string) => void;
	onInsertWord: (assetId: string, anchorWordId: string, side: InsertSide, text: string) => void;
	onRemoveWords: (assetId: string, wordIds: string[]) => void;
	onRegenerateSpeechWord?: (
		assetId: string,
		wordId: string,
		visualMode?: "freeze-frame" | "heygen-avatar",
	) => void;
}) {
	const ts = useScopedT("settings");
	const { clip, asset, words } = section;
	// Memoised: `TranscriptWord` renders once per word, so a fresh object literal here
	// would break referential equality for the whole stream on every parent render.
	// A cut is authored in RAW seconds, CLAMPED to this placement's own extent.
	// `wordsInRange` admits a word by OVERLAP and consecutive fragments have touching
	// source windows, so a word straddling an edge would otherwise produce a span reaching
	// past this placement — and `ventilateTimelineSpanToTrims` walks every clip a span
	// touches, so the overspill would cut the head of a neighbouring clip that has nothing
	// to do with the word the user deleted.
	const toRawSpan = useCallback(
		(startSec: number, endSec: number): [number, number] => {
			const extent = placementRawExtent(clip);
			const lo = extent?.startSec ?? clip.timelineStartSec;
			const hi = extent?.endSec ?? Number.POSITIVE_INFINITY;
			const clamp = (sec: number) => Math.min(Math.max(placementRawSec(clip, sec), lo), hi);
			return [clamp(startSec), clamp(endSec)];
		},
		[clip],
	);
	const filename = asset?.label ?? clip.assetId;
	const sourceRangeLabel =
		clip.sourceEndSec !== undefined
			? `${formatMs(clip.sourceStartSec * 1000)}—${formatMs(clip.sourceEndSec * 1000)}`
			: `${formatMs(clip.sourceStartSec * 1000)}—`;

	const editorRef = useRef<HTMLDivElement | null>(null);
	const pendingCaretWordIdRef = useRef<string | null>(null);

	// auto-scroll the cue word into view as the playback head
	// moves. The right pane has ONE scroll container (paneBody, which
	// already has overflow-y: auto) — the per-clip editor itself is not
	// scrollable, so the cue scroll always lands on the paneBody.
	// Mirrors axcut's `scrollCueWordIntoView` in CurrentTranscriptView
	// (margins keep the highlighted word clear of the editor's edges).
	const SCROLL_MARGIN_PX = 56;
	useLayoutEffect(() => {
		const editor = editorRef.current;
		if (!editor || !cueWordId) return;
		const wordElement = editor.querySelector<HTMLElement>(`[data-word-id="${cueWordId}"]`);
		if (!wordElement) return;
		// walk up to the first scrollable ancestor (paneBody)
		// and scroll so the word element lands inside its viewport.
		let ancestor: HTMLElement | null = wordElement.parentElement;
		while (ancestor && ancestor !== document.body) {
			const style = globalThis.getComputedStyle(ancestor);
			const overflowY = style.overflowY;
			if (overflowY === "auto" || overflowY === "scroll") {
				const ancestorRect = ancestor.getBoundingClientRect();
				const wordRect = wordElement.getBoundingClientRect();
				if (
					wordRect.top >= ancestorRect.top + SCROLL_MARGIN_PX &&
					wordRect.bottom <= ancestorRect.bottom - SCROLL_MARGIN_PX
				) {
					return;
				}
				if (wordRect.top < ancestorRect.top + SCROLL_MARGIN_PX) {
					ancestor.scrollTop -= ancestorRect.top + SCROLL_MARGIN_PX - wordRect.top;
				} else if (wordRect.bottom > ancestorRect.bottom - SCROLL_MARGIN_PX) {
					ancestor.scrollTop += wordRect.bottom - (ancestorRect.bottom - SCROLL_MARGIN_PX);
				}
				return;
			}
			ancestor = ancestor.parentElement;
		}
	}, [cueWordId]);

	// keep the caret anchored to the next kept word after a
	// trimRange is added (so the user can keep deleting without the caret
	// jumping to the start of the block).
	useLayoutEffect(() => {
		const wordId = pendingCaretWordIdRef.current;
		if (!wordId) return;
		pendingCaretWordIdRef.current = null;
		restoreCaretBeforeWord(editorRef.current, wordId);
	});

	const skipWordRange = useCallback(
		(rangeWords: ClipWord[]) => {
			if (busy || rangeWords.length === 0) return;
			// Only skip words that are currently kept (don't double-skip).
			const keptRange = rangeWords.filter((w) => w.kept);
			if (keptRange.length === 0) return;
			// An inserted word has no audio to cut, so Backspace deletes it outright. Only a
			// range made entirely of inserts takes this path: mixed with spoken words the trim
			// covers them anyway — they sit inside its span and read as cut, which is what the
			// keystroke asked for.
			if (keptRange.every((w) => isInsertedWord(w.word))) {
				onRemoveWords(
					clip.assetId,
					keptRange.map((w) => w.word.id),
				);
				return;
			}
			pendingCaretWordIdRef.current = keptRange[0].id;
			const startSec = Math.min(...keptRange.map((w) => w.word.startSec));
			const endSec = Math.max(...keptRange.map((w) => w.word.endSec));
			// Breath next to the speech that stays, so a cut silence does not glue two words.
			const breathed = breatheCut(
				{ startSec, endSec },
				words
					.filter((cw) => !isSilenceWord(cw.word) && !isInsertedWord(cw.word))
					.map((cw) => ({ startSec: cw.word.startSec, endSec: cw.word.endSec, kept: cw.kept })),
			);
			onTrimTimelineSpan(
				...toRawSpan(breathed.startSec, breathed.endSec),
				`Skip ${formatMs(startSec * 1000)}-${formatMs(endSec * 1000)} from ${clip.assetId}.`,
			);
		},
		[busy, clip.assetId, words, toRawSpan, onTrimTimelineSpan, onRemoveWords],
	);

	const removeTrimRun = useCallback(
		(run: TrimRun) => {
			// An empty set is a gap between clips: removed from the film, but by nothing
			// there is a pill for. Otherwise every row goes at once — a cut ventilated across
			// a clip boundary is several rows and ONE pill, and dropping half of it would
			// leave the word still cut with nothing left on screen to say so.
			if (busy || run.trimIds.length === 0) return;
			onRemoveTrimRanges(run.trimIds);
		},
		[busy, onRemoveTrimRanges],
	);

	const cutNativeSelection = useCallback(
		(direction: "backward" | "forward") => {
			const editor = editorRef.current;
			const selection = globalThis.getSelection();
			if (!selection || !editor) return false;
			if (!editor.contains(selection.anchorNode) || !editor.contains(selection.focusNode)) {
				return false;
			}
			if (selection.isCollapsed) {
				const wordId = findCollapsedDeletionWordId(
					editor,
					selection.anchorNode,
					selection.anchorOffset,
					direction,
					words,
				);
				if (!wordId) return false;
				const cw = words.find((w) => w.id === wordId);
				if (!cw) return false;
				skipWordRange([cw]);
				return true;
			}
			// for a non-collapsed selection, the anchor/focus
			// already identify the endpoints — no need to apply the
			// "Backspace at start of word" / "Delete at end of word"
			// boundary heuristic (that fallback is for collapsed carets
			// only — it would return the previous/next word here and
			// shrink the trim range to a few words at the selection
			// boundary). Use findWordId directly to get the word
			// containing each endpoint.
			const anchorId = findWordId(selection.anchorNode);
			const focusId = findWordId(selection.focusNode);
			if (!anchorId || !focusId) return false;
			const fromIdx = words.findIndex((w) => w.id === anchorId);
			const toIdx = words.findIndex((w) => w.id === focusId);
			if (fromIdx < 0 || toIdx < 0) return false;
			const [lo, hi] = fromIdx <= toIdx ? [fromIdx, toIdx] : [toIdx, fromIdx];
			skipWordRange(words.slice(lo, hi + 1));
			return true;
		},
		[skipWordRange, words],
	);

	const handleKeyDown = useCallback(
		(event: ReactKeyboardEvent<HTMLDivElement>) => {
			if (event.key !== "Backspace" && event.key !== "Delete") return;
			event.preventDefault();
			cutNativeSelection(event.key === "Backspace" ? "backward" : "forward");
		},
		[cutNativeSelection],
	);

	// The word an insert will sit beside, and what has been typed into it so far. Held on
	// the block rather than the word, because the field belongs BETWEEN two words: the id is
	// only how it finds its place in the stream.
	const [insertion, setInsertion] = useState<{
		clipWordId: string;
		side: InsertSide;
		draft: string;
	} | null>(null);
	const insertionAbandonedRef = useRef(false);

	const openInsertion = useCallback(
		(seed: string) => {
			// The gesture, hidden. The shell refuses again where it would reach the document.
			if (!insertionsEnabled()) return;
			if (busy || !seed.trim()) return;
			const editor = editorRef.current;
			const selection = globalThis.getSelection();
			if (!editor || !selection) return;
			if (!editor.contains(selection.anchorNode)) return;
			const caret = findInsertionAnchor(editor, selection.anchorNode, selection.anchorOffset);
			if (!caret) return;
			const anchor = resolveInsertionAnchor(words, caret.clipWordId, caret.side);
			if (!anchor) return;
			setInsertion({ ...anchor, draft: seed });
		},
		[busy, words],
	);

	const commitInsertion = useCallback(() => {
		const pending = insertion;
		setInsertion(null);
		if (!pending) return;
		const text = pending.draft.trim();
		if (!text) return;
		const anchor = words.find((w) => w.id === pending.clipWordId);
		if (!anchor) return;
		onInsertWord(clip.assetId, anchor.word.id, pending.side, text);
	}, [insertion, words, onInsertWord, clip.assetId]);

	// Attached to the DOM, not through React's `onBeforeInput`.
	//
	// React 18 does not build that synthetic event from the native `beforeinput`: it
	// derives it from the legacy `textInput`, whose event object is a `TextEvent` and
	// carries no `inputType` at all. So the guard that was supposed to keep typed text out
	// of the projection threw `Cannot read properties of undefined (reading 'startsWith')`
	// on every character, never reached its own `preventDefault`, and let the character
	// land in the contentEditable — the exact desynchronisation between the DOM and `words`
	// it was written to prevent. Verified in the browser before this was moved.
	//
	// The native event is a real `InputEvent`, its `inputType` is the thing both branches
	// switch on, and preventing it actually stops the browser.
	useEffect(() => {
		const editor = editorRef.current;
		if (!editor) return;
		const onBeforeInput = (event: InputEvent) => {
			// The word editor and the insertion field are `<input>`s INSIDE this element, so
			// their own typing bubbles here natively — React's `stopPropagation` only ever
			// stopped the synthetic tree. Their text is theirs.
			if (event.target instanceof HTMLInputElement) return;
			// Default-deny: the block is contentEditable only to carry a caret, so no native
			// edit may land in it. Not only the two families handled below: Ctrl/Cmd+B, I and U
			// reach here as `formatBold`, `formatItalic` and `formatUnderline`, and let through
			// they styled the DOM behind `words`' back (#1038). Undo loses nothing: Ctrl/Cmd+Z
			// goes to the document undo (keydown, or the Edit menu on macOS), never to the
			// browser's text history, which has nothing of this block's edits in it anyway.
			event.preventDefault();
			if (event.inputType.startsWith("delete")) {
				cutNativeSelection(event.inputType === "deleteContentForward" ? "forward" : "backward");
				return;
			}
			// Free text never lands in the block itself: every run of text here maps back to a
			// `transcript.words` entry by id, and typed characters have no id. What they open
			// instead is a field beside the word the caret was on, whose commit creates a real
			// word to hold them. So the gesture is the document one — put the caret somewhere
			// and type — without the DOM ever getting ahead of `words`.
			if (event.inputType.startsWith("insert")) openInsertion(event.data ?? "");
		};
		editor.addEventListener("beforeinput", onBeforeInput);
		return () => editor.removeEventListener("beforeinput", onBeforeInput);
	}, [cutNativeSelection, openInsertion]);

	const handlePaste = useCallback(
		(event: ReactClipboardEvent<HTMLDivElement>) => {
			// Handled here rather than through `insertFromPaste`: preventing the paste stops
			// that beforeinput from ever firing, and this is the only place the clipboard text
			// is still readable.
			event.preventDefault();
			openInsertion(event.clipboardData.getData("text/plain"));
		},
		[openInsertion],
	);

	const handlePointerUp = useCallback(
		(event: ReactPointerEvent<HTMLDivElement>) => {
			if (event.button !== 0) return;
			// a click on the trim-pill button (bin) bubbles up here
			// before the button's onClick fires. Skip those — the bin's own
			// handler is responsible for restoring the skip range.
			if (event.target instanceof Element && event.target.closest("button")) return;
			const editor = editorRef.current;
			if (!editor) return;
			const selection = globalThis.getSelection();
			if (selection && !selection.isCollapsed) return; // user is selecting text — let them

			// clicks land on the deepest element under the cursor,
			// which is usually the text node inside a word span. Text nodes
			// don't have `closest`, and a non-filler word's text is rendered
			// as a bare text node (no inner span). Walk up to an Element
			// first, then look for the enclosing word span.
			const targetEl =
				event.target instanceof Element
					? event.target
					: event.target instanceof Text
						? (event.target.parentElement ?? null)
						: null;
			if (!targetEl) return;
			const wordEl = targetEl.closest<HTMLElement>("[data-word-id]");
			if (!wordEl?.dataset.wordId) return;
			const cw = words.find((w) => w.id === wordEl.dataset.wordId);
			if (!cw) return;
			// `onSeek` takes RAW TIMELINE seconds (its other callers pass `timelineStartSec`;
			// `handleSeek` forwards `isSource: false`), but a word's times are the ASSET's
			// source seconds. Shift by this clip's offset — a raw clip is identity between
			// source and raw time apart from where it sits on the ruler. Passing the source
			// value straight through sent every click in a clip that doesn't start at ruler 0
			// backwards into whichever clip covers that raw moment; it only looked right on a
			// single clip at the head of the timeline, where the two coordinates coincide.
			onSeek(clip.timelineStartSec + (cw.word.startSec - clip.sourceStartSec));
		},
		[onSeek, words, clip.timelineStartSec, clip.sourceStartSec],
	);

	return (
		<span
			style={{
				display: "block",
				marginBottom: 16,
			}}
		>
			<span
				style={{
					display: "flex",
					alignItems: "center",
					gap: 10,
					padding: "0 4px 4px",
					borderBottom: "1px solid var(--border-soft)",
					marginBottom: 6,
				}}
			>
				<span
					style={{
						width: 22,
						height: 22,
						display: "inline-flex",
						alignItems: "center",
						justifyContent: "center",
						background: "var(--accent-soft)",
						color: "var(--accent)",
						borderRadius: "var(--r-sm)",
						font: "700 12px/1 var(--font-body)",
						fontVariantNumeric: "tabular-nums",
						flexShrink: 0,
					}}
				>
					{index + 1}
				</span>
				<span style={{ minWidth: 0, flex: 1 }}>
					<span
						style={{
							display: "block",
							font: "600 13px/1.2 var(--font-body)",
							color: "var(--fg)",
							overflow: "hidden",
							textOverflow: "ellipsis",
							whiteSpace: "nowrap",
						}}
					>
						{filename}
					</span>
					<span
						style={{
							display: "block",
							font: "400 12px/1.3 var(--font-body)",
							fontVariantNumeric: "tabular-nums",
							color: "var(--muted)",
							marginTop: 2,
						}}
					>
						{ts("transcript.clipLabel", { index: index + 1 })} · {sourceRangeLabel}
					</span>
				</span>
				{/* A block whose transcript is being regenerated is read-only — say it,
				    rather than letting the word stream look live and drop the edits. */}
				{busy ? (
					<span
						style={{
							display: "inline-flex",
							alignItems: "center",
							gap: 5,
							flexShrink: 0,
							font: "500 12px/1 var(--font-body)",
							color: "var(--accent)",
						}}
					>
						<Loader2 size={12} className="animate-spin" />
						{busyLabel ?? ts("transcript.transcribing")}
					</span>
				) : null}
			</span>
			{words.length === 0 ? (
				// A still is never transcribed, so the regenerate advice does not apply to it.
				asset && isStillAsset(asset) && !busy ? null : (
					<p
						style={{
							margin: 0,
							padding: "4px 4px",
							font: "400 12px/1.5 var(--font-body)",
							color: "var(--muted)",
							fontStyle: "italic",
						}}
					>
						{busy
							? (busyLabel ?? ts("transcript.transcribing"))
							: ts("transcript.noClipTranscript")}
					</p>
				)
			) : (
				<div
					ref={editorRef}
					role="textbox"
					tabIndex={0}
					contentEditable={!busy}
					// Ctrl/Cmd+Z here undoes the document: the browser's text history never sees
					// a transcript edit (see `undo.ts`).
					data-document-undo="true"
					aria-busy={busy}
					aria-readonly={busy}
					suppressContentEditableWarning
					spellCheck={false}
					aria-label={ts("transcript.editorAria", { filename })}
					aria-multiline="true"
					onKeyDown={handleKeyDown}
					onPaste={handlePaste}
					onPointerUp={handlePointerUp}
					style={{
						// Inline so a split clip reads as one sentence rather than one line per
						// piece. The block that fronts a run still owns the header above it.
						display: "inline",
						padding: "4px 4px",
						font: "400 13px/1.65 var(--font-body)",
						color: "var(--fg)",
						textWrap: "pretty",
						// Read-only while its transcript is being regenerated: the cursor
						// and the wash are what stop it from reading as an editor that
						// ignores you (see the `busy` note on TranscriptPane).
						cursor: busy ? "progress" : "text",
						opacity: busy ? 0.6 : 1,
						outline: "none",
						// no overflow on the per-clip editor — the
						// parent paneBody (already overflow-y: auto) is the
						// single scroll container for the whole transcript.
						// Scrolling within the editor would create a nested
						// scrollbar that breaks the cue auto-scroll UX.
					}}
				>
					{words.map((cw) => {
						const field =
							insertion?.clipWordId === cw.id ? (
								<InsertionField
									value={insertion.draft}
									label={ts("transcript.insertAria")}
									onChange={(draft) => setInsertion({ ...insertion, draft })}
									onCommit={commitInsertion}
									onCancel={() => {
										insertionAbandonedRef.current = true;
										setInsertion(null);
									}}
									abandonedRef={insertionAbandonedRef}
								/>
							) : null;
						return (
							<Fragment key={cw.id}>
								{insertion?.side === "before" ? field : null}
								<TranscriptWord
									cw={cw}
									isCue={cw.id === cueWordId}
									editable={!busy}
									assetId={clip.assetId}
									toRawSpan={toRawSpan}
									onRestore={removeTrimRun}
									onTrimTimelineSpan={onTrimTimelineSpan}
									onSetWordText={onSetWordText}
									onRemoveWords={onRemoveWords}
									onRegenerateSpeechWord={onRegenerateSpeechWord}
								/>
								{insertion?.side === "after" ? field : null}
							</Fragment>
						);
					})}
				</div>
			)}
		</span>
	);
});

// One word inside the editable block. Kept words render plain; removed
// words (inside a skip range) render red+strikethrough with a hover bin.
// `isCue` highlights the word the playback head is currently inside with
// an accent underline (matches axcut's `word.transcript-word.cue` rule).
//
// `memo` for the same reason as `TranscriptClipBlock`, one level down — and it
// is the level that actually decides the cost. The block's memo assumes
// `cueWordId` moves "a few times per second, not sixty", which holds for
// playback at 1x and NOT for a scrub: dragging the playhead crosses many words
// per frame, so `cueWordId` changes on essentially every frame and the block
// re-renders. Without a memo here that meant re-rendering one component per
// transcript word, every frame. Measured over a 40-frame scrub in jsdom:
// 19.6 ms/frame at 100 words, 132.6 ms at 4501 (a real 30-minute recording) —
// the cost was simply proportional to transcript length. With the memo only
// the two words whose `isCue` actually flipped re-render.
//
// This holds because every other prop is referentially stable across a
// playhead tick: `cw` comes from the memoised `sections`, `assetId` from a
// `useMemo`, and both callbacks from `useCallback`s that do not depend on time.
const TranscriptWord = memo(function TranscriptWord({
	cw,
	isCue,
	editable,
	assetId,
	toRawSpan,
	onRestore,
	onTrimTimelineSpan,
	onSetWordText,
	onRemoveWords,
	onRegenerateSpeechWord,
}: {
	cw: ClipWord;
	isCue: boolean;
	/** False while this clip's transcript is being regenerated — the words on screen are
	 *  about to be replaced, so an edit typed into them would be thrown away. */
	editable: boolean;
	assetId: string;
	/** Clamped source→raw for this word's placement — see `toRawSpan` above. */
	toRawSpan: (startSec: number, endSec: number) => [number, number];
	onRestore: (run: TrimRun) => void;
	onTrimTimelineSpan: (startSec: number, endSec: number, reason: string) => void;
	onSetWordText: (assetId: string, wordId: string, text: string) => void;
	onRemoveWords: (assetId: string, wordIds: string[]) => void;
	onRegenerateSpeechWord?: (
		assetId: string,
		wordId: string,
		visualMode?: "freeze-frame" | "heygen-avatar",
	) => void;
}) {
	const ts = useScopedT("settings");
	const [hover, setHover] = useState(false);
	// The text being typed, or null when the word is not under edit.
	const [draft, setDraft] = useState<string | null>(null);
	// Escape unmounts the field, and an abandoned field's blur must not commit what the
	// user just walked away from.
	const abandonedRef = useRef(false);
	const removed = !cw.kept;
	// `originalText` is only ever written by a user edit (see `document/transcript.ts`), so
	// it is what tells a corrected word from a transcribed one.
	const original = cw.word.originalText;
	const corrected = original !== undefined;
	const blanked = corrected && cw.word.text.trim().length === 0;

	const startEditing = useCallback(() => {
		if (!editable) return;
		// Correcting a transcribed word is a shipped feature; retyping an INSERTED one asks
		// for generated media of a new length, which is the same thing the insert gesture is
		// gated on. Not offered rather than silently refused — the shell refuses too.
		if (!insertionsEnabled() && isInsertedWord(cw.word)) return;
		setDraft(cw.word.text);
	}, [editable, cw.word]);

	const commitDraft = useCallback(() => {
		const next = (draft ?? "").trim();
		setDraft(null);
		if (next === cw.word.text) return;
		onSetWordText(assetId, cw.word.id, next);
	}, [draft, cw.word.text, cw.word.id, onSetWordText, assetId]);

	const inserted = isInsertedWord(cw.word);

	const removeInserted = useCallback(() => {
		onRemoveWords(assetId, [cw.word.id]);
	}, [onRemoveWords, assetId, cw.word.id]);

	const revert = useCallback(() => {
		if (original === undefined) return;
		// Writing the original back through the same path is what clears the provenance
		// pair — there is no separate "unedit" operation that could fall out of step.
		onSetWordText(assetId, cw.word.id, original);
	}, [original, cw.word.id, onSetWordText, assetId]);

	if (isSilenceWord(cw.word)) {
		const durationSec = cw.word.endSec - cw.word.startSec;
		const duration = durationSec.toFixed(1);
		const label = ts("transcript.silence", { duration });
		if (removed) {
			return (
				<button
					type="button"
					contentEditable={false}
					data-word-id={cw.id}
					data-silence="true"
					title={ts("transcript.restoreSilence", { duration })}
					aria-label={ts("transcript.restoreSilence", { duration })}
					onClick={(e) => {
						e.stopPropagation();
						onRestore({
							trimIds: cw.trimIds,
							assetId: "",
							startWordIndex: 0,
							endWordIndex: 0,
							durationSec: 0,
						});
					}}
					style={{
						display: "inline-flex",
						alignItems: "center",
						margin: "0 3px 2px 0",
						padding: "1px 6px",
						borderRadius: 999,
						border: "1px solid var(--danger)",
						background: "var(--danger-soft)",
						color: "var(--danger)",
						font: "600 11px/1.5 var(--font-mono)",
						textDecoration: "line-through",
						cursor: "pointer",
					}}
				>
					{label}
				</button>
			);
		}
		return (
			<button
				type="button"
				contentEditable={false}
				data-word-id={cw.id}
				data-silence="true"
				title={ts("transcript.trimSilence", { duration })}
				aria-label={ts("transcript.trimSilence", { duration })}
				onClick={(e) => {
					e.stopPropagation();
					onTrimTimelineSpan(
						...toRawSpan(cw.word.startSec, cw.word.endSec),
						`Skip silence ${formatMs(cw.word.startSec * 1000)}-${formatMs(cw.word.endSec * 1000)}.`,
					);
				}}
				style={{
					display: "inline-flex",
					alignItems: "center",
					margin: "0 3px 2px 0",
					padding: "1px 6px",
					borderRadius: 999,
					border: "1px dashed var(--border-hi)",
					background: "transparent",
					color: "var(--muted)",
					font: "500 11px/1.5 var(--font-mono)",
					cursor: "pointer",
				}}
			>
				{label}
			</button>
		);
	}

	// The inline editor. `contentEditable={false}` keeps the browser from treating it as
	// part of the enclosing editable block, and every event it raises is stopped here rather
	// than in the block handlers: Backspace inside the field has to type, not cut, and a
	// click in it must not seek.
	if (draft !== null) {
		return (
			<input
				contentEditable={false}
				data-word-id={cw.id}
				data-word-editor="true"
				value={draft}
				// The field exists only because the user just double-clicked the word it
				// replaces, so focus follows the gesture rather than stealing it.
				autoFocus
				aria-label={ts("transcript.editWord", { word: cw.word.text })}
				onChange={(event) => setDraft(event.target.value)}
				onFocus={(event) => event.currentTarget.select()}
				onBlur={() => {
					if (abandonedRef.current) {
						abandonedRef.current = false;
						return;
					}
					commitDraft();
				}}
				onKeyDown={(event) => {
					event.stopPropagation();
					if (event.key === "Enter") {
						event.preventDefault();
						commitDraft();
					} else if (event.key === "Escape") {
						event.preventDefault();
						abandonedRef.current = true;
						setDraft(null);
					}
				}}
				onPaste={(event) => event.stopPropagation()}
				onPointerUp={(event) => event.stopPropagation()}
				style={{
					display: "inline",
					// `ch` is the digit width, not the real glyph width, so this only
					// approximates the word it replaces — the slack keeps it from clipping.
					width: `${Math.max(draft.length, 3) + 2}ch`,
					margin: 0,
					padding: "0 2px",
					border: 0,
					borderBottom: "2px solid var(--accent)",
					borderRadius: 0,
					background: "var(--accent-soft)",
					color: "var(--fg)",
					font: "inherit",
					outline: "none",
				}}
			/>
		);
	}

	// A word nobody said. Amber rather than the accent: this one is not a fix to what was
	// heard, it is text with no sound underneath — the caveat is the point. Double-click
	// rewrites it like any other word; the cross deletes it, because there is no audio for a
	// trim to remove.
	if (inserted) {
		return (
			<span
				data-word-id={cw.id}
				data-start-sec={cw.word.startSec}
				data-end-sec={cw.word.endSec}
				data-inserted="true"
				data-skip-id={cw.trimIds[0] ?? undefined}
				style={{
					display: "inline",
					position: hover ? "relative" : undefined,
					opacity: removed ? 0.6 : 1,
				}}
				onMouseEnter={() => setHover(true)}
				onMouseLeave={() => setHover(false)}
				onDoubleClick={(e) => {
					e.preventDefault();
					e.stopPropagation();
					startEditing();
				}}
			>
				<span
					contentEditable={false}
					title={ts("transcript.insertedWord")}
					style={{
						display: "inline-flex",
						alignItems: "center",
						margin: "0 3px 2px 0",
						padding: "1px 7px",
						borderRadius: 999,
						border: "1px solid var(--warn)",
						background: "var(--warn-soft)",
						color: "var(--warn)",
						font: "600 12px/1.5 var(--font-body)",
						textDecoration: removed ? "line-through" : "none",
					}}
				>
					{cw.word.text}
				</span>
				{hover ? (
					<>
						{onRegenerateSpeechWord && editable ? (
							<WordChipButton
								label={ts("transcript.regenerateSpeech", { word: cw.word.text })}
								tone="var(--accent)"
								onPress={() => onRegenerateSpeechWord(assetId, cw.word.id)}
							>
								<RefreshCw size={11} strokeWidth={1.9} aria-hidden="true" />
							</WordChipButton>
						) : null}
						<WordChipButton
							label={ts("transcript.removeInserted", { word: cw.word.text })}
							tone="var(--warn)"
							onPress={removeInserted}
						>
							<Trash2 size={12} strokeWidth={1.9} aria-hidden="true" />
						</WordChipButton>
					</>
				) : null}{" "}
			</span>
		);
	}

	// A word the user emptied. It still owns a span of the media, so it keeps a place in
	// the stream: rendered as its own (empty) text it would be a bare space — invisible,
	// impossible to click, and therefore impossible to undo.
	if (blanked) {
		return (
			<span
				data-word-id={cw.id}
				data-start-sec={cw.word.startSec}
				data-end-sec={cw.word.endSec}
				data-blanked="true"
				style={{ display: "inline", position: hover ? "relative" : undefined }}
				onMouseEnter={() => setHover(true)}
				onMouseLeave={() => setHover(false)}
				onDoubleClick={(e) => {
					e.preventDefault();
					e.stopPropagation();
					startEditing();
				}}
			>
				<span
					contentEditable={false}
					title={ts("transcript.correctedWord", { original })}
					style={{
						display: "inline-flex",
						alignItems: "center",
						margin: "0 3px 2px 0",
						padding: "1px 6px",
						borderRadius: 999,
						border: "1px dashed var(--border-hi)",
						background: "var(--surface-2)",
						color: "var(--muted)",
						font: "500 11px/1.5 var(--font-mono)",
						fontStyle: "italic",
					}}
				>
					{ts("transcript.blankedWord")}
				</span>
				{hover ? (
					<RevertWordButton label={ts("transcript.revertWord", { original })} onRevert={revert} />
				) : null}{" "}
			</span>
		);
	}

	return (
		<span
			data-word-id={cw.id}
			data-start-sec={cw.word.startSec}
			data-end-sec={cw.word.endSec}
			data-skip-id={cw.trimIds[0] ?? undefined}
			data-corrected={corrected ? "true" : undefined}
			data-cue={isCue ? "true" : undefined}
			title={corrected ? ts("transcript.correctedWord", { original }) : undefined}
			style={{
				display: "inline",
				// Anchors the hover chip (`WordChipButton`). Only while hovered: a long transcript
				// would otherwise be thousands of positioned spans.
				position: hover ? "relative" : undefined,
				// A cut word stays the loudest thing about itself: when a word is both cut and
				// corrected, the strike-through wins and the correction mark steps aside.
				color: removed ? "var(--danger)" : corrected ? "var(--accent)" : "var(--fg)",
				fontWeight: removed ? 600 : 400,
				textDecoration: removed ? "line-through" : corrected ? "underline" : "none",
				textDecorationStyle: !removed && corrected ? "dotted" : undefined,
				textDecorationThickness: !removed && corrected ? 2 : undefined,
				textUnderlineOffset: !removed && corrected ? 3 : undefined,
				textDecorationColor: removed ? "var(--danger)" : corrected ? "var(--accent)" : undefined,
				opacity: removed ? 0.9 : 1,
				borderBottom: isCue ? "2px solid var(--accent)" : "none",
				paddingBottom: isCue ? 1 : 0,
			}}
			onMouseEnter={() => setHover(true)}
			onMouseLeave={() => setHover(false)}
			onDoubleClick={(e) => {
				// Without this the browser selects the word inside the enclosing
				// contentEditable; the field about to replace it does its own selecting.
				e.preventDefault();
				e.stopPropagation();
				startEditing();
			}}
		>
			{/* no filler chip. axcut renders every word the same way;
			    the LLM is the only place that names a word a filler (via the
			    filler_or_hesitation reason when generating suggestions). */}
			{cw.word.text}{" "}
			{removed && hover && cw.trimIds.length > 0 ? (
				<WordChipButton
					label={ts("transcript.restoreWord", { word: cw.word.text })}
					tone="var(--danger)"
					onPress={() =>
						// build a minimal TrimRun stub — only the ids are
						// read by onRestore.
						onRestore({
							trimIds: cw.trimIds,
							assetId: "",
							startWordIndex: 0,
							endWordIndex: 0,
							durationSec: 0,
						})
					}
				>
					<Trash2 size={12} strokeWidth={1.9} aria-hidden="true" />
				</WordChipButton>
			) : null}
			{/* A cut word's bin already restores it — showing the revert beside it would put
			    two undos for two different things one pixel apart. */}
			{!removed && corrected && hover ? (
				<RevertWordButton label={ts("transcript.revertWord", { original })} onRevert={revert} />
			) : null}
		</span>
	);
});

/** Hover affordance on a corrected word: put the transcriber's own text back. Mirrors the
 *  bin on a cut word — same size, same place, the accent rather than the danger colour,
 *  since reverting a correction restores something instead of removing it. */
function RevertWordButton({ label, onRevert }: { label: string; onRevert: () => void }) {
	return (
		<WordChipButton label={label} tone="var(--accent)" onPress={onRevert}>
			<Undo2 size={12} strokeWidth={1.9} aria-hidden="true" />
		</WordChipButton>
	);
}

/** The one hover control shape the word stream uses, in whichever colour says what it does.
 *  `contentEditable={false}` keeps it out of the enclosing editable block, and the click is
 *  stopped so it never reaches the seek handler underneath.
 *
 *  Laid over the stream, just past the word, rather than in it (#1012). In the flow it
 *  reflowed the paragraph on every hover, and after a word ending its line it wrapped to
 *  the start of the next one: reaching it meant leaving the word, which took it away. So
 *  the host word must be `position: relative` while it shows one. The gap before the chip
 *  is the button's own padding, not a margin: a margin is a strip that belongs to neither,
 *  and crossing it un-hovers the word. */
function WordChipButton({
	label,
	tone,
	onPress,
	children,
}: {
	label: string;
	tone: string;
	onPress: () => void;
	children: ReactNode;
}) {
	return (
		<Tooltip content={label}>
			<button
				type="button"
				contentEditable={false}
				aria-label={label}
				onClick={(e) => {
					e.stopPropagation();
					onPress();
				}}
				style={{
					position: "absolute",
					left: "100%",
					top: "50%",
					transform: "translateY(-50%)",
					display: "flex",
					padding: "0 0 0 4px",
					border: 0,
					background: "transparent",
					cursor: "pointer",
				}}
			>
				<span
					style={{
						display: "inline-flex",
						alignItems: "center",
						justifyContent: "center",
						width: 18,
						height: 18,
						borderRadius: 4,
						background: tone,
						color: "white",
					}}
				>
					{children}
				</span>
			</button>
		</Tooltip>
	);
}

/**
 * The field a typed character opens between two words. It is not a word yet — nothing is
 * written until it commits — so it carries no `data-word-id` and no place in `words`.
 *
 * Every event it raises is stopped at the field, for the same reason the word editor stops
 * its own: the block around it reads Backspace as a cut and a click as a seek.
 */
function InsertionField({
	value,
	label,
	onChange,
	onCommit,
	onCancel,
	abandonedRef,
}: {
	value: string;
	label: string;
	onChange: (value: string) => void;
	onCommit: () => void;
	onCancel: () => void;
	abandonedRef: { current: boolean };
}) {
	return (
		<input
			contentEditable={false}
			data-word-inserter="true"
			value={value}
			// Same reason as the word editor: the field exists because the user just typed.
			autoFocus
			aria-label={label}
			onChange={(event) => onChange(event.target.value)}
			onBlur={() => {
				if (abandonedRef.current) {
					abandonedRef.current = false;
					return;
				}
				onCommit();
			}}
			onKeyDown={(event) => {
				event.stopPropagation();
				if (event.key === "Enter") {
					event.preventDefault();
					onCommit();
				} else if (event.key === "Escape") {
					event.preventDefault();
					onCancel();
				}
			}}
			onBeforeInput={(event) => event.stopPropagation()}
			onPaste={(event) => event.stopPropagation()}
			onPointerUp={(event) => event.stopPropagation()}
			style={{
				display: "inline",
				width: `${Math.max(value.length, 3) + 2}ch`,
				margin: "0 3px 2px 0",
				padding: "0 5px",
				border: "1px solid var(--warn)",
				borderRadius: 999,
				background: "var(--warn-soft)",
				color: "var(--fg)",
				font: "inherit",
				outline: "none",
			}}
		/>
	);
}

// ─── Caret / selection helpers ────────────────────────────────────
// Ponytail port of axcut's findCollapsedDeletionWordId. The non-collapsed
// path uses findWordId directly (a range selection's endpoints already
// identify the boundary words — no boundary heuristic needed).
//
// Every id here is a `ClipWord.id` (clip-scoped) read straight off `data-word-id`, and
// every lookup is confined to ONE block's `editor` element — so these stay correct
// whatever the ids look like. They must never parse an id: the `clipId:wordId` shape is
// `clipWordId`'s business alone.

function findWordId(node: Node | null): string | null {
	const element = node instanceof Element ? node : node?.parentElement;
	return element?.closest<HTMLElement>("[data-word-id]")?.dataset.wordId ?? null;
}

function findCollapsedDeletionWordId(
	editor: HTMLElement,
	node: Node | null,
	offset: number,
	direction: "backward" | "forward",
	words: ClipWord[],
): string | null {
	// read the kept/skip state from the words array, not the
	// DOM's data-skip-id. The DOM may be lagging a render behind (its
	// skip id is only set on the next React commit), so a DOM check would
	// re-trim an already-trimmed word. The words array is the React state
	// captured at the call site — always current.
	const skippedIds = new Set(words.filter((w) => !w.kept).map((w) => w.id));

	const direct = closestWordElement(node);
	if (direct) {
		const textLength = node?.textContent?.length ?? 0;
		if (node?.nodeType === Node.TEXT_NODE) {
			if (direction === "backward" && offset <= 0) {
				// clicking at the start of a word normally deletes
				// the previous word, but when the previous word is already
				// trimmed, that would be a no-op. Fall back to the current
				// word so Backspace always does something.
				const prev = adjacentWordId(editor, direct, "backward");
				if (prev && !skippedIds.has(prev)) {
					return prev;
				}
				return direct.dataset.wordId ?? null;
			}
			if (direction === "forward" && offset >= textLength) {
				const next = adjacentWordId(editor, direct, "forward");
				if (next && !skippedIds.has(next)) {
					return next;
				}
				return direct.dataset.wordId ?? null;
			}
		}
		return direct.dataset.wordId ?? null;
	}
	if (!node) return null;
	const wordNodes = Array.from(editor.querySelectorAll<HTMLElement>("[data-word-id]"));
	if (wordNodes.length === 0) return null;
	const boundaryNode = node instanceof Element ? node : node.parentElement;
	if (!boundaryNode) return null;
	const childNodes = Array.from(boundaryNode.childNodes);

	// The caret sits BETWEEN words — which is where `restoreCaretBeforeWord` parks it after
	// every cut (`setStartBefore` collapses to (editor, index-of-word)), so this is the
	// state the user is in while holding Backspace. Walk outward in the direction of travel
	// and take the first word that is STILL KEPT.
	//
	// Skipping the already-trimmed ones is the whole point: a struck-through word has
	// nothing left to remove, so resolving to it made `skipWordRange` drop it as not-kept
	// and the keystroke did nothing at all. The user had to click somewhere else to carry
	// on cutting — right after a cut, since the caret is parked before the word that was
	// just removed. A previous guard here tried to special-case that by returning the
	// already-trimmed word it had just rejected, which is the no-op it meant to avoid (and
	// was byte-for-byte what the walk below already returned, so it never changed anything).
	const isKept = (wordId: string | null): wordId is string => !!wordId && !skippedIds.has(wordId);
	const candidates =
		direction === "backward" ? childNodes.slice(0, offset).reverse() : childNodes.slice(offset);
	for (const candidate of candidates) {
		const wordId = findWordId(candidate) ?? findDescendantWordId(candidate);
		if (isKept(wordId)) return wordId;
	}
	// Fallback for a caret in some wrapper node whose children aren't the word spans: locate
	// it by document order instead. Same rule — nearest kept word in the direction of travel.
	const range = globalThis.document.createRange();
	range.setStart(editor, 0);
	range.setEnd(node, clampRangeOffset(node, offset));
	const before: HTMLElement[] = [];
	const after: HTMLElement[] = [];
	for (const wordNode of wordNodes) {
		(range.comparePoint(wordNode, 0) <= 0 ? before : after).push(wordNode);
	}
	const pool = direction === "backward" ? [...before].reverse() : after;
	return pool.find((wordNode) => isKept(wordNode.dataset.wordId ?? null))?.dataset.wordId ?? null;
}

/**
 * Where a typed character goes: beside the word the caret was resting on, never inside it.
 *
 * A caret in the middle of a word anchors AFTER that word rather than splitting it in two —
 * a split would need two words where the transcript has one, and neither half would own the
 * audio any more. At the very start of the block there is nothing to sit after, so the
 * anchor is the first word and the new one lands before it.
 */
function findInsertionAnchor(
	editor: HTMLElement,
	node: Node | null,
	offset: number,
): { clipWordId: string; side: InsertSide } | null {
	const wordNodes = Array.from(editor.querySelectorAll<HTMLElement>("[data-word-id]"));
	if (wordNodes.length === 0 || !node) return null;

	const direct = closestWordElement(node);
	if (direct?.dataset.wordId) {
		const atStart = node.nodeType === Node.TEXT_NODE && offset <= 0;
		return { clipWordId: direct.dataset.wordId, side: atStart ? "before" : "after" };
	}

	// The caret is between the block's own children, and `offset` is a child index — the
	// same shape `findCollapsedDeletionWordId` reads when it resolves a cut. Walk back for
	// the word to sit after; if there is none, the caret is at the head of the stream and
	// the new word goes before the first word ahead of it.
	const childNodes = Array.from(node.childNodes);
	for (const candidate of childNodes.slice(0, clampRangeOffset(node, offset)).reverse()) {
		const wordId = findWordId(candidate) ?? findDescendantWordId(candidate);
		if (wordId) return { clipWordId: wordId, side: "after" };
	}
	for (const candidate of childNodes.slice(clampRangeOffset(node, offset))) {
		const wordId = findWordId(candidate) ?? findDescendantWordId(candidate);
		if (wordId) return { clipWordId: wordId, side: "before" };
	}
	const first = wordNodes[0];
	return first?.dataset.wordId ? { clipWordId: first.dataset.wordId, side: "before" } : null;
}

/**
 * Pull the DOM's answer back onto a word the TRANSCRIPT has.
 *
 * `[silence]` pills carry a `data-word-id` like everything else in the stream, but they are
 * pseudo-words `withSilenceGaps` invents per clip — there is nothing in `transcript.words`
 * for a new word to be inserted next to. So the anchor walks off a silence to the nearest
 * real word in the direction the caret was already facing, and only crosses to the other
 * side when that direction runs out of stream.
 */
function resolveInsertionAnchor(
	words: ClipWord[],
	clipWordId: string,
	side: InsertSide,
): { clipWordId: string; side: InsertSide } | null {
	const from = words.findIndex((w) => w.id === clipWordId);
	if (from < 0) return null;
	const real = (index: number) =>
		index >= 0 && index < words.length && !isSilenceWord(words[index].word);
	if (side === "after") {
		for (let i = from; i >= 0; i--) if (real(i)) return { clipWordId: words[i].id, side: "after" };
		for (let i = 0; i < words.length; i++) {
			if (real(i)) return { clipWordId: words[i].id, side: "before" };
		}
		return null;
	}
	for (let i = from; i < words.length; i++) {
		if (real(i)) return { clipWordId: words[i].id, side: "before" };
	}
	for (let i = words.length - 1; i >= 0; i--) {
		if (real(i)) return { clipWordId: words[i].id, side: "after" };
	}
	return null;
}

function findDescendantWordId(node: Node): string | null {
	if (node instanceof HTMLElement && node.dataset.wordId) {
		return node.dataset.wordId;
	}
	return node instanceof Element
		? (node.querySelector<HTMLElement>("[data-word-id]")?.dataset.wordId ?? null)
		: null;
}

function closestWordElement(node: Node | null): HTMLElement | null {
	const element = node instanceof Element ? node : node?.parentElement;
	return element?.closest<HTMLElement>("[data-word-id]") ?? null;
}

function adjacentWordId(
	editor: HTMLElement,
	wordElement: HTMLElement,
	direction: "backward" | "forward",
): string | null {
	const wordNodes = Array.from(editor.querySelectorAll<HTMLElement>("[data-word-id]"));
	const index = wordNodes.indexOf(wordElement);
	if (index < 0) return null;
	return wordNodes[index + (direction === "backward" ? -1 : 1)]?.dataset.wordId ?? null;
}

function clampRangeOffset(node: Node, offset: number): number {
	if (node.nodeType === Node.TEXT_NODE) {
		return Math.max(0, Math.min(offset, node.textContent?.length ?? 0));
	}
	return Math.max(0, Math.min(offset, node.childNodes.length));
}

function restoreCaretBeforeWord(editor: HTMLElement | null, wordId: string): void {
	const wordElement = editor?.querySelector<HTMLElement>(`[data-word-id="${wordId}"]`);
	if (!editor || !wordElement) return;
	editor.focus();
	const range = globalThis.document.createRange();
	range.setStartBefore(wordElement);
	range.collapse(true);
	const selection = globalThis.getSelection();
	selection?.removeAllRanges();
	selection?.addRange(range);
}

// Re-export AxcutWord type so the helpers above can be typed without
// pulling the schema into the helpers block.
export type { AxcutWord };

/**
 * The catalog key for a count, by CLDR plural category.
 *
 * `translate` interpolates and nothing else, so each form is its own key. Selecting by
 * category rather than by `count === 1` is what makes French say "0 clip" — and, more to the
 * point, what lets a locale carry more than two forms at all: Russian needs "клипа" for 2–4
 * and "клипов" for 5+, so mapping everything that is not `one` onto a single plural produced
 * "2 клипов", which is simply wrong rather than merely coarse.
 *
 * Falls back to `fitClipMany` for any category a locale has not authored, so adding a form is
 * a catalog change and never a code change. Arabic still needs its `two`, `few` and `many`
 * forms — it has six categories and I could not verify the grammar, so it is deliberately
 * left on the fallback rather than filled in with a guess.
 */
function pluralKey(locale: string, count: number): string {
	const category = new Intl.PluralRules(locale).select(count);
	return category === "one"
		? "effects.fitClipOne"
		: `effects.fitClip${category === "few" ? "Few" : "Many"}`;
}

// ─── Video Effects ─────────────────────────────────────────────────

const RECORDING_FRAME_LABEL_KEYS: Record<RecordingFrame, string> = {
	none: "effects.windowNone",
	window: "effects.frameWindow",
	laptop: "effects.frameLaptop",
	phone: "effects.framePhone",
	// "Screen" is what a user calls a desktop monitor; `monitor` is what the object is.
	monitor: "effects.frameScreen",
};

// "None" is dashed like the camera's "no background": the outline of something not drawn.
const RECORDING_FRAME_ICONS: Record<RecordingFrame, LucideIcon> = {
	none: SquareDashed,
	window: AppWindow,
	laptop: Laptop,
	phone: Smartphone,
	monitor: Monitor,
};

const FRAME_THEME_LABEL_KEYS: Record<FrameTheme, string> = {
	light: "effects.frameThemeLight",
	dark: "effects.frameThemeDark",
};

/**
 * One pane for everything that shapes the composition.
 *
 * Background and Effects used to be two facets, and four of Effects' five controls were
 * background controls in disguise: the blur blurs the background, the shadow falls ON the
 * background, and roundness and padding exist only to let it show through. So a user who
 * wanted no background at all opened "Background", found nothing but wallpapers, and filed
 * #84. The split had no seam to sit on — it just hid the answer in the tab that doesn't say
 * "background".
 *
 * Merged, the sections read as what they are: pick a background, decide how the recording
 * sits on it, then the one control that is about neither.
 */
export function VideoEffectsPane() {
	const ts = useScopedT("settings");
	const { settings, set, setLive, commit, hasDocument } = useEditorSettings();
	const document = useProjectStore((s) => s.document);

	// The footage's own shapes for the Original row, the one most clips are in first.
	const nativeFormats = useMemo(() => (document ? collectNativeFormats(document) : []), [document]);
	// What Auto resolves to right now, shown on its row: the one entry whose shape moves with
	// the project (padding, camera layout, crop) has to say where it currently stands.
	const autoDims = useMemo(() => (document ? pickOutputDims(document, "auto") : null), [document]);
	// Auto only frames a timeline of one composition. Mixed clips leave the choice to the user,
	// so the row is not offered at all; it only stays listed, dead and saying why, while it is
	// still the project's format, or the button would name an entry the menu does not have.
	const autoAvailable = useMemo(
		() => (document ? isAutoFormatAvailable(document) : true),
		[document],
	);
	// What Auto stands at, or why it cannot: shown beside the label while Auto is the format.
	const autoState = !autoAvailable
		? ts("effects.formatAutoMixed")
		: autoDims
			? `${autoDims.width}×${autoDims.height}`
			: null;
	const autoStateId = useId();
	const hasTiltedZoom = (document?.zoomRanges ?? []).some((z) => z.rotationPreset != null);
	const fillAvailability = useMemo(
		() => (document ? formatFillAvailability(document) : "none"),
		[document],
	);
	const fillActive = settings.formatFollowCursor === true && fillAvailability === "available";
	// Filling is the default for a format picked from now on; a project that already had one
	// keeps showing its recording whole until the user says otherwise.
	const fillDefault = settings.formatFollowCursor === null ? { formatFollowCursor: true } : {};
	// The padding a drag started from, held until its release: the Roundness row follows it and
	// not the live value. Added or dropped mid-drag, the row reflowed the pane under the pointer
	// dragging the slider: a clamped scroll on the way to 0, a scrollbar appearing on the way
	// out of it.
	const [scrubStartPadding, setScrubStartPadding] = useState<number | null>(null);
	const { locale } = useI18n();
	const clipCountLabel = (count: number) => ts(pluralKey(locale, count), { count });

	// Le rayon natif = rayon de base de la fixture (~24px @1920) × cette échelle. Diviser la
	// valeur px de l'UI par ce même rayon de base fait que le coin natif ≈ les px affichés
	// (au lieu de plafonner à ~24px comme avec /64).
	const NATIVE_SCREEN_BASE_RADIUS_PX = 24;
	// Sous un cadre, Roundness se lit en % de la course propre au cadre (cf. le slider).
	const framed = settings.frame !== "none";
	const roundnessScale = framed ? 100 / ROUNDNESS_SLIDER_MAX_PX : 1;
	// La synchro initiale de ces params vit dans NativeCompositorOverlay
	// (`pushAllNativeParams`) : l'inspecteur n'affiche qu'un panneau a la fois, donc
	// un effet de montage ici ne poussait rien tant que ce panneau precis n'avait pas
	// ete ouvert. Les handlers par controle ci-dessous poussent toujours leurs diffs.

	return (
		<Pane
			title={ts("effects.title")}
			icon={<Sliders size={16} />}
			// Two complete sentences, one per merged half, rather than a third string to
			// translate 13 times — both already exist in every locale and neither is a
			// fragment of the other, so joining them survives translation and RTL alike.
			helpText={`${ts("background.help")} ${ts("effects.help")}`}
		>
			<BackgroundSection />
			{/* #84, "how do I turn the background off", has no button of its own: Padding at 0
			    under Auto or an Original format frames the recording alone, and without a frame
			    the corners go square with it (see `roundnessFrac`). A "Fit" action did the same
			    in one click, but it rewrote four settings while naming none, and its menu
			    repeated the Original row. */}
			<div className={styles.sectionLabel}>{ts("effects.frame")}</div>
			{/* The output shape moved here from the timeline toolbar. It is the one setting the
			    other three depend on — padding, roundness and shadow only mean anything against
			    a known frame — and among Trim / Speed / Zoom / transport it read as a playback
			    control rather than as the shape of what gets exported. Its old placement was
			    incidental: it arrived inside 1f25410b, a commit about per-clip crop export and
			    a HUD redesign, and no decision record ever argued for it. */}
			<div className={`${styles.field} ${styles.fieldStack}`}>
				<span className={styles.fieldLabel}>
					{ts("effects.format")}
					{/* Auto is the one entry whose shape moves with the project (padding, camera
					    layout, crop), so while it is the format the label says where it stands. The
					    legacy `"native"` value presses no button: it only survives until the clip
					    dimensions are known, and until then there is no Original row either. */}
					{settings.aspectRatio === "auto" && autoState ? (
						<span id={autoStateId} className={styles.sectionLabelValue}>
							{autoState}
						</span>
					) : null}
				</span>
				<ChoiceRow<AspectRatio>
					label={ts("effects.format")}
					columns={4}
					options={[
						// Auto leads: it is the one entry that is a rule rather than a shape.
						...(autoAvailable || settings.aspectRatio === "auto"
							? [
									{
										value: "auto" as const,
										label: ts("effects.formatAuto"),
										disabled: !autoAvailable,
										title: autoState ? `${ts("effects.formatAuto")} · ${autoState}` : undefined,
									},
								]
							: []),
						...ASPECT_RATIO_PRESETS.map((ratio) => ({ value: ratio, label: ratio })),
					]}
					value={settings.aspectRatio}
					disabled={!hasDocument}
					describedBy={settings.aspectRatio === "auto" && !autoAvailable ? autoStateId : undefined}
					onChange={(aspectRatio) =>
						void set(aspectRatio === "auto" ? { aspectRatio } : { aspectRatio, ...fillDefault })
					}
				/>
				{/* The timeline's own shapes. Token first, then the pixel size: here a button names
				    an output FORMAT, so the ratio is the identity. */}
				{nativeFormats.length > 0 ? (
					<>
						<span className={styles.fieldLabel}>{ts("effects.formatOriginal")}</span>
						<ChoiceRow<AspectRatio>
							label={ts("effects.formatOriginal")}
							columns={Math.min(nativeFormats.length, 2)}
							options={nativeFormats.map((format) => {
								const label = `${format.token} · ${format.width}×${format.height}`;
								return {
									value: format.token,
									label,
									title:
										nativeFormats.length > 1
											? `${label} · ${clipCountLabel(format.clipCount)}`
											: undefined,
								};
							})}
							value={settings.aspectRatio}
							disabled={!hasDocument}
							onChange={(aspectRatio) => void set({ aspectRatio, ...fillDefault })}
						/>
					</>
				) : null}
			</div>
			{/* How a recording of another shape sits in a fixed format: whole, or filling it with a
			    window that follows the cursor. Only listed when the two shapes differ and the timeline
			    has a single rule it could follow. */}
			{fillAvailability === "available" ? (
				<div className={`${styles.field} ${styles.fieldStack}`}>
					<span className={styles.fieldLabel}>{ts("effects.formatFill")}</span>
					<ChoiceRow<"fit" | "follow">
						label={ts("effects.formatFill")}
						options={[
							{ value: "fit", label: ts("effects.formatFillFit") },
							{ value: "follow", label: ts("effects.formatFillFollow") },
						]}
						value={fillActive ? "follow" : "fit"}
						disabled={!hasDocument}
						onChange={(v) => void set({ formatFollowCursor: v === "follow" })}
					/>
				</div>
			) : null}
			{/* The frame drawn around the recording, and its theme. Rows of buttons like Format
			    above them, and for the same reason: each picks one project-wide look among a few.
			    With a frame on, Roundness rounds the footage within that frame's own range, the
			    body following concentric, and Shadow falls under the frame — both still move what
			    they name. */}
			<div className={`${styles.field} ${styles.fieldStack}`}>
				{/* The tiles only draw their frame, so the label names the current one. */}
				<span className={styles.fieldLabel}>
					{ts("effects.frameStyle")}
					<span className={styles.sectionLabelValue}>
						{ts(RECORDING_FRAME_LABEL_KEYS[settings.frame])}
					</span>
				</span>
				<ChoiceRow<RecordingFrame>
					label={ts("effects.frameStyle")}
					tiles
					options={RECORDING_FRAMES.map((frame) => {
						const Icon = RECORDING_FRAME_ICONS[frame];
						return {
							value: frame,
							label: ts(RECORDING_FRAME_LABEL_KEYS[frame]),
							icon: <Icon size={20} aria-hidden="true" />,
						};
					})}
					value={settings.frame}
					disabled={!hasDocument}
					onChange={(frame) => void set({ frame })}
				/>
			</div>
			{/* The theme rides WITH the frame: it only exists once there is a body to colour, so it
			    appears next to the frame it recolours rather than sitting there inert. */}
			{settings.frame !== "none" ? (
				<div className={`${styles.field} ${styles.fieldStack}`}>
					<span className={styles.fieldLabel}>{ts("effects.frameTheme")}</span>
					<ChoiceRow<FrameTheme>
						label={ts("effects.frameTheme")}
						options={FRAME_THEMES.map((frameTheme) => ({
							value: frameTheme,
							label: ts(FRAME_THEME_LABEL_KEYS[frameTheme]),
						}))}
						value={settings.frameTheme}
						disabled={!hasDocument}
						onChange={(frameTheme) => void set({ frameTheme })}
					/>
				</div>
			) : null}
			{namedLevelRow(
				ts("effects.shadow"),
				SHADOW_LEVELS.map((level) => ({ value: level.value, label: ts(level.labelKey) })),
				settings.shadowIntensity,
				!hasDocument,
				(shadowIntensity) => {
					void set({ shadowIntensity });
					if (isNativeCompositorActive()) setNativeParam("shadow", shadowIntensity);
				},
			)}
			<div className={styles.sliderGrid}>
				<SliderCell
					label={ts("effects.padding")}
					value={settings.padding}
					min={0}
					max={100}
					defaultValue={DEFAULT_EDITOR_SETTINGS.padding}
					suffix="%"
					disabled={!hasDocument}
					onChange={(v) => {
						setScrubStartPadding((start) => start ?? settings.padding);
						// Roundness is left as stored: at 0 the scene squares the corners, and the
						// value is back when the padding is (`buildSceneDescription`).
						setLive({ padding: v });
						if (isNativeCompositorActive()) {
							setNativeParam("padding", v / 100);
						}
					}}
					onCommit={() => {
						setScrubStartPadding(null);
						void commit();
					}}
				/>
				{/* At 0% padding the corners only go square without a frame (`roundnessFrac`): under
				    one, the frame meets the edges and the footage keeps the corners this sets. */}
				{(scrubStartPadding ?? settings.padding) > 0 || framed ? (
					<>
						{/* Under a frame the slider spans 0 → the most that frame wears well (the native
				    `frame_roundness_cap`), so its travel reads as a share of that range, not as
				    pixels it no longer draws. The stored value stays in pixels either way. */}
						<SliderCell
							label={ts("effects.roundness")}
							hint={framed ? ts("effects.roundnessFrameHelp") : undefined}
							value={settings.borderRadius * roundnessScale}
							min={0}
							max={ROUNDNESS_SLIDER_MAX_PX * roundnessScale}
							defaultValue={DEFAULT_EDITOR_SETTINGS.borderRadius * roundnessScale}
							step={framed ? 1 : 0.5}
							suffix={framed ? "%" : "px"}
							disabled={!hasDocument}
							onChange={(v) => {
								const px = v / roundnessScale;
								setLive({ borderRadius: px });
								if (isNativeCompositorActive()) {
									setNativeParam("roundness", px / NATIVE_SCREEN_BASE_RADIUS_PX);
								}
							}}
							onCommit={() => void commit()}
						/>
					</>
				) : null}
			</div>
			{/* Alone in its section, and correctly so: this blurs the RECORDING as it moves
			    (zooms, layout changes) — see `effects.motion_blur` driving the tap count in
			    frame_geometry.rs. It is the one control here that never touches the
			    background, so it does not belong under "Frame" either. */}
			<div className={styles.sectionLabel}>{ts("effects.motion")}</div>
			<div className={styles.sliderGrid}>
				<SliderCell
					label={ts("effects.motionBlur")}
					value={settings.motionBlurAmount * 100}
					min={0}
					max={100}
					defaultValue={DEFAULT_EDITOR_SETTINGS.motionBlurAmount * 100}
					suffix="%"
					disabled={!hasDocument}
					onChange={(v) => {
						setLive({ motionBlurAmount: v / 100 });
						if (isNativeCompositorActive()) {
							setNativeParam("motionBlur", v / 100);
						}
					}}
					onCommit={() => void commit()}
				/>
			</div>
			{/* Next to motion blur because it is the other blur of the RECORDING. It only ever
			    acts on a 3D-tilted zoom, so with none in the project it is not offered. */}
			{hasTiltedZoom ? (
				<div className={styles.paneRow}>
					<span className={styles.label}>{ts("effects.depthOfField")}</span>
					<Toggle
						checked={settings.depthOfField}
						ariaLabel={ts("effects.depthOfField")}
						tooltip={ts("effects.depthOfFieldTip")}
						disabled={!hasDocument}
						onChange={(v) => void set({ depthOfField: v })}
					/>
				</div>
			) : null}
		</Pane>
	);
}

// ─── Layout (webcam)──────────────────────────────────────────────

// Webcam size (% of frame width) that maps to the native compositor's default PiP webcam
// (fixture a_side = 320px @ 1920 ≈ 16.7%). `webcamSizePreset / this` = the native size scale
// (1 = fixture default), so the slider reads as a direct multiplier on the shipped webcam.
const NATIVE_WEBCAM_BASE_PCT = 16.7;

// The camera's two proportions. Its rounding is the slider under them, and each icon draws it.
const CAMERA_SHAPES = [
	{ value: "square", labelKey: "layout.shapes.square", x: 4, y: 4, w: 16, h: 16 },
	{ value: "rectangle", labelKey: "layout.shapes.original", x: 3, y: 6, w: 18, h: 12 },
] as const satisfies ReadonlyArray<{ value: WebcamMask } & Record<string, unknown>>;

const ANCHOR_KEYS: Record<WebcamAnchor, string> = {
	"top-left": "layout.anchors.topLeft",
	top: "layout.anchors.top",
	"top-right": "layout.anchors.topRight",
	left: "layout.anchors.left",
	right: "layout.anchors.right",
	"bottom-left": "layout.anchors.bottomLeft",
	bottom: "layout.anchors.bottom",
	"bottom-right": "layout.anchors.bottomRight",
};

/** The frame, with the camera where this anchor puts it (viewBox 0 0 32 22, as the presets). */
function anchorIcon(anchor: WebcamAnchor) {
	const [fx, fy] = webcamAnchorFractions(anchor);
	return (
		<svg
			viewBox="0 0 32 22"
			width={32}
			height={22}
			fill="none"
			stroke="currentColor"
			strokeWidth="1.75"
			aria-hidden="true"
		>
			<rect x="1.5" y="1.5" width="29" height="19" rx="3" />
			<rect
				x={4 + fx * 16}
				y={4 + fy * 8}
				width="8"
				height="6"
				rx="1.5"
				fill="currentColor"
				stroke="none"
			/>
		</svg>
	);
}

// The camera-background control used to be gated on the platform: the mask is produced by the
// native compositor, and Linux carried the shader branch with nothing feeding it, so `fx.z`
// never left 0 there and the setting would have changed nothing. The Linux back-end now
// captures the frame and uploads the mask like the other two, so the gate had become a lie
// and is gone — all three platforms segment.
const CAMERA_BACKGROUND_MODES: Array<{
	value: "none" | "transparent" | "blur" | "custom";
	labelKey: string;
	icon: ReactNode;
}> = [
	{
		value: "none",
		labelKey: "layout.bgModes.none",
		icon: <rect x="3" y="3" width="18" height="18" rx="2" strokeDasharray="3 3" />,
	},
	{
		value: "transparent",
		labelKey: "layout.bgModes.transparent",
		icon: (
			<>
				<circle cx="12" cy="8" r="4" />
				<path d="M6 20v-2a6 6 0 0 1 12 0v2" />
			</>
		),
	},
	{
		value: "blur",
		labelKey: "layout.bgModes.blur",
		icon: (
			<>
				<circle cx="12" cy="12" r="9" strokeDasharray="2 2" />
				<circle cx="12" cy="12" r="4" />
			</>
		),
	},
	{
		value: "custom",
		labelKey: "layout.bgModes.custom",
		icon: (
			<>
				<rect x="3" y="3" width="18" height="18" rx="2" />
				<circle cx="8.5" cy="8.5" r="1.5" />
				<path d="m21 15-5-5L5 21" />
			</>
		),
	},
];

export function LayoutPane() {
	const canSegmentCamera = useCanSegmentCamera();
	const ts = useScopedT("settings");
	const tt = useScopedT("timeline");
	const { settings, set, setLive, commit, hasDocument } = useEditorSettings();
	const { pick: handlePickWebcamWallpaper, input: webcamWallpaperInput } = useWallpaperFileInput(
		(dataUrl) => set({ webcamWallpaper: dataUrl }),
	);
	const document = useProjectStore((s) => s.document);
	const currentTime = useProjectStore((s) => s.currentTimeSec);
	const saveDocument = useProjectStore((s) => s.saveDocument);
	const runs = useMemo(() => (document ? layoutRuns(document) : []), [document]);
	const hasLayoutChanges =
		Boolean(document?.layoutRegions?.length) ||
		runs.length > 1 ||
		Boolean(runs[0]?.member.legacyCamera);
	const lastPassage = runs.at(-1);
	const passage =
		runs.find((r) => currentTime >= r.start && currentTime < r.end) ??
		(lastPassage && currentTime >= lastPassage.end ? lastPassage : undefined);
	// A project can hold clips with no camera attached at all (plain imports or a
	// recording made without a webcam). Keep the saved camera preference for later, but
	// make the disabled control describe whether this project has any camera at all.
	//
	// The preset is global while the camera is per clip, so a MIXED project shows the
	// saved preset here while the playhead may sit over a camera-less clip — the
	// preview and the scene answer `hasCamera` per clip, this panel answers it for the
	// project. Deliberately `hasAnyClipWithCamera` (is a camera attached?) and not
	// `assetCameraSource` (attached AND visible): a hidden camera keeps its saved preset
	// on display, because this panel is the surface you would use to un-hide it.
	//
	// Memoised because the pane subscribes to the whole document, and `setLive` during a
	// slider drag replaces it every frame — this scan is O(clips x assets).
	const hasAnyCamera = useMemo(
		() => (document ? hasAnyClipWithCamera(document.assets, document.timeline.clips) : false),
		[document],
	);
	const effectiveLayoutPreset = resolveWebcamLayoutPreset(
		hasLayoutChanges && passage ? passage.member.preset : settings.webcamLayoutPreset,
		hasAnyCamera,
	);
	const passageHasCamera =
		!hasLayoutChanges || !passage
			? hasAnyCamera
			: Boolean(
					document?.timeline.clips.some(
						(clip) =>
							clip.timelineEndSec > passage.start &&
							clip.timelineStartSec < passage.end &&
							document.assets.some(
								(asset) =>
									asset.id === clip.assetId &&
									asset.cameraTrack?.visible &&
									asset.cameraTrack.sourcePath,
							),
					),
				);

	// Synchro initiale : cf. NativeCompositorOverlay (`pushAllNativeParams`).
	// the mask shape picker only makes sense for Picture-in-Picture.
	// Dual-frame (side-by-side) and vertical-stack (top/bottom) weld the camera
	// to the screen as one block — the mask is rectangular and sized off the
	// screen capture — so we hide those controls when the preset isn't PiP.
	const isPip = effectiveLayoutPreset === "picture-in-picture";
	// Same reason for "Shrink on zoom": shrinking the camera mid-zoom would tear a
	// hole in the block, so the block layouts force it off (see
	// `supportsWebcamReactiveZoom`) and the toggle is dropped rather than shown
	// as a control that does nothing.
	const supportsReactiveZoom = supportsWebcamReactiveZoom(effectiveLayoutPreset);
	const layoutControlsDisabled = !hasDocument || !hasAnyCamera;
	// The controls go dead and the preset reads "No Webcam", but the saved preference is
	// still on disk. Say so, otherwise the only signal the user gets is their setting
	// apparently having been thrown away.
	const helpText = hasDocument && !hasAnyCamera ? ts("layout.helpNoWebcam") : ts("layout.help");
	// The first camera on the timeline, as a URL the thumbnail can load. `assetCameraSource`
	// rather than the raw track, for the same reason every other camera consumer uses it.
	const cameraSrc = useMemo(() => {
		if (!document) return null;
		for (const clip of document.timeline.clips) {
			const { path } = assetCameraSource(document.assets.find((a) => a.id === clip.assetId));
			if (path) return /^(https?|blob|data):/.test(path) ? path : toFileUrl(path);
		}
		return null;
	}, [document]);
	const webcamCrop = settings.webcamCropRegion;
	// Read straight off the pan, not back out of the rect. The rect cannot answer at 100%
	// zoom — it is the whole frame, so its offset is 0 whatever the user chose — and it gave
	// a drifting answer on the way there, because the offset gets squeezed toward the near
	// edge as the window grows while the picture itself does not move.
	const cropPan = settings.webcamCropPan;
	/** Rect from zoom and pan. `pan * (1 - size)` cannot leave the frame, so nothing clamps. */
	const cropRegionFor = (size: number, pan: { x: number; y: number }) => ({
		x: pan.x * (1 - size),
		y: pan.y * (1 - size),
		width: size,
		height: size,
	});
	const setCropFrame = (size: number, pan: { x: number; y: number }) => {
		// One patch for both, so a half-written pair can never reach disk.
		setLive({ webcamCropPan: pan, webcamCropRegion: cropRegionFor(size, pan) });
	};
	return (
		<Pane title={ts("layout.title")} icon={<Camera size={16} />} helpText={helpText}>
			<div className={styles.sectionLabel}>
				{ts("layout.preset")}
				<span className={styles.sectionLabelValue}>{tt(`layouts.${effectiveLayoutPreset}`)}</span>
			</div>
			<div className={styles.label} style={{ marginBottom: 8 }}>
				{!hasLayoutChanges
					? tt("layouts.wholeVideo")
					: passage &&
						tt("layouts.fromUntil", {
							start: formatSec(passage.start),
							end: formatSec(passage.end),
						})}
			</div>
			<LayoutPicker
				iconOnly
				label={ts("layout.preset")}
				value={effectiveLayoutPreset}
				hasCamera={passageHasCamera}
				disabled={!hasDocument || (hasLayoutChanges && !passage)}
				onSelect={(preset) => {
					if (!document) return;
					if (hasLayoutChanges) {
						if (!passage) return;
						void saveDocument(setLayoutPreset(document, passage.ids[0], preset), { history: true });
					} else void set({ webcamLayoutPreset: preset });
				}}
			/>
			{hasLayoutChanges && !passageHasCamera ? (
				<p className={styles.label}>{tt("layouts.noCamera")}</p>
			) : null}
			<div className={styles.sectionLabel} style={{ marginTop: 16 }}>
				{tt("layouts.sharedSettings")}
			</div>
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("layout.mirrorWebcam")}</span>
				<Toggle
					checked={settings.webcamMirrored}
					disabled={layoutControlsDisabled}
					onChange={(v) => {
						void set({ webcamMirrored: v });
						if (isNativeCompositorActive()) {
							setNativeParam("webcamMirror", v);
						}
					}}
				/>
			</div>
			{supportsReactiveZoom ? (
				<div className={styles.paneRow}>
					<span className={styles.label}>{ts("layout.reactiveWebcam")}</span>
					<Toggle
						checked={settings.webcamReactiveZoom}
						ariaLabel={ts("layout.reactiveWebcam")}
						tooltip={ts("layout.reactiveWebcamTip")}
						disabled={layoutControlsDisabled}
						onChange={(v) => void set({ webcamReactiveZoom: v })}
					/>
				</div>
			) : null}
			{isPip ? (
				<>
					{/* A cutout camera has no bubble, so no shadow to tune. */}
					{settings.webcamBackgroundMode !== "transparent"
						? namedLevelRow(
								ts("effects.shadow"),
								SHADOW_LEVELS.map((level) => ({ value: level.value, label: ts(level.labelKey) })),
								settings.webcamShadowIntensity,
								layoutControlsDisabled,
								(webcamShadowIntensity) => void set({ webcamShadowIntensity }),
							)
						: null}
					<div className={styles.sectionLabel}>{ts("layout.webcamShape")}</div>
					<div style={{ padding: "0 var(--sp-4) 12px" }}>
						<ChoiceRow<WebcamMask>
							label={ts("layout.webcamShape")}
							display="both"
							tiles
							options={CAMERA_SHAPES.map((shape) => ({
								value: shape.value,
								label: ts(shape.labelKey),
								icon: (
									<svg
										viewBox="0 0 24 24"
										width={22}
										height={22}
										fill="none"
										stroke="currentColor"
										strokeWidth="2"
										aria-hidden="true"
									>
										<rect
											x={shape.x}
											y={shape.y}
											width={shape.w}
											height={shape.h}
											rx={(settings.webcamRoundness * Math.min(shape.w, shape.h)) / 2}
										/>
									</svg>
								),
							}))}
							value={settings.webcamMaskShape}
							disabled={layoutControlsDisabled}
							onChange={(shape) => {
								// An untouched roundness follows the shape to its own default; a tuned one stays.
								const untouched =
									settings.webcamRoundness === DEFAULT_WEBCAM_ROUNDNESS[settings.webcamMaskShape];
								void set({
									webcamMaskShape: shape,
									...(untouched ? { webcamRoundness: DEFAULT_WEBCAM_ROUNDNESS[shape] } : {}),
								});
								if (isNativeCompositorActive()) {
									setNativeParam("webcamShape", shape);
								}
							}}
						/>
					</div>
					<div className={styles.sliderGrid}>
						<SliderCell
							full
							label={ts("effects.roundness")}
							value={Math.round(settings.webcamRoundness * 100)}
							min={0}
							max={100}
							defaultValue={Math.round(DEFAULT_WEBCAM_ROUNDNESS[settings.webcamMaskShape] * 100)}
							suffix="%"
							disabled={layoutControlsDisabled}
							onChange={(next) => setLive({ webcamRoundness: next / 100 })}
							onCommit={() => void commit()}
						/>
						<SliderCell
							full
							label={ts("layout.webcamSize")}
							value={settings.webcamSizePreset}
							min={WEBCAM_SIZE_MIN}
							max={WEBCAM_SIZE_MAX}
							defaultValue={DEFAULT_EDITOR_SETTINGS.webcamSizePreset}
							step={1}
							suffix="%"
							disabled={layoutControlsDisabled}
							onChange={(next) => {
								setLive({ webcamSizePreset: next });
								if (isNativeCompositorActive()) {
									setNativeParam("webcamSize", next / NATIVE_WEBCAM_BASE_PCT);
								}
							}}
							onCommit={() => void commit()}
						/>
					</div>
					<div className={styles.sectionLabel}>{ts("layout.webcamPosition")}</div>
					<div style={{ padding: "0 var(--sp-4) 12px" }}>
						<ChoiceRow<WebcamAnchor>
							label={ts("layout.webcamPosition")}
							columns={3}
							options={WEBCAM_ANCHOR_GRID.flat().map((anchor) =>
								anchor === null
									? null
									: { value: anchor, label: ts(ANCHOR_KEYS[anchor]), icon: anchorIcon(anchor) },
							)}
							value={settings.webcamAnchor}
							disabled={layoutControlsDisabled}
							onChange={(anchor) => void set({ webcamAnchor: anchor })}
						/>
					</div>
				</>
			) : null}
			{/* Le seul contrôle de l'éditeur dont l'effet dépend d'un binaire optionnel : sans la
			    bibliothèque ONNX Runtime, le compositeur dessine la webcam telle quelle et le réglage
			    ne fait rien. On demande donc à la machine plutôt que de deviner depuis la plateforme —
			    `process.platform` se trompait dans les deux sens : il cachait le contrôle sur des
			    builds Linux capables de segmenter, et le montrait sur les Macs Intel, pour lesquels
			    l'amont ne publie aucun binaire ONNX. */}
			{canSegmentCamera ? (
				<>
					<div className={styles.sectionLabel}>{ts("layout.webcamBackground")}</div>
					<div
						style={{
							display: "grid",
							gridTemplateColumns: "repeat(4, minmax(0, 1fr))",
							gap: 8,
							padding: "0 var(--sp-4) 12px",
						}}
					>
						{CAMERA_BACKGROUND_MODES.map((mode) => {
							const isActive = settings.webcamBackgroundMode === mode.value;
							return (
								<button
									type="button"
									key={mode.value}
									className={`${styles.cursorCell} ${isActive ? styles.isActive : ""}`}
									style={{
										flexDirection: "column",
										gap: 4,
										padding: "8px 4px",
										display: "flex",
										alignItems: "center",
										minWidth: 0,
									}}
									disabled={layoutControlsDisabled}
									onClick={() => {
										void set({ webcamBackgroundMode: mode.value });
									}}
								>
									<svg
										viewBox="0 0 24 24"
										fill="none"
										stroke="currentColor"
										strokeWidth="2"
										width={22}
										height={22}
									>
										{mode.icon}
									</svg>
									<span style={{ font: "500 12px/1 var(--font-body)" }}>{ts(mode.labelKey)}</span>
								</button>
							);
						})}
					</div>
					{settings.webcamBackgroundMode === "blur" ? (
						<div className={styles.sliderGrid}>
							<SliderCell
								label={ts("layout.webcamBlurIntensity")}
								value={Math.round(settings.webcamBlurIntensity * 100)}
								min={0}
								max={100}
								defaultValue={Math.round(DEFAULT_EDITOR_SETTINGS.webcamBlurIntensity * 100)}
								suffix="%"
								disabled={layoutControlsDisabled}
								onChange={(next) => setLive({ webcamBlurIntensity: next / 100 })}
								onCommit={() => void commit()}
							/>
						</div>
					) : null}
					{settings.webcamBackgroundMode === "custom" ? (
						<div style={{ padding: "0 var(--sp-4) 12px" }}>
							<WallpaperPicker
								value={settings.webcamWallpaper}
								hasDocument={hasDocument && !layoutControlsDisabled}
								onChange={(url) => void set({ webcamWallpaper: url })}
								onLiveChange={(url) => setLive({ webcamWallpaper: url })}
								onCommit={commit}
								updateNativeBackground={false}
								onPickFile={handlePickWebcamWallpaper}
							/>
							{webcamWallpaperInput}
						</div>
					) : null}
				</>
			) : null}
			<div className={styles.sectionLabel}>{ts("layout.webcamFraming")}</div>
			<WebcamFraming
				label={ts("layout.webcamFraming")}
				src={cameraSrc}
				crop={webcamCrop}
				pan={cropPan}
				background={
					canSegmentCamera && settings.webcamBackgroundMode !== "none"
						? {
								mode: settings.webcamBackgroundMode,
								blurIntensity: settings.webcamBlurIntensity,
								wallpaper: settings.webcamWallpaper,
							}
						: null
				}
				disabled={layoutControlsDisabled}
				hint={ts("layout.webcamFramingDrag")}
				onFrameLive={setCropFrame}
				onCommit={() => void commit()}
			/>
		</Pane>
	);
}

/** The tightest the frame gets: a third of the picture, 300% zoom, the old slider's end. */
const MIN_CROP_SIZE = 1 / 3;
const FRAME_CORNERS = ["nw", "ne", "sw", "se"] as const;
type FrameCorner = (typeof FRAME_CORNERS)[number];

/** The thumbnail's frame, cut out once: a subject mask to lay over the video, and a small copy
 *  of the frame for the blur mode to blur. `null` when this machine cannot segment. */
async function cutOutSubject(
	video: HTMLVideoElement,
): Promise<{ mask: string; backdrop: string } | null> {
	const canvas = document.createElement("canvas");
	const ctx = canvas.getContext("2d");
	if (!ctx || video.videoWidth === 0) return null;
	// Blurred, a small copy is as good as the full frame. It keeps the camera's shape.
	canvas.width = SEGMENTATION_WIDTH;
	canvas.height = Math.round((SEGMENTATION_WIDTH * video.videoHeight) / video.videoWidth);
	ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
	const backdrop = canvas.toDataURL("image/jpeg");
	// The model sees the whole frame squeezed to its input size, as the compositor feeds it.
	canvas.width = SEGMENTATION_WIDTH;
	canvas.height = SEGMENTATION_HEIGHT;
	ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
	const pixels = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
	const mask = await segmentCameraFrame(new Uint8Array(pixels.buffer));
	if (!mask) return null;
	// Stretched back over the video by `mask-size: 100% 100%`, as the shader samples it.
	const alpha = ctx.createImageData(canvas.width, canvas.height);
	mask.forEach((value, i) => {
		alpha.data[i * 4 + 3] = value;
	});
	ctx.putImageData(alpha, 0, 0);
	return { mask: canvas.toDataURL(), backdrop };
}

/** Où la webcam cadre, réglé à la main : une vignette de la caméra, le cadre gardé posé dessus.
 *  Le cadre EST le réglage : on le glisse pour choisir ce qu'il montre, on tire un coin pour
 *  zoomer, comme n'importe quel outil de recadrage. Il garde la forme de la caméra, que la
 *  forme choisie plus haut recoupe ensuite ; un coin ne change donc qu'une chose, la taille.
 *
 *  Le déplacement s'exprime en `pan` (0–1 par axe) et non en position du cadre, comme le reste
 *  du panneau (#412) : c'est ce qui garde le cadrage à travers un passage par 100 %. Les
 *  flèches déplacent de 5 %, + et − zooment de 10 %, et chaque pas enregistre ; les gestes
 *  écrivent en direct et enregistrent au relâchement, comme un curseur. */
function WebcamFraming({
	label,
	src,
	crop,
	pan,
	background,
	disabled,
	hint,
	onFrameLive,
	onCommit,
}: {
	label: string;
	src: string | null;
	crop: { x: number; y: number; width: number; height: number };
	pan: { x: number; y: number };
	/** The camera background to show on the thumbnail, `null` for the raw camera. */
	background: {
		mode: Exclude<WebcamBackgroundMode, "none">;
		blurIntensity: number;
		wallpaper: string;
	} | null;
	disabled: boolean;
	hint: string;
	onFrameLive: (size: number, pan: { x: number; y: number }) => void;
	onCommit: () => void;
}) {
	const boxRef = useRef<HTMLDivElement | null>(null);
	const videoRef = useRef<HTMLVideoElement | null>(null);
	// The source whose chosen frame is on screen, the one the cutout is taken from.
	const [seekedSrc, setSeekedSrc] = useState<string | null>(null);
	// Segmented once per source: the mask depends on the picture alone, so changing the mode,
	// the blur or the wallpaper afterwards is plain CSS over it. Nothing runs while the
	// background is "none".
	const [cutout, setCutout] = useState<{ src: string; mask: string; backdrop: string } | null>(
		null,
	);
	const wantsCutout = background !== null;
	useEffect(() => {
		const video = videoRef.current;
		if (!wantsCutout || !video || src === null || seekedSrc !== src) return;
		let current = true;
		cutOutSubject(video)
			.then((result) => {
				if (current && result) setCutout({ src, ...result });
			})
			.catch((err) => console.warn("[webcam-framing] segmentation failed:", err));
		return () => {
			current = false;
		};
	}, [wantsCutout, src, seekedSrc]);
	const shown = background && cutout?.src === src ? cutout : null;
	// The shader's blur radius (`blur_webcam_bg`) as a CSS deviation, at the scale of a typical
	// PiP bubble: the thumbnail cannot know the real one, so this is close, not exact.
	const blurPx = background ? (background.blurIntensity * 22 + 1.5) / 4 : 0;
	const gestureRef = useRef<
		| { kind: "move"; x: number; y: number; pan: { x: number; y: number } }
		| { kind: "resize"; anchor: { x: number; y: number }; corner: FrameCorner }
		| null
	>(null);
	// The camera's own shape, read from ITS metadata: tied to the source it was read from, so
	// another camera starts over at 16:9, and the picture stays hidden until its own shape is
	// known rather than showing a frame in the previous one's.
	const [metadata, setMetadata] = useState<{ src: string; aspect: number } | null>(null);
	const ready = src !== null && metadata?.src === src;
	const aspect = ready ? metadata.aspect : 16 / 9;
	const size = crop.width;
	const movable = !disabled && size < 0.999;
	const clamp01 = (v: number) => Math.min(1, Math.max(0, v));

	/** A frame of `next` size at (x, y), kept inside the picture, written as size and pan. */
	const place = (next: number, x: number, y: number) => {
		const s = Math.min(1, Math.max(MIN_CROP_SIZE, next));
		const free = 1 - s;
		// At 100% there is no room to pan in, and the pan it had is what comes back.
		const nextPan =
			free < 0.001
				? pan
				: {
						x: clamp01(Math.min(free, Math.max(0, x)) / free),
						y: clamp01(Math.min(free, Math.max(0, y)) / free),
					};
		onFrameLive(s, nextPan);
	};
	/** Keyboard zoom keeps the pan, like the slider it replaces (#412): out to 100% and back in
	 *  returns the framing it started from, where zooming about the centre would reset it. */
	const zoomBy = (factor: number) =>
		onFrameLive(Math.min(1, Math.max(MIN_CROP_SIZE, size / factor)), pan);

	const onPointerMove = (e: ReactPointerEvent<HTMLElement>) => {
		const gesture = gestureRef.current;
		const box = boxRef.current?.getBoundingClientRect();
		if (!gesture || !box || box.width === 0 || box.height === 0) return;
		if (gesture.kind === "move") {
			// The frame travels over (1 - size) of the picture, so a pixel of drag is worth more
			// pan the bigger the frame is.
			const free = 1 - size;
			onFrameLive(size, {
				x: clamp01(gesture.pan.x + (e.clientX - gesture.x) / (box.width * free)),
				y: clamp01(gesture.pan.y + (e.clientY - gesture.y) / (box.height * free)),
			});
			return;
		}
		// The opposite corner stays put and the frame keeps the camera's shape: its size is
		// the larger of the two distances from that corner to the pointer.
		const { anchor, corner } = gesture;
		const px = (e.clientX - box.left) / box.width;
		const py = (e.clientY - box.top) / box.height;
		const next = Math.min(
			1,
			Math.max(MIN_CROP_SIZE, Math.abs(px - anchor.x), Math.abs(py - anchor.y)),
		);
		place(
			next,
			corner.endsWith("w") ? anchor.x - next : anchor.x,
			corner.startsWith("n") ? anchor.y - next : anchor.y,
		);
	};
	const endGesture = () => {
		if (!gestureRef.current) return;
		gestureRef.current = null;
		onCommit();
	};

	return (
		<div className={styles.framing}>
			<div ref={boxRef} className={styles.framingBox} style={{ aspectRatio: aspect }}>
				{shown && background?.mode === "blur" ? (
					// Oversized by the blur's reach, so its faded edge falls outside the box.
					<div
						aria-hidden="true"
						style={{
							position: "absolute",
							inset: -2 * blurPx,
							background: `center / cover no-repeat url(${shown.backdrop})`,
							filter: `blur(${blurPx}px)`,
						}}
					/>
				) : shown && background?.mode === "custom" ? (
					<div
						aria-hidden="true"
						style={{ position: "absolute", inset: 0, ...wallpaperStyle(background.wallpaper) }}
					/>
				) : null}
				{src ? (
					<video
						ref={videoRef}
						className={styles.framingVideo}
						src={src}
						style={{
							visibility: ready ? "visible" : "hidden",
							...(shown ? { maskImage: `url(${shown.mask})`, maskSize: "100% 100%" } : {}),
						}}
						muted
						playsInline
						preload="metadata"
						aria-hidden="true"
						onLoadedMetadata={(e) => {
							const video = e.currentTarget;
							if (video.videoWidth > 0 && video.videoHeight > 0) {
								setMetadata({ src, aspect: video.videoWidth / video.videoHeight });
							}
							// A frame from the take rather than its first one, which is often black.
							video.currentTime = Math.min(1, (video.duration || 0) / 2);
						}}
						onSeeked={() => setSeekedSrc(src)}
					/>
				) : null}
				<div
					className={styles.framingCrop}
					data-movable={movable}
					role="slider"
					aria-label={label}
					aria-orientation="horizontal"
					aria-valuemin={0}
					aria-valuemax={100}
					aria-valuenow={Math.round(pan.x * 100)}
					aria-valuetext={`${Math.round(pan.x * 100)}%, ${Math.round(pan.y * 100)}%`}
					aria-disabled={disabled}
					aria-keyshortcuts="+ -"
					tabIndex={disabled ? -1 : 0}
					style={{
						left: `${crop.x * 100}%`,
						top: `${crop.y * 100}%`,
						width: `${size * 100}%`,
						height: `${crop.height * 100}%`,
					}}
					onPointerDown={(e) => {
						if (!movable) return;
						e.currentTarget.setPointerCapture?.(e.pointerId);
						gestureRef.current = { kind: "move", x: e.clientX, y: e.clientY, pan };
					}}
					onPointerMove={onPointerMove}
					onPointerUp={endGesture}
					onPointerCancel={endGesture}
					onKeyDown={(e) => {
						if (disabled) return;
						if (e.key === "+" || e.key === "=" || e.key === "-") {
							e.preventDefault();
							e.nativeEvent.stopPropagation();
							zoomBy(e.key === "-" ? 1 / 1.1 : 1.1);
							onCommit();
							return;
						}
						if (!movable) return;
						const step = 0.05;
						const delta =
							e.key === "ArrowLeft"
								? { x: -step, y: 0 }
								: e.key === "ArrowRight"
									? { x: step, y: 0 }
									: e.key === "ArrowUp"
										? { x: 0, y: -step }
										: e.key === "ArrowDown"
											? { x: 0, y: step }
											: null;
						if (!delta) return;
						// The editor shell seeks on the arrows, from WINDOW: keep them here.
						e.preventDefault();
						e.nativeEvent.stopPropagation();
						onFrameLive(size, { x: clamp01(pan.x + delta.x), y: clamp01(pan.y + delta.y) });
						onCommit();
					}}
				>
					{disabled
						? null
						: FRAME_CORNERS.map((corner) => (
								<span
									key={corner}
									className={styles.framingHandle}
									data-corner={corner}
									aria-hidden="true"
									onPointerDown={(e) => {
										// Not a move: the frame's own handler would start one.
										e.stopPropagation();
										e.currentTarget.setPointerCapture?.(e.pointerId);
										gestureRef.current = {
											kind: "resize",
											corner,
											anchor: {
												x: corner.endsWith("w") ? crop.x + size : crop.x,
												y: corner.startsWith("n") ? crop.y + crop.height : crop.y,
											},
										};
									}}
									onPointerMove={onPointerMove}
									onPointerUp={endGesture}
									onPointerCancel={endGesture}
								/>
							))}
				</div>
				<span className={styles.framingZoom}>{Math.round(100 / size)}%</span>
			</div>
			<p className={styles.framingHint}>{hint}</p>
		</div>
	);
}

// ─── Audio ────────────────────────────────────────────────────────

// Approximate processing time per second of source audio in the Windows benchmark.
const voiceTreatmentRate = {
	fast: 0.04,
	quality: 0.25,
	enhance: 1.3,
	"elevenlabs-isolation": 0.3,
};

function ResetAudioButton({ disabled, onClick }: { disabled: boolean; onClick: () => void }) {
	const t = useScopedT("settings");
	return (
		<button type="button" className={styles.secondaryBtn} disabled={disabled} onClick={onClick}>
			{t("audio.reset")}
		</button>
	);
}

interface VoiceTreatmentPanelProps {
	asset: AxcutAsset;
	commit: CommitVoiceTreatment;
	resetAudio?: boolean;
	duration?: number;
}

function VoiceTreatmentPanel({
	asset,
	commit,
	resetAudio = false,
	duration = asset.durationSec,
}: VoiceTreatmentPanelProps) {
	const t = useScopedT("settings");
	const { locale } = useI18n();
	const projectId = useProjectStore((s) => s.projectId);
	const timeline = useProjectStore((s) => s.document?.timeline);
	const tracks = useProjectStore((s) => s.document?.audioTracks);
	const speedRegions = useProjectStore((s) => s.document?.legacyEditor?.speedRegions);
	const timelineKey = useMemo(
		() => JSON.stringify([projectId, asset.originalPath, timeline, tracks, speedRegions]),
		[projectId, asset.originalPath, timeline, tracks, speedRegions],
	);
	const voice = useVoiceTreatment(asset, commit, timelineKey);
	const reset = resetAudio && (
		<ResetAudioButton
			disabled={Boolean(voice.working || voice.confirmation)}
			onClick={() => void voice.restore(true)}
		/>
	);
	if (!voice.apiAvailable) return reset || null;
	const ready = !voice.includesSystemAudio && Boolean(voice.modes?.includes(voice.mode));
	const blocked = Boolean(voice.working || voice.confirmation || voice.busyElsewhere);
	const noiseOnly = voice.mode !== "enhance" && voice.mode !== "elevenlabs-isolation";
	const hasNoiseOnly = voice.modes?.includes(voice.noiseMode) ?? false;
	const hasCloudIsolation = voice.modes?.includes("elevenlabs-isolation") ?? false;
	const canApply = ready && voice.mode !== voice.appliedMode;
	const estimateSec =
		duration && duration !== PLACEHOLDER_DURATION_SEC
			? Math.max(1, Math.round(duration * voiceTreatmentRate[voice.mode]))
			: null;
	const estimate =
		estimateSec === null
			? null
			: new Intl.NumberFormat(locale, {
					style: "unit",
					unit: estimateSec < 60 ? "second" : "minute",
					unitDisplay: "short",
				}).format(estimateSec < 60 ? estimateSec : Math.round(estimateSec / 60));
	const phase = voice.progress?.phase;
	const phaseLabel =
		voice.working === "save" || phase === "finishing"
			? t("voiceTreatment.finishing")
			: phase === "downloading"
				? t("voiceTreatment.downloading")
				: phase === "processing"
					? t("voiceTreatment.processing")
					: t("voiceTreatment.preparing");
	const progressDuration =
		voice.working === "preview"
			? Math.min(duration || VOICE_PREVIEW_SECONDS, VOICE_PREVIEW_SECONDS)
			: duration;
	const processingEstimate = progressDuration
		? Math.max(1, progressDuration * voiceTreatmentRate[voice.mode])
		: null;
	return (
		<>
			<div
				className={styles.voiceTreatment}
				role="group"
				aria-label={t("voiceTreatment.title")}
				onKeyDown={(event) => {
					// Let the focused button handle Space/Enter instead of the editor transport.
					if (event.key === " " || event.key === "Enter") event.nativeEvent.stopPropagation();
				}}
			>
				<div className={styles.paneRow}>
					<span className={styles.label}>{t("voiceTreatment.title")}</span>
					<Toggle
						checked={voice.enabled}
						disabled={blocked || (!ready && !voice.enabled)}
						ariaLabel={t("voiceTreatment.title")}
						tooltip={t("voiceTreatment.help")}
						onChange={voice.toggle}
					/>
				</div>
				{voice.confirmation && (
					<div className={styles.voiceTreatmentOptions}>
						<p className={styles.hint}>
							{voice.confirmationKind === "cloud"
								? t("voiceTreatment.cloudConsent")
								: t("voiceTreatment.voiceOnly")}
						</p>
						<div className={styles.voiceTreatmentActions}>
							<button
								type="button"
								className={`${styles.btn} ${styles.btnPrimary}`}
								onClick={voice.confirm}
							>
								{t("voiceTreatment.confirm")}
							</button>
							<button type="button" className={styles.secondaryBtn} onClick={voice.cancel}>
								{t("voiceTreatment.cancel")}
							</button>
						</div>
					</div>
				)}
				{(voice.error ||
					voice.includesSystemAudio ||
					voice.busyElsewhere ||
					voice.modes?.length === 0) && (
					<p role="alert" className={styles.voiceTreatmentError}>
						{voice.error ??
							(voice.includesSystemAudio
								? t("voiceTreatment.systemAudio")
								: voice.busyElsewhere
									? t("voiceTreatment.busy")
									: t("voiceTreatment.unavailable"))}
					</p>
				)}
				{voice.canCancelElsewhere && (
					<button type="button" className={styles.secondaryBtn} onClick={voice.cancel}>
						{t("voiceTreatment.cancel")}
					</button>
				)}
				{voice.enabled && (
					<div className={styles.voiceTreatmentOptions}>
						<ChoiceRow
							label={t("voiceTreatment.mode")}
							options={[
								{ value: "noise", label: t("voiceTreatment.noiseOnly"), disabled: !hasNoiseOnly },
								{
									value: "enhance",
									label: t("voiceTreatment.noiseAndVoice"),
									disabled: !voice.modes?.includes("enhance"),
									title: t("voiceTreatment.enhanceHelp"),
								},
								...(hasCloudIsolation
									? [
											{
												value: "elevenlabs-isolation",
												label: t("voiceTreatment.cloudIsolation"),
												title: t("voiceTreatment.cloudHelp"),
											},
										]
									: []),
							]}
							value={
								voice.mode === "elevenlabs-isolation"
									? "elevenlabs-isolation"
									: noiseOnly
										? "noise"
										: "enhance"
							}
							onChange={(next) =>
								voice.selectMode(
									next === "noise"
										? voice.noiseMode
										: next === "elevenlabs-isolation"
											? "elevenlabs-isolation"
											: "enhance",
								)
							}
							allowReselect={!voice.preview}
							disabled={blocked}
						/>
						{noiseOnly && hasNoiseOnly && (
							<ChoiceRow
								label={t("voiceTreatment.noiseMode")}
								options={[
									{
										value: "fast",
										label: t("voiceTreatment.fast"),
										disabled: !voice.modes?.includes("fast"),
									},
									{
										value: "quality",
										label: t("voiceTreatment.quality"),
										disabled: !voice.modes?.includes("quality"),
										title: t("voiceTreatment.recommended"),
									},
								]}
								value={voice.mode === "fast" ? "fast" : "quality"}
								onChange={voice.selectMode}
								allowReselect={!voice.preview}
								disabled={blocked}
							/>
						)}
						{voice.working && (
							<VoiceTreatmentProgressBar
								key={voice.progress?.id ?? voice.working}
								label={phaseLabel}
								processing={phase === "processing" && voice.working !== "save"}
								estimate={processingEstimate}
								fraction={voice.progress?.fraction}
								onCancel={voice.working !== "save" ? voice.cancel : undefined}
							/>
						)}
						{voice.preview && (
							<VoiceTreatmentPreview key={voice.preview.treated} preview={voice.preview} />
						)}
						<div className={styles.voiceTreatmentActions}>
							{voice.mode !== voice.appliedMode && (
								<Tooltip content={t("voiceTreatment.estimateHelp")}>
									<button
										type="button"
										className={`${styles.btn} ${styles.btnPrimary}`}
										disabled={blocked || !canApply}
										onClick={() => voice.request("apply")}
									>
										{estimate
											? t("voiceTreatment.applyWithEstimate", { duration: estimate })
											: t("voiceTreatment.apply")}
									</button>
								</Tooltip>
							)}
						</div>
						{voice.mode === voice.appliedMode && (
							<p className={styles.voiceTreatmentEstimate} role="status">
								{t("voiceTreatment.appliedMode", {
									mode:
										voice.mode === "enhance"
											? t("voiceTreatment.noiseAndVoice")
											: voice.mode === "elevenlabs-isolation"
												? t("voiceTreatment.cloudIsolation")
												: voice.mode === "fast"
													? t("voiceTreatment.fast")
													: t("voiceTreatment.quality"),
								})}
							</p>
						)}
					</div>
				)}
			</div>
			{reset}
		</>
	);
}

export function AudioPane({
	commitVoiceTreatment,
}: {
	commitVoiceTreatment?: CommitVoiceTreatment;
}) {
	const ts = useScopedT("settings");
	const { settings, set, setLive, commit, hasDocument } = useEditorSettings();
	const playbackGain = usePlaybackVolume((s) => s.gainDb);
	const setPlaybackGain = usePlaybackVolume((s) => s.setGainDb);
	const source = useProjectStore((s) => {
		const doc = s.document;
		const clips = doc?.timeline.clips ?? [];
		const clip =
			clips.find(
				(item) =>
					s.currentTimeSec >= item.timelineStartSec && s.currentTimeSec < item.timelineEndSec,
			) ?? clips[0];
		return doc?.assets.find((asset) => asset.id === clip?.assetId && asset.kind === "video");
	});
	const [ttsScript, setTtsScript] = useState("");
	const [ttsMuteRecording, setTtsMuteRecording] = useState(true);
	const [ttsBusy, setTtsBusy] = useState(false);

	const handleGenerateVoiceover = async () => {
		const trimmed = ttsScript.trim();
		const state = useProjectStore.getState();
		const doc = state.document;
		const synth = nativeBridgeClient.aiEdition.audioSynthesizeTts;
		if (!trimmed || !doc || !synth) return;
		setTtsBusy(true);
		try {
			const host = hostAsset(doc);
			const res = await synth({
				text: trimmed,
				hostAssetPath: host?.originalPath,
			});
			if (!res.success || !res.audioPath || !res.durationSec || !res.providerId) {
				toast.error(ts("audio.voiceoverFailed"), { description: res.error });
				return;
			}
			const latestState = useProjectStore.getState();
			const latestDoc = latestState.document;
			if (!latestDoc) return;
			const assetId = createId("asset");
			const audioAsset: AxcutAsset = {
				id: assetId,
				kind: "audio",
				label: trimmed.slice(0, 40),
				originalPath: res.audioPath,
				durationSec: res.durationSec,
				tts: {
					text: trimmed,
					provider: res.providerId,
					model: res.model,
					voiceId: res.voiceId,
					visualMode: "audio-only",
					audioPath: res.audioPath,
					generatedAt: new Date().toISOString(),
				},
				cameraTrack: null,
			};
			const track = createAudioTrack({
				assetId,
				durationSec: res.durationSec,
				kind: "voiceover",
				timelineStartSec: latestState.currentTimeSec,
				label: trimmed.slice(0, 40),
				muteRecording: ttsMuteRecording,
			});
			const withAsset: AxcutDocument = {
				...latestDoc,
				assets: [...latestDoc.assets, audioAsset],
			};
			const nextDoc = placeAudioTrackInDocument(
				withAsset,
				track,
				() => createId("audio"),
				"create",
			);
			const saved = await latestState.saveDocument(nextDoc, { history: true });
			if (saved) {
				setTtsScript("");
				toast.success(ts("audio.voiceoverGenerated"));
			}
		} catch (error) {
			toast.error(ts("audio.voiceoverFailed"), {
				description: error instanceof Error ? error.message : String(error),
			});
		} finally {
			setTtsBusy(false);
		}
	};

	return (
		<Pane title={ts("audio.title")} icon={<AudioLines size={16} />} helpText={ts("audio.help")}>
			<div className={styles.sliderGrid}>
				<SliderCell
					label={ts("audio.playbackVolume")}
					hint={ts("audio.playbackVolumeHelp")}
					value={playbackGain}
					min={-PLAYBACK_VOLUME_LIMIT_DB}
					max={PLAYBACK_VOLUME_LIMIT_DB}
					defaultValue={0}
					step={0.5}
					decimals={1}
					suffix=" dB"
					onChange={setPlaybackGain}
				/>
				<SliderCell
					label={ts("audio.outputGain")}
					value={settings.audioGainDb}
					min={-AUDIO_GAIN_DB_LIMIT}
					max={AUDIO_GAIN_DB_LIMIT}
					defaultValue={0}
					step={0.5}
					decimals={1}
					suffix=" dB"
					disabled={!hasDocument}
					onChange={(value) => setLive({ audioGainDb: value })}
					onCommit={() => void commit()}
				/>
			</div>
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("audio.muteRecording")}</span>
				<Toggle
					checked={settings.recordingMuted}
					disabled={!hasDocument}
					ariaLabel={ts("audio.muteRecording")}
					onChange={(v) => void set({ recordingMuted: v })}
				/>
			</div>
			<div
				style={{
					marginTop: 8,
					paddingTop: 10,
					borderTop: "1px solid var(--border-soft)",
					display: "flex",
					flexDirection: "column",
					gap: 8,
				}}
			>
				<span className={styles.label}>{ts("audio.aiVoiceoverTitle")}</span>
				<textarea
					data-testid="audio-tts-script-input"
					rows={2}
					value={ttsScript}
					disabled={!hasDocument || ttsBusy}
					placeholder={ts("audio.aiVoiceoverPlaceholder")}
					onChange={(e) => setTtsScript(e.target.value)}
					onKeyDown={(e) => e.stopPropagation()}
					style={{
						width: "100%",
						padding: "6px 8px",
						borderRadius: 8,
						border: "1px solid var(--border-hi)",
						background: "var(--surface-2)",
						color: "var(--fg)",
						font: "400 12px/1.4 var(--font-body)",
						resize: "vertical",
					}}
				/>
				<div className={styles.paneRow}>
					<span className={styles.label}>{ts("audioTrack.muteRecording")}</span>
					<Toggle
						checked={ttsMuteRecording}
						disabled={!hasDocument || ttsBusy}
						ariaLabel={ts("audioTrack.muteRecording")}
						onChange={setTtsMuteRecording}
					/>
				</div>
				<button
					type="button"
					data-testid="audio-tts-generate-btn"
					className={`${styles.btn} ${styles.btnPrimary}`}
					disabled={!hasDocument || ttsBusy || !ttsScript.trim()}
					onClick={() => void handleGenerateVoiceover()}
				>
					{ttsBusy ? ts("audio.generatingVoiceover") : ts("audio.generateVoiceover")}
				</button>
			</div>
			{source && commitVoiceTreatment ? (
				<VoiceTreatmentPanel
					key={source.id}
					asset={source}
					commit={commitVoiceTreatment}
					resetAudio
				/>
			) : (
				<ResetAudioButton
					disabled={!hasDocument}
					onClick={() => void set({ audioGainDb: 0, recordingMuted: false })}
				/>
			)}
		</Pane>
	);
}

type TimelineApi = ReturnType<typeof useTimeline>;

// Per-track controls for the selected imported audio track (issue #350). Shown by
// the inspector in place of the facet when an audio track is selected (see
// FloatingInspector). The header is the generic "Audio track"; the body leads
// with the file name, then the volume (a local live value during the drag,
// committed as one undo step on release), then a delete button styled like the
// region panes' (position and mute are edited on the lane itself).
/**
 * Per-track controls for the selected imported audio track (issue #350). Shown by
 * the inspector in place of the facet when an audio track is selected (see
 * FloatingInspector). The header is the generic "Audio track"; the body leads
 * with the file name, then the volume, fade in/out, mute, and loop controls,
 * with actions to reset all parameters or delete the track.
 */
export function AudioTrackPane({
	tl,
	onClose,
	commitVoiceTreatment,
}: {
	tl: TimelineApi;
	onClose?: () => void;
	commitVoiceTreatment?: CommitVoiceTreatment;
}) {
	const ts = useScopedT("settings");
	const trackId = tl.selectedAudioTrackId;
	// The document stores one clip-anchored fragment per clip the track covers;
	// the inspector edits the user-visible TRACK, so collapse first. Editing a
	// single fragment would let the halves of a split take disagree.
	const track = trackId
		? collapseTracksToPills(tl.audioTracks.filter((t) => trackGroupId(t) === trackId))[0]
		: undefined;
	const asset = track ? tl.assets.find((a) => a.id === track.assetId) : undefined;
	// Live-drag values; null means "show the committed value".
	const [liveGain, setLiveGain] = useState<number | null>(null);
	const [liveFadeIn, setLiveFadeIn] = useState<number | null>(null);
	const [liveFadeOut, setLiveFadeOut] = useState<number | null>(null);
	// Drop the live value when the selected track changes: a drag released outside
	// the input never fires onCommit, so without this an uncommitted -10 dB from
	// track A would show as track B's gain the moment B is selected.
	// biome-ignore lint/correctness/useExhaustiveDependencies: trackId is the trigger, not a read — the body only resets the live value.
	useEffect(() => {
		setLiveGain(null);
		setLiveFadeIn(null);
		setLiveFadeOut(null);
	}, [trackId]);
	if (!track) return null;
	const fileName = track.label || asset?.label || asset?.originalPath?.split(/[\\/]/).pop() || "";

	// Match the region panes' danger-outlined delete button (see SelectionPane).
	const deleteBtnStyle: CSSProperties = {
		display: "flex",
		width: "100%",
		alignItems: "center",
		justifyContent: "center",
		gap: 7,
		padding: "9px 14px",
		borderRadius: 10,
		border: "1px solid var(--danger)",
		background: "var(--danger-soft)",
		color: "var(--danger)",
		font: "600 13px var(--font-display)",
		cursor: "pointer",
	};

	return (
		<Pane
			title={ts("audioTrack.defaultLabel")}
			icon={<Music size={16} />}
			helpText={ts("audioTrack.help")}
			onClose={onClose ?? (() => tl.clearSelection())}
		>
			<div
				title={fileName}
				style={{
					fontSize: 13,
					fontWeight: 600,
					color: "var(--fg)",
					overflow: "hidden",
					textOverflow: "ellipsis",
					whiteSpace: "nowrap",
					margin: "0 0 10px",
				}}
			>
				{fileName}
			</div>
			{asset && track.kind === "voiceover" && commitVoiceTreatment && (
				<VoiceTreatmentPanel
					key={asset.id}
					asset={asset}
					commit={commitVoiceTreatment}
					duration={asset.durationSec ?? track.durationSec}
				/>
			)}
			<div className={styles.sliderGrid}>
				<SliderCell
					label={ts("audio.outputGain")}
					value={liveGain ?? track.gainDb}
					min={AUDIO_TRACK_GAIN_DB_MIN}
					max={AUDIO_TRACK_GAIN_DB_MAX}
					step={0.5}
					decimals={1}
					suffix=" dB"
					onChange={(value) => setLiveGain(value)}
					onCommit={async () => {
						if (liveGain !== null) {
							const target = liveGain;
							try {
								await tl.setAudioTrackGain(track.id, target);
							} finally {
								setLiveGain((current) => (current === target ? null : current));
							}
						}
					}}
				/>
				<SliderCell
					label={ts("audioTrack.fadeIn")}
					value={liveFadeIn ?? track.fadeInMs}
					min={0}
					max={AUDIO_FADE_MAX_MS}
					step={50}
					decimals={0}
					suffix=" ms"
					onChange={setLiveFadeIn}
					onCommit={async () => {
						if (liveFadeIn !== null) {
							const target = liveFadeIn;
							try {
								await tl.updateAudioTrack(track.id, { fadeInMs: target });
							} finally {
								setLiveFadeIn((current) => (current === target ? null : current));
							}
						}
					}}
				/>
				<SliderCell
					label={ts("audioTrack.fadeOut")}
					value={liveFadeOut ?? track.fadeOutMs}
					min={0}
					max={AUDIO_FADE_MAX_MS}
					step={50}
					decimals={0}
					suffix=" ms"
					onChange={setLiveFadeOut}
					onCommit={async () => {
						if (liveFadeOut !== null) {
							const target = liveFadeOut;
							try {
								await tl.updateAudioTrack(track.id, { fadeOutMs: target });
							} finally {
								setLiveFadeOut((current) => (current === target ? null : current));
							}
						}
					}}
				/>
			</div>
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("audioTrack.mute")}</span>
				<Toggle
					checked={track.muted}
					ariaLabel={ts("audioTrack.mute")}
					onChange={(v) => void tl.updateAudioTrack(track.id, { muted: v })}
				/>
			</div>
			{track.kind === "voiceover" && (
				<div className={styles.paneRow}>
					<span className={styles.label}>{ts("audioTrack.muteRecording")}</span>
					<Toggle
						checked={track.muteRecording === true}
						ariaLabel={ts("audioTrack.muteRecording")}
						onChange={(v) => void tl.updateAudioTrack(track.id, { muteRecording: v })}
					/>
				</div>
			)}
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("audioTrack.loop")}</span>
				<Toggle
					checked={track.loop}
					ariaLabel={ts("audioTrack.loop")}
					// Fills the rest of the programme on the way on — see
					// setAudioTrackLoop for why the toggle moves the edge for you.
					onChange={(v) => void tl.setAudioTrackLoop(track.id, v)}
				/>
			</div>
			<button
				type="button"
				className={styles.secondaryBtn}
				onClick={() => {
					setLiveGain(null);
					setLiveFadeIn(null);
					setLiveFadeOut(null);
					// Back to what a new track of this kind starts at: a bed returns UNDER the
					// voice, not to a 0 dB level that buries it.
					void tl.updateAudioTrack(track.id, {
						...audioTrackDefaults(track.kind),
						muted: false,
						...(track.muteRecording ? { muteRecording: false } : {}),
						loop: false,
					});
				}}
			>
				{ts("audio.reset")}
			</button>
			<button
				type="button"
				onClick={() => void tl.removeAudioTrack(track.id)}
				style={deleteBtnStyle}
			>
				<Trash2 size={14} />
				{ts("audioTrack.remove")}
			</button>
		</Pane>
	);
}

// ─── Cursor ───────────────────────────────────────────────────────

function safeAssetUrl(relativePath: string): string {
	try {
		return getAssetPath(relativePath);
	} catch {
		return `/${relativePath.replace(/^\/+/, "")}`;
	}
}

export function CursorPane() {
	const ts = useScopedT("settings");
	const { settings, set, setLive, commit, hasDocument } = useEditorSettings();

	// Push cursor settings into the native compositor (initial + on view activation); the
	// handlers below push diffs live. Sizes are sent as direct scales (1 = fixture default).
	// Synchro initiale : cf. NativeCompositorOverlay (`pushAllNativeParams`).

	// Built-in "Default" plus each bundled theme, previewed by its main arrow only: the sprite the
	// compositor draws, centred on its art. The default's SVG drew its arrow in the lower-right
	// corner of an empty square, off the centre of its cell.
	const cursorThemeOptions = useMemo(
		() =>
			[null, ...CURSOR_THEMES].map((theme) => ({
				id: theme?.id ?? DEFAULT_CURSOR_THEME_ID,
				name: theme?.name ?? ts("cursor.themeDefault"),
				previewUrl: safeAssetUrl(
					themePickerPreviewAssets(theme).arrow || DEFAULT_CURSOR_SPRITES.arrow.assetPath,
				),
			})),
		[ts],
	);

	// What the preview draws for each state: the theme's art, the built-in art where it has none.
	const cursorSprites = useMemo(
		() => resolveCursorSprites(settings.cursorTheme),
		[settings.cursorTheme],
	);
	const recordedTypes = useRecordedCursorTypes();
	const clickSound = useClickSound();
	// Each kind the video shows, pictured by the first of its states it shows.
	const recordedKinds = CURSOR_KIND_IDS.flatMap((kind) => {
		const type = CURSOR_KINDS[kind].find((state) => recordedTypes?.has(state));
		return type ? [{ kind, type }] : [];
	});
	const cursorKindLabels: Record<CursorKind, string> = {
		pointer: ts("cursor.typePointer"),
		text: ts("cursor.typeText"),
		grab: ts("cursor.typeGrab"),
		resize: ts("cursor.typeResize"),
		busy: ts("cursor.typeBusy"),
		crosshair: ts("cursor.typeCrosshair"),
		"not-allowed": ts("cursor.typeNotAllowed"),
		help: ts("cursor.typeHelp"),
		"up-arrow": ts("cursor.typeUpArrow"),
	};

	return (
		<Pane
			title={ts("cursor.title")}
			icon={<MousePointerClick size={16} />}
			helpText={ts("cursor.help")}
		>
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("cursor.show")}</span>
				<Toggle
					ariaLabel={ts("cursor.show")}
					checked={settings.cursorShow}
					disabled={!hasDocument}
					onChange={(v) => {
						void set({ cursor: { show: v } });
						if (isNativeCompositorActive()) {
							setNativeParam("cursorShow", v);
						}
					}}
				/>
			</div>
			<div className={styles.paneRow}>
				<span className={styles.label}>{ts("cursor.autoHide")}</span>
				<Toggle
					ariaLabel={ts("cursor.autoHide")}
					tooltip={ts("cursor.autoHideTip")}
					checked={settings.cursorAutoHide}
					disabled={!hasDocument || !settings.cursorShow}
					onChange={(v) => {
						void set({ cursorAutoHide: v });
						if (isNativeCompositorActive()) {
							setNativeParam("cursorAutoHide", v);
						}
					}}
				/>
			</div>
			{/* One option is not a choice: the picker shows once a pack ships beside the
			    default art (see CURSOR_THEMES). */}
			{cursorThemeOptions.length > 1 ? (
				<>
					<div className={styles.sectionLabel}>{ts("cursor.theme")}</div>
					<div className={styles.cursorGrid}>
						{cursorThemeOptions.map((option) => {
							const isActive = settings.cursorTheme === option.id;
							return (
								<Tooltip key={option.id} content={option.name}>
									<button
										type="button"
										className={`${styles.cursorCell} ${isActive ? styles.isActive : ""}`}
										aria-label={option.name}
										aria-pressed={isActive}
										disabled={!hasDocument}
										onClick={() => void set({ cursor: { theme: option.id } })}
									>
										<img
											src={option.previewUrl}
											alt=""
											className={styles.cursorSprite}
											draggable={false}
										/>
									</button>
								</Tooltip>
							);
						})}
					</div>
				</>
			) : null}
			{/* A hidden cursor has nothing to model or redraw, so these rows are not offered then. */}
			{settings.cursorShow ? (
				<>
					<div className={`${styles.paneRow} ${styles.paneRowTight}`}>
						<span className={styles.label}>{ts("cursor.model3d")}</span>
						<Toggle
							ariaLabel={ts("cursor.model3d")}
							tooltip={ts("cursor.model3dTip")}
							checked={settings.cursor.model3d}
							disabled={!hasDocument}
							onChange={(v) => {
								void set({ cursor: { model3d: v } });
								if (isNativeCompositorActive()) {
									setNativeParam("cursorModel3d", v);
								}
							}}
						/>
					</div>
					{recordedKinds.length > 0 ? (
						<>
							<div className={styles.sectionLabel}>{ts("cursor.types")}</div>
							{/* The cursors the video shows, each drawn as recorded (lit) or as the arrow
							    (dimmed). The arrow's own cell is not a control: it is what the others
							    become. Space and Enter toggle the focused cell and stop there: the
							    editor's shortcuts on `window` would also play the video. */}
							<div
								role="group"
								aria-label={ts("cursor.types")}
								className={styles.cursorGrid}
								onKeyDown={(e) => {
									if (e.key === "Enter" || e.key === " ") e.nativeEvent.stopPropagation();
								}}
							>
								<span
									role="img"
									aria-label={ts("cursor.typeArrow")}
									title={ts("cursor.typeArrow")}
									className={`${styles.cursorCell} ${styles.isActive} ${styles.cursorCellFixed}`}
								>
									<img
										src={safeAssetUrl(cursorSprites.arrow.assetPath)}
										alt=""
										className={styles.cursorSprite}
										draggable={false}
									/>
								</span>
								{recordedKinds.map(({ kind, type }) => {
									const shown = !settings.cursor.asArrow.includes(kind);
									const label = cursorKindLabels[kind];
									return (
										<Tooltip
											key={kind}
											content={shown ? label : ts("cursor.typeAsArrow", { type: label })}
										>
											<button
												type="button"
												className={`${styles.cursorCell} ${shown ? styles.isActive : styles.cursorCellOff}`}
												aria-label={label}
												aria-pressed={shown}
												disabled={!hasDocument}
												onClick={() =>
													void set({
														cursor: {
															asArrow: CURSOR_KIND_IDS.filter((k) =>
																k === kind ? shown : settings.cursor.asArrow.includes(k),
															),
														},
													})
												}
											>
												<img
													src={safeAssetUrl(cursorSprites[type].assetPath)}
													alt=""
													className={styles.cursorSprite}
													draggable={false}
												/>
											</button>
										</Tooltip>
									);
								})}
							</div>
						</>
					) : null}
				</>
			) : null}
			<div className={styles.sliderGrid}>
				{/* A slider, not named steps: "a bit bigger" is a size between two of them.
				    `SETTING_BOUNDS` keeps both ends sane. */}
				<SliderCell
					label={ts("cursor.size")}
					value={settings.cursor.size}
					min={SETTING_BOUNDS.cursorSize[0]}
					max={SETTING_BOUNDS.cursorSize[1]}
					step={0.05}
					defaultValue={DEFAULT_EDITOR_SETTINGS.cursor.size}
					disabled={!hasDocument}
					onChange={(v) => {
						setLive({ cursor: { size: v } });
						if (isNativeCompositorActive()) setNativeParam("cursorSize", v);
					}}
					onCommit={() => void commit()}
				/>
				<SliderCell
					label={ts("cursor.smoothing")}
					value={settings.cursor.smoothing * 100}
					min={0}
					max={100}
					defaultValue={DEFAULT_EDITOR_SETTINGS.cursor.smoothing * 100}
					suffix="%"
					disabled={!hasDocument}
					onChange={(v) => {
						setLive({ cursor: { smoothing: v / 100 } });
						if (isNativeCompositorActive()) {
							setNativeParam("cursorSmoothing", v / 100);
						}
					}}
					onCommit={() => void commit()}
				/>
				<SliderCell
					label={ts("cursor.motionBlur")}
					value={settings.cursor.motionBlur * 100}
					min={0}
					max={100}
					defaultValue={DEFAULT_EDITOR_SETTINGS.cursor.motionBlur * 100}
					suffix="%"
					disabled={!hasDocument}
					onChange={(v) => {
						setLive({ cursor: { motionBlur: v / 100 } });
						if (isNativeCompositorActive()) {
							setNativeParam("cursorMotionBlur", v / 100);
						}
					}}
					onCommit={() => void commit()}
				/>
			</div>
			{namedLevelRow(
				ts("cursor.clickBounce"),
				CLICK_BOUNCE_LEVELS.map((level) => ({ value: level.value, label: ts(level.labelKey) })),
				settings.cursor.clickBounce,
				!hasDocument,
				(clickBounce) => {
					void set({ cursor: { clickBounce } });
					if (isNativeCompositorActive()) setNativeParam("cursorClickBounce", clickBounce);
				},
			)}
			{/* What the screen does on the click the bounce animates, so right under it. A hidden
			    cursor has nothing to click with, so the row is not offered then. */}
			{settings.cursorShow ? (
				<div className={styles.paneRow}>
					<span className={styles.label}>{ts("cursor.clickImpact")}</span>
					<Toggle
						ariaLabel={ts("cursor.clickImpact")}
						tooltip={ts("cursor.clickImpactTip")}
						checked={settings.cursor.clickImpact}
						disabled={!hasDocument}
						onChange={(v) => void set({ cursor: { clickImpact: v } })}
					/>
				</div>
			) : null}
			{/* The same clicks, heard. Offered only once the take is known to contain some. It is a
			    setting rather than a track on the timeline: the hits are placed by the same
			    projection the click zoom uses, so they follow every edit instead of going stale. */}
			{settings.cursorShow && clickSound.hasClicks ? (
				<>
					<div className={styles.paneRow}>
						<span className={styles.label}>{ts("cursor.clickSound")}</span>
						<Toggle
							ariaLabel={ts("cursor.clickSound")}
							tooltip={ts("cursor.clickSoundTip")}
							checked={settings.cursor.clickSound}
							disabled={!hasDocument}
							onChange={(v) => {
								void set({ cursor: { clickSound: v } });
								// Read the cues and stage the samples on the way in, so the first
								// export asked for after this is not a race with a background read.
								if (v) void clickSound.prepare();
							}}
						/>
					</div>
					{/* How loud. Offered only once there is a sound to turn down, and bounded by the
					    same table the mixer reads, so the slider cannot ask for a level the export
					    would flatten. */}
					{settings.cursor.clickSound ? (
						<div className={styles.sliderGrid}>
							<SliderCell
								label={ts("cursor.clickSoundVolume")}
								value={settings.cursor.clickSoundGainDb}
								min={SETTING_BOUNDS.cursorClickSoundGainDb[0]}
								max={SETTING_BOUNDS.cursorClickSoundGainDb[1]}
								step={0.5}
								decimals={1}
								suffix=" dB"
								defaultValue={DEFAULT_EDITOR_SETTINGS.cursor.clickSoundGainDb}
								disabled={!hasDocument}
								onChange={(clickSoundGainDb) => setLive({ cursor: { clickSoundGainDb } })}
								onCommit={() => void commit()}
							/>
						</div>
					) : null}
				</>
			) : null}
		</Pane>
	);
}

// ─── Timeline (trim waveform) ──────────────────────────────────────

// ─── primitives ───────────────────────────────────────────────────

/** La pilule on/off des panneaux — exportée pour que l'inspecteur V4 l'emploie au lieu d'une
 *  case à cocher système, qui jurait avec tout le reste. */
export function Toggle({
	checked,
	disabled,
	ariaLabel,
	tooltip,
	onChange,
}: {
	checked: boolean;
	disabled?: boolean;
	/** The switch renders no text of its own, so a screen reader has nothing to announce
	 *  unless a caller names it. Optional only because the existing call sites predate it. */
	ariaLabel?: string;
	/** What the switch does, for a label that is jargon ("Click impact"). The trigger is the
	 *  switch itself, so a keyboard user reaches it too. A label that is clear gets none. */
	tooltip?: string;
	onChange: (next: boolean) => void;
}) {
	const button = (
		<button
			type="button"
			className={`${styles.toggle} ${checked ? styles.isOn : ""}`}
			aria-pressed={checked}
			aria-label={ariaLabel}
			disabled={disabled}
			onClick={() => onChange(!checked)}
		/>
	);
	// Its own provider, like the timeline toolbar: a pane renders without the app's root one in
	// the tests, and a Radix tooltip throws without any.
	return tooltip ? (
		<TooltipProvider>
			<Tooltip content={tooltip}>{button}</Tooltip>
		</TooltipProvider>
	) : (
		button
	);
}

/** Un choix parmi quelques valeurs fixes, en une rangée de boutons : tout est visible et un clic
 *  suffit, là où un `<select>` demandait d'ouvrir puis de choisir (même motif que le niveau de
 *  zoom, #694). Des boutons `aria-pressed` dans un `role="group"` nommé, comme
 *  `TranscriptLaneSwitch`, donc chaque choix reste un arrêt de tabulation. Les flèches passent
 *  d'un choix au voisin depuis le bouton qui a le focus. Ni elles ni Espace/Entrée ne remontent
 *  jusqu'aux raccourcis de l'éditeur, qui écoutent sur `window` : Espace y lance la lecture (et
 *  son `preventDefault` tuait l'activation du bouton), les flèches y déplacent la tête. */
export function ChoiceRow<T extends string | number>({
	label,
	options,
	value,
	onChange,
	disabled,
	columns,
	tiles,
	display,
	describedBy,
	allowReselect = false,
}: {
	label: string;
	/** `null` leaves a hole in the grid: the middle of the camera's position grid. An option
	 *  can be `disabled` on its own: a disabled button takes no focus and opens no tooltip, so
	 *  the reason must be visible text the row points at (`describedBy`).
	 *  `title` is a tooltip that adds to the label (a clip count). An icon-only option gets its
	 *  label as its tooltip; one whose label is visible gets none. `null` is for an icon that
	 *  already spells the label, a font drawn in its own face. */
	options: ReadonlyArray<{
		value: T;
		label: string;
		icon?: ReactNode;
		disabled?: boolean;
		title?: string | null;
	} | null>;
	value: T;
	onChange: (next: T) => void;
	disabled?: boolean;
	/** Colonnes de la grille ; par défaut, toutes les options sur une rangée. */
	columns?: number;
	/** Des vignettes plus hautes, pour des icônes qui dessinent le choix. */
	tiles?: boolean;
	/** Ce que montre un bouton. Par défaut l'icône s'il y en a une, et alors `label` lui sert de
	 *  nom ; sinon le texte. */
	display?: "text" | "icon" | "both";
	/** Id of the visible text that explains the row, typically why some options are disabled. */
	describedBy?: string;
	allowReselect?: boolean;
}) {
	const buttonsRef = useRef<Array<HTMLButtonElement | null>>([]);
	const mode = display ?? (options.some((o) => o?.icon) ? "icon" : "text");
	// Its own provider, like `Toggle`: the row is also drawn outside a pane (the selection
	// panes, the dialogs), and a Radix tooltip throws without any.
	return (
		<TooltipProvider>
			<div
				role="group"
				aria-label={label}
				aria-describedby={describedBy}
				className={`${styles.choiceRow} ${tiles ? styles.choiceRowTiles : ""}`}
				style={{ gridTemplateColumns: `repeat(${columns ?? options.length}, minmax(0, 1fr))` }}
				onKeyDown={(e) => {
					if (e.key === "Enter" || e.key === " ") {
						e.nativeEvent.stopPropagation();
						return;
					}
					const step =
						e.key === "ArrowRight" || e.key === "ArrowDown"
							? 1
							: e.key === "ArrowLeft" || e.key === "ArrowUp"
								? -1
								: 0;
					if (step === 0) return;
					e.preventDefault();
					e.nativeEvent.stopPropagation();
					const focused = buttonsRef.current.findIndex((b) => b === document.activeElement);
					const from = focused >= 0 ? focused : options.findIndex((o) => o?.value === value);
					// Holes and disabled options are stepped over, not landed on.
					let to = from + step;
					while (to >= 0 && to < options.length && (options[to] ?? { disabled: true }).disabled) {
						to += step;
					}
					const next = options[to];
					if (!next) return;
					buttonsRef.current[to]?.focus();
					if (next.value !== value) onChange(next.value);
				}}
			>
				{options.map((option, i) => {
					if (option === null) return <span key={`hole-${i}`} aria-hidden="true" />;
					const pressed = option.value === value;
					// A tooltip only where it tells something the button does not: the name of an
					// icon-only option, or the text a caller passes. A visible label is never repeated
					// (technical-documentation/engineering/tooltips.md, rule 3).
					const tip = option.title === undefined && mode === "icon" ? option.label : option.title;
					const button = (
						<button
							key={String(option.value)}
							ref={(el) => {
								buttonsRef.current[i] = el;
							}}
							type="button"
							className={`${styles.choiceBtn} ${pressed ? styles.isActive : ""}`}
							aria-pressed={pressed}
							aria-label={mode === "icon" ? option.label : undefined}
							disabled={disabled || option.disabled}
							// Re-choisir la valeur en place n'est pas une modification : ni sauvegarde ni
							// entrée d'annulation.
							onClick={() => {
								if (!pressed || allowReselect) onChange(option.value);
							}}
						>
							{mode === "text" ? option.label : null}
							{mode === "icon" ? option.icon : null}
							{mode === "both" ? (
								<>
									{option.icon}
									<span className={styles.choiceBtnLabel}>{option.label}</span>
								</>
							) : null}
						</button>
					);
					return tip ? (
						<Tooltip key={String(option.value)} content={tip}>
							{button}
						</Tooltip>
					) : (
						button
					);
				})}
			</div>
		</TooltipProvider>
	);
}

/**
 * The named levels that replace a slider for a value whose number means nothing to a user.
 * Screen Studio's rule: a style is chosen by what it looks like, never by "30.0". Each list
 * holds the default (`DEFAULT_PROJECT_APPEARANCE`) and stays inside `SETTING_BOUNDS`.
 */
const CLICK_BOUNCE_LEVELS = [
	{ value: 0, labelKey: "cursor.bounceNone" },
	{ value: 1, labelKey: "cursor.bounceLight" },
	{ value: 2, labelKey: "cursor.bounceStrong" },
] as const;
const SHADOW_LEVELS = [
	{ value: 0, labelKey: "effects.shadowNone" },
	{ value: 0.3, labelKey: "effects.shadowLight" },
	{ value: 0.6, labelKey: "effects.shadowMedium" },
	{ value: 0.9, labelKey: "effects.shadowStrong" },
] as const;

/** A labelled row of named levels. A stored value between two levels (an older project, a
 *  preset) presses no button, the way a speed outside the row does. */
function namedLevelRow(
	label: string,
	options: ReadonlyArray<{ value: number; label: string }>,
	value: number,
	disabled: boolean,
	onChange: (next: number) => void,
) {
	return (
		<div className={`${styles.field} ${styles.fieldStack}`}>
			<span className={styles.fieldLabel}>{label}</span>
			<ChoiceRow<number>
				label={label}
				options={options}
				value={value}
				disabled={disabled}
				onChange={onChange}
			/>
		</div>
	);
}

/** Le slider commun des panneaux — exporté pour que l'inspecteur V4 s'en serve au lieu de
 *  restyler un `<input type="range">` isolé qui ne ressemblait à rien de l'app. Il porte aussi
 *  la bonne cadence : `onChange` en direct, `onCommit` à la fin du geste. */
export function SliderCell({
	label,
	value,
	min,
	max,
	step = 1,
	decimals = 0,
	suffix = "",
	disabled,
	onChange,
	onCommit,
	// A number with no unit ("30.0" for a cursor size) says nothing a user can act on: the
	// track's position already shows where the value sits.
	showValue = suffix !== "",
	full = false,
	hint,
	defaultValue,
}: {
	label: string;
	value: number;
	min: number;
	max: number;
	step?: number;
	decimals?: number;
	suffix?: string;
	disabled?: boolean;
	onChange: (next: number) => void;
	onCommit?: () => void;
	/** À passer `false` quand le libellé porte déjà la valeur (certaines chaînes i18n
	 *  l'interpolent), sans quoi elle s'affiche deux fois. */
	showValue?: boolean;
	full?: boolean;
	/** Une phrase qui dit ce que la course du slider signifie quand ce n'est pas l'évidence
	 *  (Roundness sous un cadre) : l'infobulle du libellé et du slider. */
	hint?: string;
	/** The value a reset returns to, in the slider's own units. With it, a slider moved off it
	 *  shows a reset button. Not a double-click on the track: its two mouse-ups would each
	 *  commit, leaving intermediate values in the undo history before the reset. */
	defaultValue?: number;
}) {
	const tc = useScopedT("common");
	const pct = Math.max(0, Math.min(100, max > min ? ((value - min) / (max - min)) * 100 : 0));
	// Within a thousandth of a step: a stored value comes back through a unit conversion.
	const modified = defaultValue !== undefined && Math.abs(value - defaultValue) > step / 1000;
	const reset = () => {
		if (!modified || disabled || defaultValue === undefined) return;
		onChange(defaultValue);
		onCommit?.();
	};
	return (
		<div className={`${styles.sliderCell}${full ? ` ${styles.full}` : ""}`}>
			<div className={styles.head}>
				<span className={styles.label} title={hint}>
					{label}
				</span>
				{showValue ? (
					<span className={styles.val}>
						{value.toFixed(decimals)}
						{suffix}
					</span>
				) : null}
				{/* Only once the value has moved: at the default there is nothing to go back to. */}
				{/* Its own provider, like `Toggle`: the slider is also drawn outside a pane. */}
				{modified ? (
					<TooltipProvider>
						<Tooltip content={tc("actions.resetToDefault")}>
							<button
								type="button"
								className={styles.sliderReset}
								aria-label={`${tc("actions.resetToDefault")}: ${label}`}
								disabled={disabled}
								onClick={reset}
							>
								<RotateCcw size={12} aria-hidden="true" />
							</button>
						</Tooltip>
					</TooltipProvider>
				) : null}
			</div>
			{/* The visible label is a <span>, not a <label htmlFor>, so without this the
			    input has no accessible name at all — a screen reader announces "slider",
			    and a test cannot tell two of them apart. That was survivable while a pane
			    held one slider; the webcam framing row makes it four. */}
			<input
				aria-label={label}
				type="range"
				min={min}
				max={max}
				step={step}
				value={value}
				disabled={disabled}
				title={hint}
				style={{ "--slider-pct": `${pct}%` } as CSSProperties}
				onChange={(e) => onChange(Number(e.target.value))}
				// A mouse released off the slider needs nothing more: the browser captures a range
				// drag, so its mouseup still lands here. A touch the system cancels ends it too.
				onMouseUp={onCommit}
				onTouchEnd={onCommit}
				onTouchCancel={onCommit}
				onKeyUp={onCommit}
			/>
		</div>
	);
}

// legacy color wheel / hue track styling was a cosmetic placeholder —
// the active BackgroundColorTab uses real pickers (color input + hex text) so
// the static style helpers are no longer needed.
