import { Pause, Play } from "lucide-react";
import {
	type MouseEvent as ReactMouseEvent,
	useCallback,
	useEffect,
	useMemo,
	useState,
} from "react";
import {
	ContextMenu,
	type ContextMenuEntryInput,
	useContextMenu,
} from "@/components/ui/context-menu";
import type { CameraFullscreenRegion, ZoomFocus } from "@/components/video-editor/types";
import { useScopedT } from "@/contexts/I18nContext";
import type {
	AxcutAnnotationRegion,
	AxcutAudioTrack,
	AxcutClip,
	AxcutTranscript,
	AxcutTrimRange,
	AxcutZoomRegion,
} from "@/lib/ai-edition/schema";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import type { SpeedRegion } from "@/lib/ai-edition/timeline/speed";
import { menuIcon, projectFileEntries, sourceFileEntries } from "@/lib/contextMenuActions";
import { EditorEmptyState } from "./EditorEmptyState";
import styles from "./NewEditorShell.module.css";
import { PreviewCanvas } from "./PreviewCanvas";
import { PreviewErrorCard } from "./PreviewErrorCard";
import type { VideoSource } from "./VirtualPreview";

type BlurData = NonNullable<AxcutAnnotationRegion["blurData"]>;

interface PreviewProps {
	hasProject: boolean;
	/** Handed to the empty state, whose first action becomes "Record your screen". */
	onRecord?: () => void;
	hasAsset: boolean;
	videoSources: VideoSource[];
	/** `document.project.primaryAssetId`, when the project has one. Read only while
	 *  the timeline is empty — see `previewSources`. */
	primaryAssetId?: string;
	/** Imported audio tracks and the (unfiltered) asset URLs they resolve to
	 *  (issue #350). Passed straight through to VirtualPreview — unlike the video
	 *  `previewSources` below, these are NOT narrowed to clip-referenced assets,
	 *  since an audio track has no clip. */
	audioTracks?: AxcutAudioTrack[];
	audioSources?: VideoSource[];
	clips: AxcutClip[];
	zoomRegions?: AxcutZoomRegion[];
	speedRegions?: SpeedRegion[];
	playUneditedTimeline?: boolean;
	cameraFullscreenRegions?: CameraFullscreenRegion[];
	trimRanges?: AxcutTrimRange[];
	transcripts?: AxcutTranscript[];
	selectedZoomRegionId?: string | null;
	onZoomFocusChange?: (id: string, focus: ZoomFocus) => void;
	onZoomFocusCommit?: () => void;
	annotationRegions?: AxcutAnnotationRegion[];
	selectedAnnotationId?: string | null;
	onSelectAnnotation?: (id: string) => void;
	onAnnotationChange?: (id: string, patch: Partial<AxcutAnnotationRegion>) => void;
	onAnnotationBlurDataChange?: (id: string, blurData: BlurData) => void;
	onAnnotationCommit?: () => void;
	seekTarget: { timeSec: number; requestId: number; preservePlayback?: boolean } | null;
	onTimeChange: (sec: number) => void;
	onSeek: (sec: number) => void;
	onLoadedMetadata: (sec: number, assetId: string) => void;
	onVideoElement: (el: HTMLVideoElement | null) => void;
	cancelPendingPlaybackRef?: React.MutableRefObject<(() => void) | null>;
	// ponytail: the transport bar (play/pause, prev/next, loop, scrub) moved
	// into the timeline header (Bottombar), so playback state now lives in
	// the parent shell — Preview only needs `playing` to report it on the
	// data-is-playing test attribute.
	playing: boolean;
	/** Starts or pauses playback, for the right-click menu. */
	onTogglePlay?: () => void;
	/** Live formatted shortcut shown beside Play/Pause in the right-click menu. */
	playShortcut?: string;
	/** WAI-ARIA 1.2 `aria-keyshortcuts` value for Play/Pause. */
	playAriaShortcut?: string;
}

export function Preview({
	hasProject,
	onRecord,
	hasAsset,
	videoSources,
	primaryAssetId,
	audioTracks = [],
	audioSources = [],
	clips,
	zoomRegions,
	speedRegions,
	playUneditedTimeline,
	cameraFullscreenRegions,
	trimRanges,
	transcripts,
	selectedZoomRegionId,
	onZoomFocusChange,
	onZoomFocusCommit,
	annotationRegions,
	selectedAnnotationId,
	onSelectAnnotation,
	onAnnotationChange,
	onAnnotationBlurDataChange,
	onAnnotationCommit,
	seekTarget,
	onTimeChange,
	onSeek,
	onLoadedMetadata,
	onVideoElement,
	cancelPendingPlaybackRef,
	playing,
	onTogglePlay,
	playShortcut,
	playAriaShortcut,
}: PreviewProps) {
	const te = useScopedT("editor");
	// Subscribed HERE rather than passed down from NewEditorShell: the playhead is
	// rewritten every animation frame during playback, and reading it in the shell
	// re-rendered the whole editor (timeline included) once per frame — see
	// NativePlaybackSync in NewEditorShell.tsx. The preview subtree genuinely has to
	// re-render at that rate (annotations, captions, crop, Full Camera all animate
	// against it); the timeline does not.
	const currentTimeSec = useProjectStore((s) => s.currentTimeSec);
	// ponytail: the preview follows the TIMELINE, not the raw asset list. A
	// document can hold an asset no clip references — an import whose file was
	// later moved or deleted, or one left behind when its clip was removed — and
	// handing the asset list straight to the canvas made `videoSources[0]` (the
	// source VirtualPreview mounts first) that dead asset: its <video> errored,
	// and the whole preview collapsed to the empty state while every clip on the
	// timeline was perfectly playable. (A media error no longer collapses
	// anything — see below — but mounting an asset nothing references is still
	// the wrong source to put the decode clock on.)
	// Ordered by timeline position, so the first source mounted is the one the
	// playhead actually needs at 0:00.
	// The fallback is load-bearing: the first clip of a fresh import is minted
	// from the <video>'s own loadedmetadata (NewEditorShell.handleLoadedMetadata),
	// so with a still-empty timeline the asset has to be mounted before anything
	// references it.
	const previewSources = useMemo(() => {
		const referenced: VideoSource[] = [];
		for (const clip of [...clips].sort((a, b) => a.timelineStartSec - b.timelineStartSec)) {
			if (referenced.some((source) => source.id === clip.assetId)) continue;
			const source = videoSources.find((s) => s.id === clip.assetId);
			if (source) referenced.push(source);
		}
		if (referenced.length > 0) return referenced;
		// Empty timeline: mount the asset the seed is minted FOR, not whichever asset
		// happens to sort first. `handleLoadedMetadata` sizes that first clip against
		// `primaryAssetId ?? assets[0]` and ignores an event from any other asset, and
		// only ONE source is ever mounted (`videoSources[sourceIndex]` in
		// VirtualPreview, index 0 while nothing on the timeline moves it) — so mounting
		// a non-primary asset here fires an event nothing acts on and the timeline
		// stays empty for good. A project whose first import was audio is exactly that
		// case: audio never claims the empty primary slot (document-service.addAsset),
		// so `assets[0]` is the audio and the primary is the video added after it.
		// `videoSources` mirrors `document.assets` in order, so index 0 is the same
		// `assets[0]` the seed itself falls back to.
		const primary = primaryAssetId
			? videoSources.find((source) => source.id === primaryAssetId)
			: videoSources[0];
		return primary ? [primary] : videoSources;
	}, [clips, videoSources, primaryAssetId]);

	// ponytail: a media failure used to fall through to `EditorEmptyState`, and
	// that is issue #395: ONE `error` event on the hidden <video> — including the
	// MEDIA_ERR_ABORTED every cross-asset clip boundary produces by design —
	// latched an id into a list that nothing short of a remount could clear, and
	// the editor told a user whose project was perfectly intact to "add a video to
	// get started". Ctrl+R or a trip through the Rec/Media stage was the only way
	// back, because both unmount this component.
	//
	// Two things replace it. VirtualPreview now classifies the error and reloads
	// the source itself, so a transient decode/network blip never reaches here at
	// all. What does reach here is a source that gave up after those retries, and
	// it is shown as a card OVER the still-mounted canvas — which goes on painting
	// the last good frame, because the pixels come from the native compositor and
	// the <video> is only a decode clock (see PreviewCanvas's header comment). The
	// empty state is left answering exactly one question: is there anything in
	// this project to show?
	//
	// One failure slot rather than a set: only ever ONE source is mounted
	// (VirtualPreview indexes into `videoSources`), so the failure being reported
	// is always the one the playhead needs, and any source reporting healthy means
	// the mounted one is.
	const [failure, setFailure] = useState<{ assetId: string; detail: string } | null>(null);
	const [retryToken, setRetryToken] = useState(0);
	// Dropped only when the FAILED asset itself leaves the timeline — not
	// whenever the source list changes shape. Appending a replacement recording
	// (which is the advice the card gives) grows the list without touching the
	// dead <video>: it is not remounted, nothing re-fires `error`, and clearing
	// here would take the card and its Retry button away from a stage that is
	// still frozen. A same-id source whose URL changed does re-run the load
	// algorithm, and the resulting recovery clears the failure on its own.
	const sourceKey = previewSources.map((source) => `${source.id}::${source.src}`).join("|");
	// biome-ignore lint/correctness/useExhaustiveDependencies: keyed on the source list's identity, read through previewSources
	useEffect(() => {
		setFailure((prev) =>
			prev && !previewSources.some((source) => source.id === prev.assetId) ? null : prev,
		);
	}, [sourceKey]);
	const handleVideoError = useCallback((assetId: string, detail: string) => {
		setFailure({ assetId, detail });
	}, []);
	// The reported asset id is deliberately ignored. Exactly one source is mounted
	// at a time (`videoSources[sourceIndex]` in VirtualPreview), and it is always
	// the one the playhead needs — so ANY source reporting healthy means the stage
	// is showing a real picture, whichever asset it belongs to. Matching the id
	// against the failed one instead would keep "Preview stopped" pinned over a
	// clip that is playing perfectly, until the user happened to scrub back to the
	// dead one: a card outliving its failure, which is the latch of #395 again in
	// a quieter form. Moving back onto the dead asset remounts it and earns a
	// fresh retry cycle, so the card returns on its own if it should.
	// Fires on every canplay, so on every seek: `setFailure(null)` against an
	// already-null state is a React bail-out, and the healthy path costs nothing.
	const handleVideoRecovered = useCallback(() => {
		setFailure((prev) => (prev === null ? prev : null));
	}, []);
	const handleRetry = useCallback(() => {
		setFailure(null);
		setRetryToken((token) => token + 1);
	}, []);

	const projectId = useProjectStore((s) => s.projectId);
	// The file the playhead is on is the one the menu's file actions are about. Read when the
	// menu opens, so a menu left open does not follow the playhead to another clip.
	const fileMenu = useContextMenu<{ assetId: string | null; projectId: string | null }>();
	useEffect(() => {
		if (!fileMenu.state) return;
		if (!hasProject || !hasAsset || fileMenu.state.data.projectId !== projectId) {
			fileMenu.close();
		}
	}, [fileMenu.state, fileMenu.close, hasProject, hasAsset, projectId]);
	const openFileMenu = (event: ReactMouseEvent) => {
		const state = useProjectStore.getState();
		const clip =
			clips.find(
				(c) =>
					state.currentTimeSec >= c.timelineStartSec && state.currentTimeSec < c.timelineEndSec,
			) ??
			[...clips]
				.reverse()
				.find(
					(c) =>
						state.currentTimeSec >= c.timelineStartSec && state.currentTimeSec <= c.timelineEndSec,
				) ??
			clips[0];
		fileMenu.openAt(event, {
			assetId: clip?.assetId ?? primaryAssetId ?? state.document?.assets[0]?.id ?? null,
			projectId: state.projectId,
		});
	};
	const fileMenuEntries = (
		assetId: string | null,
		menuProjectId: string | null,
	): ContextMenuEntryInput[] => {
		const state = useProjectStore.getState();
		const asset =
			state.projectId === menuProjectId
				? state.document?.assets.find((a) => a.id === assetId)
				: undefined;
		return [
			onTogglePlay && {
				id: "toggle-play",
				label: playing ? te("contextMenu.pause") : te("contextMenu.play"),
				icon: menuIcon(playing ? Pause : Play),
				shortcut: playShortcut,
				ariaKeyShortcuts: playAriaShortcut,
				onSelect: onTogglePlay,
			},
			{ type: "separator", id: "separator-source" },
			...sourceFileEntries({
				filePath: asset?.originalPath,
				webcamPath: asset?.cameraTrack?.sourcePath,
				t: te,
			}),
			{ type: "separator", id: "separator-project" },
			...projectFileEntries(menuProjectId, te),
		];
	};

	return (
		<section
			className={styles.previewWrap}
			aria-label={te("preview.videoPreview")}
			data-testid="preview"
			data-current-time-sec={currentTimeSec.toFixed(3)}
			data-is-playing={playing ? "true" : "false"}
			onContextMenu={hasProject && hasAsset ? openFileMenu : undefined}
		>
			{hasProject && hasAsset && previewSources.length > 0 ? (
				<>
					<PreviewCanvas
						videoSources={previewSources}
						audioTracks={audioTracks}
						audioSources={audioSources}
						clips={clips}
						zoomRegions={zoomRegions}
						speedRegions={speedRegions}
						playUneditedTimeline={playUneditedTimeline}
						cameraFullscreenRegions={cameraFullscreenRegions}
						trimRanges={trimRanges}
						transcripts={transcripts}
						selectedZoomRegionId={selectedZoomRegionId}
						onZoomFocusChange={onZoomFocusChange}
						onZoomFocusCommit={onZoomFocusCommit}
						annotationRegions={annotationRegions}
						selectedAnnotationId={selectedAnnotationId}
						onSelectAnnotation={onSelectAnnotation}
						onAnnotationChange={onAnnotationChange}
						onAnnotationBlurDataChange={onAnnotationBlurDataChange}
						onAnnotationCommit={onAnnotationCommit}
						seekTarget={seekTarget}
						onTimeChange={onTimeChange}
						onSeek={onSeek}
						onLoadedMetadata={onLoadedMetadata}
						onVideoElement={onVideoElement}
						cancelPendingPlaybackRef={cancelPendingPlaybackRef}
						currentTimeSec={currentTimeSec}
						onVideoError={handleVideoError}
						onVideoRecovered={handleVideoRecovered}
						retryToken={retryToken}
					/>
					{/* Sibling of the canvas, inside `.previewWrap` (already
					    position: relative) — NOT inside VirtualPreview's `.videoFrame`,
					    which carries the live zoom transform and would translate the
					    Retry button off the stage at high zoom. */}
					{failure ? <PreviewErrorCard detail={failure.detail} onRetry={handleRetry} /> : null}
				</>
			) : (
				<EditorEmptyState hasProject={hasProject} onRecord={onRecord} />
			)}
			{fileMenu.state && hasProject && hasAsset && fileMenu.state.data.projectId === projectId ? (
				<ContextMenu
					x={fileMenu.state.x}
					y={fileMenu.state.y}
					entries={fileMenuEntries(fileMenu.state.data.assetId, fileMenu.state.data.projectId)}
					onClose={fileMenu.close}
				/>
			) : null}
		</section>
	);
}
