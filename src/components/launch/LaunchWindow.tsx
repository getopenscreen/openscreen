import {
	type ReactNode,
	useCallback,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { createPortal } from "react-dom";
import { useI18n, useScopedT } from "@/contexts/I18nContext";
import { getAvailableLocales, getLocaleName } from "@/i18n/loader";
import { offersEditableCursor } from "@/lib/editableCursorAvailability";
import { canTurnMicrophoneOn } from "@/lib/microphoneAvailability";
import { loadUserPreferences, saveUserPreferences } from "@/lib/userPreferences";
import { nativeBridgeClient } from "@/native";
import { canRecordMicrophone, getPlatform } from "@/utils/platformUtils";
import { type CameraDevice } from "../../hooks/useCameraDevices";
import { useCameraHudSync } from "../../hooks/useCameraHudSync";
import { useFloatingCameraPreview } from "../../hooks/useFloatingCameraPreview";
import {
	isPlaceholderMicrophoneLabel,
	type MicrophoneDevice,
	useMicrophoneDevices,
} from "../../hooks/useMicrophoneDevices";
import { usePortalOwnsSource } from "../../hooks/usePortalOwnsSource";
import { useRememberedSourceName } from "../../hooks/useRememberedSourceName";
import { useScreenRecorder } from "../../hooks/useScreenRecorder";
import { useUpdateBadge } from "../../hooks/useUpdateBadge";
import type { WebcamQualityId } from "../../hooks/webcamCaptureTarget";
import { requestCameraAccess } from "../../lib/requestCameraAccess";
import { Toaster } from "../ui/sonner";
import {
	HudCameraButton,
	HudCameraPreviewButton,
	HudCursorButton,
	HudDivider,
	HudDragHandle,
	HudLanguageButton,
	HudLanguageMenu,
	HudLayoutProvider,
	HudMicButton,
	HudNotesButton,
	HudNotice,
	HudRecordButton,
	HudRecordingControls,
	HudSettingsButton,
	HudSourceButton,
	HudStudioButton,
	HudSystemAudioButton,
	HudTrayLayoutButton,
	HudUpdateButton,
	HudWindowControls,
} from "./HudControls";
import { HudDeviceSettings, type HudDeviceSettingsLabels } from "./HudDeviceSettings";
import {
	addHudToastsToStack,
	computeHudAvailableHeight,
	computeHudBarMaxHeight,
	computeHudModalMaxHeight,
	computeHudPopoverMaxHeight,
	computeHudToastBottom,
	computeHudToastsHeight,
	computeHudWindowSize,
	HUD_BAR_BOTTOM,
	HUD_POPOVER_GAP,
	HUD_STACK_GAP,
	HUD_TOOLTIP_STACK_HEIGHT,
	hudGrowthReserve,
} from "./hudGeometry";
import styles from "./LaunchWindow.module.css";

// Locale list is computed once at module load; keeping the reference stable lets
// the language menu sit behind a memo boundary.
const AVAILABLE_LOCALES = getAvailableLocales();

// Used only when the renderer can't see a real display (tests, headless).
const FALLBACK_SCREEN_HEIGHT = 1080;

/**
 * Work-area height of the display, which is what the HUD's vertical budget is
 * really bounded by (less what Wayland never reports: see computeHudAvailableHeight).
 * Deliberately NOT `window.innerHeight`: the overlay window's own height is the
 * value this measurement feeds back into, and reading it here is exactly what used
 * to close the resize feedback loop.
 */
function getAvailableScreenHeight(): number {
	const screen = typeof window === "undefined" ? undefined : window.screen;
	const available = screen ? computeHudAvailableHeight(screen, getPlatform()) : 0;
	return available > 0 ? available : FALLBACK_SCREEN_HEIGHT;
}

function hudBarMaxHeightCss(): string {
	return `${computeHudBarMaxHeight(getAvailableScreenHeight())}px`;
}

/** Launches the floating recording HUD and its recorder controls. */
export function LaunchWindow({ isCompactHud = false }: { isCompactHud?: boolean }) {
	const t = useScopedT("launch");
	// The update-check label is shared with the app menu and the tray, which read it from
	// `common`. A second copy under `launch` drifted from it in en and ar before it ever shipped.
	const tCommon = useScopedT("common");
	// The microphone check's toast is worded where the camera check's is: in `editor`.
	const tEditor = useScopedT("editor");
	const tShortcuts = useScopedT("shortcuts");
	const updateBadge = useUpdateBadge();
	const applyUpdate = useCallback(() => {
		void window.electronAPI?.applyUpdate?.().catch(() => {
			// The main process logs and reports its own failures.
		});
	}, []);
	const {
		locale,
		setLocale,
		systemLocaleSuggestion,
		acceptSystemLocaleSuggestion,
		dismissSystemLocaleSuggestion,
		resolveSystemLocaleSuggestion,
	} = useI18n();
	const suggestedLanguageName = systemLocaleSuggestion ? getLocaleName(systemLocaleSuggestion) : "";
	const activeLanguageLabel = getLocaleName(locale).split(/\s+/)[0] || locale.toUpperCase();
	// Short code shown on the button itself (matches the design's "EN"/"FR"
	// treatment) — activeLanguageLabel (the language's own name) goes into the
	// tooltip/aria-label sentence ("Language: Deutsch").
	const languageCode = locale.split("-")[0].toUpperCase();

	const {
		webcamPreviewStream,
		recording,
		paused,
		saving,
		countdownActive = false,
		elapsedSeconds,
		toggleRecording,
		startRecordingWithCountdown,
		togglePaused,
		pauseRecording,
		resumeRecording,
		stopActiveRecording,
		canPauseRecording,
		restartRecording,
		cancelRecording,
		microphoneEnabled,
		setMicrophoneEnabled,
		microphoneDeviceId,
		setMicrophoneDeviceId,
		microphoneDeviceName,
		setMicrophoneDeviceName,
		systemAudioEnabled,
		setSystemAudioEnabled,
		webcamEnabled,
		setWebcamEnabled,
		webcamDeviceId,
		setWebcamDeviceId,
		webcamQuality,
		setWebcamQuality,
		webcamDeviceName,
		setWebcamDeviceName,
		cursorCaptureMode,
		setCursorCaptureMode,
		presenterOverlay,
		softwareEncoderFallbackNoticeVisible,
		dismissSoftwareEncoderFallbackNotice,
		recordingPrefsLoaded,
	} = useScreenRecorder();

	// Choosing a device and switching one on are deliberately separate concerns.
	const cameraPreview = useFloatingCameraPreview(
		webcamPreviewStream,
		webcamEnabled && !saving,
		recording && getPlatform() === "win32",
	);
	const cameraPreviewShown =
		webcamEnabled && !saving && cameraPreview.available && cameraPreview.visible;

	// The mic and camera buttons are plain on/off toggles that use whatever device
	// is currently selected (the system default until the user says otherwise);
	// picking a different device — and checking it actually works — happens in the
	// settings panel. Overloading one button with both jobs is what made turning a
	// camera on take two clicks.
	const [deviceSettingsHost, setDeviceSettingsHost] = useState<Window | "inline" | null>(null);
	const [isLanguageMenuOpen, setIsLanguageMenuOpen] = useState(false);
	const [nativeLanguageMenuOpen, setNativeLanguageMenuOpen] = useState(false);
	const [notificationWindow, setNotificationWindow] = useState<Window | null>(null);
	const detachedNotificationsRef = useRef<HTMLDivElement | null>(null);
	const [trayLayout, setTrayLayout] = useState<"horizontal" | "vertical">(
		() => loadUserPreferences().trayLayout,
	);
	// False until the platform, and on macOS and Linux the native helper, have answered: the
	// cursor toggle is only shown once it is known to change something.
	const [supportsCursorModeToggle, setSupportsCursorModeToggle] = useState(false);
	const [isLinuxHud, setIsLinuxHud] = useState(false);
	// The running version, and whether this copy may offer an update check at all — a
	// Store/Flathub/Snap/Nix install is kept current by its package manager and is offered
	// nothing (electron/install-channel.ts). Asked once: neither answer changes while the app
	// runs, and the HUD is rebuilt for every recording anyway.
	const [appInfo, setAppInfo] = useState<{ version: string; canCheckForUpdates: boolean } | null>(
		null,
	);
	const [isCheckingForUpdates, setIsCheckingForUpdates] = useState(false);
	/**
	 * Narrower than [`isLinuxHud`] on purpose: without the helper the recorder
	 * falls back to Chromium's capture, which DOES take a source id, so the
	 * in-app picker has to stay for that case.
	 */
	const portalOwnsSource = usePortalOwnsSource();

	const isVertical = trayLayout === "vertical";
	const hudLayout = useMemo(
		() => ({ vertical: isVertical, nativeTooltips: isCompactHud }),
		[isCompactHud, isVertical],
	);
	const isDeviceSettingsOpen = deviceSettingsHost !== null;
	const settingsPopup = deviceSettingsHost === "inline" ? null : deviceSettingsHost;
	const isPopoverOpen = isLanguageMenuOpen || isDeviceSettingsOpen;
	const controlsLocked = recording || saving;

	const settingsTriggerRef = useRef<HTMLButtonElement | null>(null);
	const languageTriggerRef = useRef<HTMLButtonElement | null>(null);
	const hudAnchorRef = useRef<HTMLDivElement | null>(null);
	const hudBarRef = useRef<HTMLDivElement | null>(null);
	const popoverRef = useRef<HTMLDivElement | null>(null);
	const hudNoticesRef = useRef<HTMLDivElement | null>(null);
	const hudToasterRef = useRef<HTMLDivElement | null>(null);
	// Height of the toasts on screen (0 when none), and where they sit: see the toaster at the
	// end of the render.
	const hudToastsHeightRef = useRef(0);
	const [hudToastBottom, setHudToastBottom] = useState(() => computeHudToastBottom(0));

	// The camera list is enumerated from mount rather than on first open. It costs
	// one enumerateDevices() call and means the picker renders its final content
	// on its very first frame, and that `webcamDeviceId` is already the default
	// device when the button is clicked — so enabling the camera acquires the
	// right stream once instead of acquiring the default and then re-acquiring.
	//
	// Passing `webcamDeviceId` as the preferred device is what keeps the pick the
	// user made in the editor's Rec stage: this window is destroyed and rebuilt
	// for every recording, so the enumeration default would otherwise revert the
	// camera to whatever the OS lists first on each take. Write-back waits for
	// persisted prefs so an enumeration default cannot overwrite a late cam2.
	const {
		devices: cameraDevices,
		selectedDeviceId: selectedCameraId,
		setSelectedDeviceId: setSelectedCameraId,
		isLoading: isCameraDevicesLoading,
		isReady: cameraDevicesReady,
		error: cameraDevicesError,
	} = useCameraHudSync({
		webcamDeviceId,
		webcamDeviceName,
		recordingPrefsLoaded,
		setWebcamDeviceId,
		setWebcamDeviceName,
	});
	// macOS 13 and 14 cannot record the microphone (#700): no button, no picker, no meter.
	const microphoneOffered = canRecordMicrophone();
	// The microphone list stays lazy: enumerating it asks for mic permission,
	// which would light the OS "in use" indicator just for opening the HUD.
	const {
		devices: micDevices,
		selectedDeviceId: selectedMicId,
		setSelectedDeviceId: setSelectedMicId,
		isReady: micDevicesReady,
	} = useMicrophoneDevices(
		microphoneOffered && (microphoneEnabled || isDeviceSettingsOpen),
		microphoneDeviceId,
		microphoneDeviceName,
	);

	useEffect(() => {
		if (selectedMicId && selectedMicId !== "default") {
			setMicrophoneDeviceId(selectedMicId);
			const liveLabel = micDevices.find((d) => d.deviceId === selectedMicId)?.label;
			if (liveLabel && !isPlaceholderMicrophoneLabel(liveLabel, selectedMicId)) {
				setMicrophoneDeviceName(liveLabel);
			}
		} else if (micDevicesReady) {
			setMicrophoneDeviceId(undefined);
			setMicrophoneDeviceName(undefined);
		}
	}, [selectedMicId, micDevices, micDevicesReady, setMicrophoneDeviceId, setMicrophoneDeviceName]);

	useEffect(() => {
		let cancelled = false;
		nativeBridgeClient.system
			.getPlatform()
			.then((platform) => {
				if (!cancelled) {
					// Every platform with a native capture helper that can honour the
					// choice, which is now all three. Windows passes `captureCursor`
					// to wgc-capture, macOS passes `hideSystemCursor` to the
					// ScreenCaptureKit helper, and Linux passes `cursorMode` to the
					// PipeWire helper, which asks the ScreenCast portal for METADATA
					// or EMBEDDED. All three genuinely omit the system cursor from
					// the pixels.
					//
					// Linux was excluded here until the helper existed, and the
					// reason is worth keeping: capture went through Chromium, and
					// Chromium offers NO way to suppress the cursor.
					// `DesktopCaptureDevice::Create` wraps every capturer in a
					// `DesktopAndCursorComposer` unconditionally; on Linux WebRTC
					// asks the portal for METADATA mode and then paints the cursor
					// back in itself. So the toggle would have switched the editor's
					// overlay on without changing the pixels — which is exactly how
					// you get two cursors. Verified against a real recording at the
					// time. The helper is what makes the control mean something,
					// because it owns the video and never asks WebRTC for anything.
					setIsLinuxHud(platform === "linux");
					// Without its native helper, macOS or Linux records through the browser, which
					// always bakes in the system cursor: an option that changes nothing is not
					// shown, so the toggle waits for the helper's answer, and a failed answer keeps
					// it hidden. The editor's Record mode asks the same question, in one place.
					void offersEditableCursor(platform, window.electronAPI).then((offered) => {
						if (!cancelled) setSupportsCursorModeToggle(offered);
					});
				}
			})
			.catch(() => {
				if (!cancelled) {
					setSupportsCursorModeToggle(false);
					setIsLinuxHud(false);
				}
			});

		return () => {
			cancelled = true;
		};
	}, []);

	useEffect(() => {
		const getAppInfo = window.electronAPI?.getAppInfo;
		if (!getAppInfo) return;
		let cancelled = false;
		getAppInfo()
			.then((info) => {
				if (!cancelled) setAppInfo(info);
			})
			.catch((error) => {
				// Leaves the About block out entirely rather than showing "Version undefined".
				console.warn("Failed to read app info:", error);
			});
		return () => {
			cancelled = true;
		};
	}, []);

	const handleCheckForUpdates = useCallback(() => {
		const checkForUpdates = window.electronAPI?.checkForUpdates;
		if (!checkForUpdates) return;
		setIsCheckingForUpdates(true);
		// Resolves on the verdict, not on the dialogs it leads to — the main process owns
		// those, and a download the user approves must not leave this button spinning.
		checkForUpdates()
			.catch((error) => {
				console.error("Update check failed:", error);
			})
			.finally(() => {
				setIsCheckingForUpdates(false);
			});
	}, []);

	useEffect(() => {
		if (!import.meta.env.DEV) {
			return;
		}

		void requestCameraAccess().catch((error) => {
			console.warn("Failed to trigger camera access request during development:", error);
		});
	}, []);

	// One dismiss handler for both floating surfaces — they're mutually exclusive,
	// so a single pointerdown/Escape/blur listener covers the pair instead of two.
	const closeDeviceSettings = useCallback(() => {
		setDeviceSettingsHost(null);
		if (settingsPopup && !settingsPopup.closed) settingsPopup.close();
	}, [settingsPopup]);
	const closePopovers = useCallback(() => {
		closeDeviceSettings();
		setIsLanguageMenuOpen(false);
	}, [closeDeviceSettings]);

	useEffect(() => {
		if (!isPopoverOpen || isCompactHud) return;

		const handlePointerDown = (event: PointerEvent) => {
			const target = event.target as Node;
			const insideTrigger =
				settingsTriggerRef.current?.contains(target) ||
				languageTriggerRef.current?.contains(target);
			if (!insideTrigger && !popoverRef.current?.contains(target)) {
				closePopovers();
			}
		};

		const handleEscape = (event: KeyboardEvent) => {
			if (event.key === "Escape") {
				// Back to the control that opened it, as the editor's menus do: with focus inside
				// the popover, unmounting it would drop focus to <body>.
				(isLanguageMenuOpen ? languageTriggerRef : settingsTriggerRef).current?.focus();
				closePopovers();
			}
		};

		window.addEventListener("pointerdown", handlePointerDown);
		window.addEventListener("keydown", handleEscape);
		// The third dismiss path, and the one that made issue #435: the HUD's native
		// window is only 904x698, so a click anywhere else on screen reaches this
		// renderer as nothing at all — no pointerdown to hit-test — while still taking
		// keyboard focus away. Escape is then undeliverable here, and the popover was
		// stuck open until the trigger was found again. `blur` is the one signal that
		// crosses, so it closes the pair; after this the "popover open in a window
		// that has no focus" state simply doesn't exist. Bubble phase on purpose:
		// element blur doesn't bubble, so this only ever fires for the window itself
		// and never when focus moves between the menu's own buttons.
		window.addEventListener("blur", closePopovers);

		return () => {
			window.removeEventListener("pointerdown", handlePointerDown);
			window.removeEventListener("keydown", handleEscape);
			window.removeEventListener("blur", closePopovers);
		};
	}, [closePopovers, isCompactHud, isPopoverOpen, isLanguageMenuOpen]);

	// ---------------------------------------------------------------------------
	// Overlay window sizing
	//
	// The renderer owns the overlay window's size, so a naive "measure what's on
	// screen and grow to fit" is a feedback loop: the resize changes the viewport,
	// viewport-sized boxes re-layout, the observer fires again. That loop is what
	// made the HUD flicker and jump the first few times each popover was opened.
	//
	// Two rules break it, and both live here:
	//   1. On macOS and Windows, only the bar is measured. Everything floating
	//      above it has a fixed width and a capped height, so its space is
	//      *reserved* from the first frame — opening a popover costs zero native
	//      resizes. Linux sizes to the visible stack instead. On Wayland the
	//      compact bar keeps device settings and the language menu outside
	//      that stack, so opening either does not resize the toolbar.
	//   2. No measured box may be sized against the viewport. Caps come from
	//      screen.availHeight (which a window resize can't change) and are pushed
	//      down as CSS custom properties.
	// ---------------------------------------------------------------------------
	const hudAllocatedSizeRef = useRef({ width: 0, height: 0, orientation: trayLayout });
	// Last stack rect sent to the main process, so a measurement that changed nothing
	// costs no IPC.
	const lastSentHudContentRef = useRef<{
		x: number;
		y: number;
		width: number;
		height: number;
	} | null>(null);
	const isDraggingHudRef = useRef(false);

	useLayoutEffect(() => {
		const anchor = hudAnchorRef.current;
		if (!anchor) return;
		anchor.style.setProperty("--hud-bar-bottom", `${HUD_BAR_BOTTOM}px`);
		anchor.style.setProperty("--hud-popover-gap", `${HUD_POPOVER_GAP}px`);
		anchor.style.setProperty("--hud-stack-gap", `${HUD_STACK_GAP}px`);
		anchor.style.setProperty("--hud-bar-max-h", hudBarMaxHeightCss());
	}, []);

	const measureHudSize = useCallback(() => {
		const barEl = hudBarRef.current;
		if (!barEl || !window.electronAPI?.setHudOverlaySize) return;
		// While the user is dragging, a resize would re-anchor the window from its
		// own bounds and fight the position the drag is applying frame by frame.
		// Content is re-measured once the drag ends instead.
		if (isDraggingHudRef.current) return;

		const availableHeight = getAvailableScreenHeight();
		const barRect = barEl.getBoundingClientRect();
		const barWidth = barRect.width || barEl.scrollWidth;
		const barHeight = barRect.height || barEl.scrollHeight;
		const noticeEl = hudNoticesRef.current;
		const noticeHeight = noticeEl
			? noticeEl.getBoundingClientRect().height || noticeEl.scrollHeight
			: 0;

		// The two floating surfaces get their own CSS caps (a 470px-tall language
		// list would look absurd). On Windows and macOS the *window* always reserves
		// room for the taller of them: sizing the reserve to whichever happens to be
		// open would mean the window grows when the panel opens — and since the stack
		// is bottom-anchored, growing upward moves every bit of content down in window
		// coordinates, which the renderer repaints a frame or two after the native
		// resize lands. That gap is visible as position judder. X11 follows the
		// measured stack and can reposition after a resize; Wayland keeps panels
		// in separate windows so opening them doesn't shift the bar.
		const popoverMaxHeight = computeHudPopoverMaxHeight(barHeight, availableHeight);
		const modalMaxHeight = computeHudModalMaxHeight(barHeight, availableHeight);
		const anchorEl = hudAnchorRef.current;
		anchorEl?.style.setProperty("--hud-popover-max-h", `${popoverMaxHeight}px`);
		anchorEl?.style.setProperty("--hud-modal-max-h", `${modalMaxHeight}px`);

		// Measured after the caps above are applied: the anchor is the whole stack,
		// bar plus whatever is open above it, so its height is exactly the content
		// that has to be on screen right now.
		const anchorRect = anchorEl?.getBoundingClientRect();
		const stackRect = anchorRect?.width && anchorRect.height ? anchorRect : barRect;
		const stackHeight = stackRect.height || barHeight;

		const platform = getPlatform();
		const isLinux = platform === "linux";
		const growthReserve = hudGrowthReserve(platform);
		const toastsHeight = hudToastsHeightRef.current;
		const openStackHeight = isLinux
			? Math.max(stackHeight - barHeight, isCompactHud ? 0 : HUD_TOOLTIP_STACK_HEIGHT)
			: undefined;
		const { required, granted } = computeHudWindowSize({
			barWidth,
			barHeight,
			// On Linux the measured stack already contains any notice, so counting the
			// notice again would reserve its height twice.
			noticeHeight: isLinux ? 0 : noticeHeight,
			availableHeight,
			stackMaxHeight: Math.max(popoverMaxHeight, modalMaxHeight),
			openStackHeight,
			toastsHeight,
			compactStackWidth: isCompactHud ? barWidth : undefined,
			growthReserve,
		});

		const allocated = hudAllocatedSizeRef.current;
		// A different orientation is a different shape entirely (wide-short vs
		// narrow-tall), so the previous allocation says nothing useful.
		const orientationChanged = allocated.orientation !== trayLayout;
		// Grow the moment the content stops fitting. On Windows and macOS shrink only
		// once the content has fallen a whole reserve below what was granted — that
		// asymmetry is the hysteresis: the bar can grow into its reserve (recording
		// controls, a longer source name) and back out again without a single native
		// resize, while a one-off bad reading (an unstyled first paint in dev, say)
		// can't leave the overlay permanently oversized. Linux has no reserve to fall
		// back into, so it resizes symmetrically and never keeps dead space.
		const needsResize =
			orientationChanged ||
			required.width > allocated.width ||
			required.height > allocated.height ||
			granted.width + growthReserve < allocated.width ||
			granted.height + growthReserve < allocated.height;

		// The main process keeps this rect on screen, not the window: the window is
		// mostly transparent reserve, and clamping it would strand the bar at the
		// bottom of the screen. It is the whole stack, the bar plus any popover or
		// notice open above it, because those are just as visible as the bar. Rects
		// are already window-relative (the frameless viewport is the whole window),
		// and since the stack is centred and pinned HUD_BAR_BOTTOM above the window's
		// bottom edge (LaunchWindow.module.css), the rect the granted size will
		// produce is computed exactly rather than measured a frame late.
		// Toasts sit above the stack, and they are just as visible: a toast pushed off the top
		// of the screen is an error nobody reads.
		setHudToastBottom(computeHudToastBottom(stackHeight));
		const visible = addHudToastsToStack(
			{ width: stackRect.width || barWidth, height: stackHeight },
			toastsHeight,
		);
		const contentFor = (size: { width: number; height: number }) => ({
			x: (size.width - visible.width) / 2,
			y: size.height - HUD_BAR_BOTTOM - visible.height,
			width: visible.width,
			height: visible.height,
		});
		// Computed from the allocation too, never read off stackRect: right after a
		// resize the observer fires while the old viewport is still laid out, and a
		// measured position would hand the main process a rect from a window it has
		// already replaced — the next flip then anchors on it and walks the bar (#951).
		const currentContent = contentFor(allocated);
		const grantedContent = contentFor(granted);

		if (!needsResize) {
			const last = lastSentHudContentRef.current;
			const contentChanged =
				!last ||
				last.width !== currentContent.width ||
				last.height !== currentContent.height ||
				Math.abs(last.x - currentContent.x) >= 1 ||
				Math.abs(last.y - currentContent.y) >= 1;
			if (!contentChanged) return;
			// No resize, but the stack changed inside the reserve (the bar grew, a
			// popover opened), and the main process must keep it on screen.
			lastSentHudContentRef.current = currentContent;
			window.electronAPI.setHudOverlayContent?.(currentContent);
			return;
		}

		allocated.orientation = trayLayout;
		allocated.width = granted.width;
		allocated.height = granted.height;
		lastSentHudContentRef.current = grantedContent;
		window.electronAPI.setHudOverlaySize(granted.width, granted.height, grantedContent);
	}, [isCompactHud, trayLayout]);

	// One persistent observer; elements wire themselves up via callback refs as
	// they mount/unmount. On Windows and macOS, the bar and the notice column size
	// the window; the anchor only feeds the content rect, so a popover opening
	// costs zero native resizes. On Linux, the anchor height drives window size
	// and content height changes can resize it.
	const hudResizeObserverRef = useRef<ResizeObserver | null>(null);
	useEffect(() => {
		const observer = new ResizeObserver(() => measureHudSize());
		hudResizeObserverRef.current = observer;
		if (hudBarRef.current) observer.observe(hudBarRef.current);
		if (hudNoticesRef.current) observer.observe(hudNoticesRef.current);
		if (hudAnchorRef.current) observer.observe(hudAnchorRef.current);
		measureHudSize();
		return () => {
			observer.disconnect();
			hudResizeObserverRef.current = null;
		};
	}, [measureHudSize]);

	// Toasts come and go inside sonner, which no ResizeObserver here sees: its toasts are
	// absolutely positioned, so nothing around them changes size. What it does change is its
	// own markup: a toast added or marked removed, and the front toast's height it measures
	// and writes on the list. Watch that, and re-measure when the height they take changes.
	useEffect(() => {
		if (!isCompactHud || !window.electronAPI?.setHudNotificationHeight) return;
		let popup: Window | null = null;
		const open = () => {
			popup = window.open("about:blank", "openscreen-hud-notifications", "popup");
			setNotificationWindow(popup);
		};
		const unsubscribe = window.electronAPI.onHudNotificationsClosed?.(open);
		open();
		return () => {
			unsubscribe?.();
			popup?.close();
		};
	}, [isCompactHud]);

	useEffect(() => {
		if (!notificationWindow) return;
		const content = detachedNotificationsRef.current;
		if (!content) return;
		const resize = () => {
			window.electronAPI?.setHudNotificationHeight?.(content.getBoundingClientRect().height);
		};
		const view = notificationWindow as Window & typeof globalThis;
		const Observer = view.ResizeObserver ?? ResizeObserver;
		const observer = new Observer(resize);
		observer.observe(content);
		resize();
		return () => observer.disconnect();
	}, [notificationWindow]);

	useEffect(() => {
		const toaster = hudToasterRef.current;
		if (!toaster) return;
		const onToastsChange = () => {
			const list = toaster.querySelector<HTMLElement>("[data-sonner-toaster]");
			const count = list
				? list.querySelectorAll("[data-sonner-toast]:not([data-removed='true'])").length
				: 0;
			const frontHeight = Number.parseFloat(
				list?.style.getPropertyValue("--front-toast-height") ?? "",
			);
			const height = computeHudToastsHeight(frontHeight, count);
			if (height === hudToastsHeightRef.current) return;
			hudToastsHeightRef.current = height;
			measureHudSize();
		};
		const observer = new MutationObserver(onToastsChange);
		observer.observe(toaster, {
			subtree: true,
			childList: true,
			attributes: true,
			attributeFilter: ["style", "data-removed"],
		});
		onToastsChange();
		return () => observer.disconnect();
	}, [measureHudSize]);

	// Screen-derived caps follow the display the HUD is on: after a drag onto a
	// shorter display, a tall vertical tray would otherwise overflow its work area.
	useEffect(() => {
		const onScreenChange = () => {
			hudAnchorRef.current?.style.setProperty("--hud-bar-max-h", hudBarMaxHeightCss());
			measureHudSize();
		};
		// Chromium's Screen is an EventTarget; TypeScript's DOM lib does not say so yet.
		const hudScreen = window.screen as Screen & Partial<EventTarget>;
		hudScreen.addEventListener?.("change", onScreenChange);
		return () => hudScreen.removeEventListener?.("change", onScreenChange);
	}, [measureHudSize]);

	const observeHudElement = useCallback(
		<T extends HTMLElement>(el: T | null, ref: React.MutableRefObject<T | null>) => {
			const observer = hudResizeObserverRef.current;
			if (ref.current && observer) observer.unobserve(ref.current);
			ref.current = el;
			if (el && observer) observer.observe(el);
			measureHudSize();
		},
		[measureHudSize],
	);
	const setHudBarEl = useCallback(
		(el: HTMLDivElement | null) => observeHudElement(el, hudBarRef),
		[observeHudElement],
	);
	const setHudNoticesEl = useCallback(
		(el: HTMLDivElement | null) => observeHudElement(el, hudNoticesRef),
		[observeHudElement],
	);
	const setPopoverEl = useCallback((el: HTMLDivElement | null) => {
		popoverRef.current = el;
	}, []);

	const hudIgnoreMouseEventsRef = useRef<boolean | undefined>(undefined);
	const setHudMouseEventsEnabled = useCallback(
		(enabled: boolean) => {
			const shouldIgnoreMouseEvents = !enabled && !isLinuxHud;
			if (hudIgnoreMouseEventsRef.current === shouldIgnoreMouseEvents) {
				return;
			}
			hudIgnoreMouseEventsRef.current = shouldIgnoreMouseEvents;
			window.electronAPI?.setHudOverlayIgnoreMouseEvents?.(shouldIgnoreMouseEvents);
		},
		[isLinuxHud],
	);

	useEffect(() => {
		setHudMouseEventsEnabled(false);
		return () => {
			// Through the wrapper, not the bridge under it: the wrapper owns
			// `hudIgnoreMouseEventsRef`, and a raw send here leaves that mirror
			// describing a state the main process has already left. The next run
			// then dedupes against a mirror that is wrong and sends nothing — under
			// StrictMode that is every mount, so the click-through path quietly
			// stops being exercised on the machine it is developed on.
			setHudMouseEventsEnabled(true);
		};
	}, [setHudMouseEventsEnabled]);

	// A popover reaches beyond the bar, and the gap between the two would otherwise
	// flip the window back to click-through mid-travel — so hold the overlay
	// interactive for as long as one is open, and hand control back to the
	// pointer-move tracking once it closes.
	useEffect(() => {
		setHudMouseEventsEnabled(isPopoverOpen);
	}, [isPopoverOpen, setHudMouseEventsEnabled]);

	// The way back out of click-through. Every other route below — pointerenter and
	// pointerdown on the bar, pointermove on the root — needs an event this document
	// stops receiving the moment the window goes input-transparent, which is what left
	// the HUD painted and permanently dead in #266 and again in #385. So the main
	// process samples the OS cursor and pushes it here instead, and the hit test is the
	// one `handleRootPointerMove` already runs, against the same layout: elementFromPoint
	// honours pointer-events, so a point over the transparent reserve resolves to the
	// root and correctly stays click-through.
	//
	// Only ever turns click-through OFF. Turning it back on is the DOM handlers' job,
	// and they are reliable by then — the window is receiving real input again.
	useEffect(() => {
		return window.electronAPI?.onHudOverlayCursor?.((x, y) => {
			if (document.elementFromPoint(x, y)?.closest("[data-hud-interactive='true']")) {
				setHudMouseEventsEnabled(true);
			}
		});
	}, [setHudMouseEventsEnabled]);

	const defaultSourceName = t("sourceSelector.defaultSourceName");
	const [selectedSource, setSelectedSource] = useState(defaultSourceName);
	const [hasSelectedSource, setHasSelectedSource] = useState(false);
	// Names the last pick in Apple's picker until a new one is made. It is only a name:
	// `hasSelectedSource` stays false, so Record still opens the picker first.
	const rememberedSourceName = useRememberedSourceName(hasSelectedSource);
	const recordAfterSourceSelectionRef = useRef(false);

	const applySelectedSource = useCallback(
		(source: ProcessedDesktopSource | null) => {
			if (source) {
				setSelectedSource(source.name);
				setHasSelectedSource(true);
				return;
			}

			setSelectedSource(defaultSourceName);
			setHasSelectedSource(false);
		},
		[defaultSourceName],
	);
	const deviceReadinessRef = useRef({
		recordingPrefsLoaded,
		cameraDevicesReady,
		micDevicesReady,
		microphoneEnabled,
		webcamEnabled,
	});
	const toggleRecordingRef = useRef(toggleRecording);
	const startRecordingWithCountdownRef = useRef(startRecordingWithCountdown);
	const pauseRecordingRef = useRef(pauseRecording);
	const resumeRecordingRef = useRef(resumeRecording);
	const stopActiveRecordingRef = useRef(stopActiveRecording);
	const recordingRef = useRef(recording);
	const savingRef = useRef(saving);
	const countdownActiveRef = useRef(countdownActive);
	const portalOwnsSourceRef = useRef(portalOwnsSource);
	const pendingHotkeyStartRef = useRef(false);
	const sourceSelectionCompletedRef = useRef(false);
	const startGenerationRef = useRef(0);
	const hotkeyStartAwaitingSourceRef = useRef(false);
	const prevRecordingRef = useRef(recording);
	const startWhenDevicesReadyInFlight = useRef<{
		generation: number;
		promise: Promise<void>;
	} | null>(null);
	useLayoutEffect(() => {
		deviceReadinessRef.current = {
			recordingPrefsLoaded,
			cameraDevicesReady,
			micDevicesReady,
			microphoneEnabled,
			webcamEnabled,
		};
		toggleRecordingRef.current = toggleRecording;
		startRecordingWithCountdownRef.current = startRecordingWithCountdown;
		pauseRecordingRef.current = pauseRecording;
		resumeRecordingRef.current = resumeRecording;
		stopActiveRecordingRef.current = stopActiveRecording;
		recordingRef.current = recording;
		savingRef.current = saving;
		countdownActiveRef.current = countdownActive;
		portalOwnsSourceRef.current = portalOwnsSource;
	}, [
		recordingPrefsLoaded,
		cameraDevicesReady,
		micDevicesReady,
		microphoneEnabled,
		webcamEnabled,
		toggleRecording,
		startRecordingWithCountdown,
		pauseRecording,
		resumeRecording,
		stopActiveRecording,
		recording,
		saving,
		countdownActive,
		portalOwnsSource,
	]);

	// Fire the brief on-screen confirmation once a hotkey-initiated recording actually starts.
	useEffect(() => {
		const wasRecording = prevRecordingRef.current;
		prevRecordingRef.current = recording;
		if (!wasRecording && recording && pendingHotkeyStartRef.current) {
			pendingHotkeyStartRef.current = false;
			void window.electronAPI?.showHotkeyNotification?.("started");
		}
	}, [recording]);

	const startWhenDevicesReady = useCallback(
		(mode: "toggle" | "start" = "toggle", explicitGen?: number) => {
			const existing = startWhenDevicesReadyInFlight.current;
			if (
				existing &&
				existing.generation === startGenerationRef.current &&
				(explicitGen === undefined || existing.generation === explicitGen)
			) {
				return existing.promise;
			}
			const gen = explicitGen ?? ++startGenerationRef.current;
			const isCancelled = () => startGenerationRef.current !== gen;
			let settle!: () => void;
			const promise = new Promise<void>((resolve) => {
				settle = resolve;
			});
			const entry = { generation: gen, promise };
			startWhenDevicesReadyInFlight.current = entry;
			void (async () => {
				try {
					for (let attempt = 0; attempt < 100; attempt++) {
						if (isCancelled()) {
							return;
						}
						const ready = deviceReadinessRef.current;
						if (
							ready.recordingPrefsLoaded &&
							(!ready.webcamEnabled || ready.cameraDevicesReady) &&
							(!ready.microphoneEnabled || ready.micDevicesReady)
						) {
							if (isCancelled()) {
								return;
							}
							if (mode === "start") {
								if (startRecordingWithCountdownRef.current) {
									await startRecordingWithCountdownRef.current();
								} else if (!recordingRef.current && !countdownActiveRef.current) {
									toggleRecordingRef.current();
								}
							} else {
								toggleRecordingRef.current();
							}
							return;
						}
						await new Promise((resolve) => setTimeout(resolve, 25));
					}
					if (mode === "start" && !isCancelled()) {
						pendingHotkeyStartRef.current = false;
					}
					console.warn("Recording did not start because device preferences could not be resolved.");
				} finally {
					if (startWhenDevicesReadyInFlight.current === entry) {
						startWhenDevicesReadyInFlight.current = null;
					}
					settle();
				}
			})();
			return promise;
		},
		[],
	);

	// The main process pushes every change through `onSelectedSourceChanged`, so
	// this only needs one read to seed the initial value (plus one on focus, in
	// case a change was missed while this window was gone). The old 500ms poll ran
	// two IPC round-trips a second, forever, for a value that is event-driven.
	useEffect(() => {
		let cancelled = false;

		const refreshSelectedSource = async () => {
			if (!window.electronAPI) {
				return;
			}

			try {
				const source = await window.electronAPI.getSelectedSource();
				if (!cancelled) {
					applySelectedSource(source);
				}
			} catch (error) {
				console.warn("Failed to refresh selected source:", error);
			}
		};

		void refreshSelectedSource();
		window.addEventListener("focus", refreshSelectedSource);

		return () => {
			cancelled = true;
			window.removeEventListener("focus", refreshSelectedSource);
		};
	}, [applySelectedSource]);

	useEffect(() => {
		const cleanupSourceChanged = window.electronAPI?.onSelectedSourceChanged?.((source) => {
			applySelectedSource(source);
			if (!recordAfterSourceSelectionRef.current || recording) {
				return;
			}

			recordAfterSourceSelectionRef.current = false;
			if (pendingHotkeyStartRef.current) {
				sourceSelectionCompletedRef.current = true;
				void startWhenDevicesReady("start", startGenerationRef.current);
			} else {
				void startWhenDevicesReady("toggle", startGenerationRef.current);
			}
		});
		const cleanupSelectorClosed = window.electronAPI?.onSourceSelectorClosed?.(() => {
			recordAfterSourceSelectionRef.current = false;
			if (sourceSelectionCompletedRef.current) {
				// Selecting a source immediately closes the selector window; keep the
				// pending hotkey-start marker so the "started" pill still fires once
				// the countdown/recording begins.
				sourceSelectionCompletedRef.current = false;
				return;
			}
			pendingHotkeyStartRef.current = false;
		});

		return () => {
			cleanupSourceChanged?.();
			cleanupSelectorClosed?.();
		};
	}, [applySelectedSource, recording, startWhenDevicesReady]);

	const openSourceSelector = useCallback(async () => {
		// A missing macOS permission is handled on the main side: it opens the permissions
		// window and answers `screen-access-required`, so there is nothing to retry here.
		if (window.electronAPI) {
			return await window.electronAPI.openSourceSelector();
		}

		return { opened: false, reason: "electron-api-unavailable" };
	}, []);

	const handleRecordButtonClick = useCallback(
		(sourceSelectedOverride?: boolean) => {
			if (saving) {
				return;
			}
			const gen = ++startGenerationRef.current;
			hotkeyStartAwaitingSourceRef.current = false;
			sourceSelectionCompletedRef.current = false;
			pendingHotkeyStartRef.current = false;
			if (recording) {
				toggleRecording();
				return;
			}
			// Linux never detours through the in-app picker: there is nothing for
			// it to select, and waiting for a selection that can never arrive left
			// the record button opening a modal instead of recording.
			const sourceSelected = portalOwnsSource || (sourceSelectedOverride ?? hasSelectedSource);
			if (!sourceSelected && !recording) {
				recordAfterSourceSelectionRef.current = true;
				void openSourceSelector()
					.then((result) => {
						if (startGenerationRef.current !== gen) {
							return;
						}
						if (result.opened) {
							return;
						}
						recordAfterSourceSelectionRef.current = false;
						// The main process is the authority on who owns the choice,
						// and it answers synchronously. `portalOwnsSource` is resolved
						// over IPC, so for a moment after mount it still reads false —
						// and a Record click landing in that window used to open a
						// selector that refused, leaving the click doing nothing at
						// all. Honouring the refusal starts the recording instead,
						// whatever the local state has caught up to.
						if (result.reason === "portal-owns-selection" && !recording) {
							void startWhenDevicesReady("toggle", gen);
						}
					})
					.catch(() => {
						if (startGenerationRef.current === gen) {
							recordAfterSourceSelectionRef.current = false;
						}
					});
				return;
			}

			void startWhenDevicesReady("toggle", gen);
		},
		[
			hasSelectedSource,
			portalOwnsSource,
			openSourceSelector,
			recording,
			saving,
			startWhenDevicesReady,
			toggleRecording,
		],
	);
	const handleRecordClick = useCallback(() => handleRecordButtonClick(), [handleRecordButtonClick]);

	// The editor's Rec-mode stage sends this once it hands off to the HUD
	// (source + prefs already persisted via IPC), so the user doesn't have to
	// click Record a second time after "Start recording" reopens this window.
	// The auto-start signal can arrive before this window's own initial
	// `getSelectedSource` round-trip has resolved, so `hasSelectedSource` may
	// still be stale — fetch a fresh value here instead of trusting it, otherwise
	// auto-start can wrongly fall through to opening the source selector.
	const handleRecordButtonClickRef = useRef(handleRecordButtonClick);
	handleRecordButtonClickRef.current = handleRecordButtonClick;
	const hasSelectedSourceRef = useRef(hasSelectedSource);
	hasSelectedSourceRef.current = hasSelectedSource;
	useEffect(() => {
		return window.electronAPI?.onAutoStartRecording?.(() => {
			void (async () => {
				let sourceSelected = hasSelectedSourceRef.current;
				try {
					const source = await window.electronAPI?.getSelectedSource?.();
					sourceSelected = !!source;
					applySelectedSource(source ?? null);
				} catch (error) {
					console.warn("Failed to refresh selected source before auto-start:", error);
				}
				handleRecordButtonClickRef.current(sourceSelected);
			})();
		});
	}, [applySelectedSource]);

	// Global recording hotkeys dispatched from the main process (start / pause / resume / stop).
	useEffect(() => {
		return window.electronAPI?.onRecordingHotkeyAction?.((action) => {
			if (action === "start") {
				if (recordingRef.current || savingRef.current || countdownActiveRef.current) {
					return;
				}
				const gen = ++startGenerationRef.current;
				hotkeyStartAwaitingSourceRef.current = true;
				sourceSelectionCompletedRef.current = false;
				void (async () => {
					let sourceSelected = hasSelectedSourceRef.current;
					try {
						const source = await window.electronAPI?.getSelectedSource?.();
						sourceSelected = !!source;
						applySelectedSource(source ?? null);
					} catch (error) {
						console.warn("Failed to refresh selected source before hotkey start:", error);
					} finally {
						if (startGenerationRef.current === gen) {
							hotkeyStartAwaitingSourceRef.current = false;
						}
					}
					if (
						startGenerationRef.current !== gen ||
						recordingRef.current ||
						savingRef.current ||
						countdownActiveRef.current
					) {
						return;
					}
					if (!portalOwnsSourceRef.current && !sourceSelected) {
						recordAfterSourceSelectionRef.current = true;
						pendingHotkeyStartRef.current = true;
						void openSourceSelector()
							.then((result) => {
								if (startGenerationRef.current !== gen) {
									return;
								}
								if (result.opened) {
									void window.electronAPI?.showHotkeyNotification?.("selectSource");
									return;
								}
								recordAfterSourceSelectionRef.current = false;
								if (result.reason === "portal-owns-selection" && !recordingRef.current) {
									void startWhenDevicesReady("start", gen);
								} else {
									pendingHotkeyStartRef.current = false;
								}
							})
							.catch(() => {
								if (startGenerationRef.current !== gen) {
									return;
								}
								recordAfterSourceSelectionRef.current = false;
								pendingHotkeyStartRef.current = false;
							});
						return;
					}
					pendingHotkeyStartRef.current = true;
					void startWhenDevicesReady("start", gen);
				})();
				return;
			}

			if (action === "pause") {
				if (!recordingRef.current || savingRef.current) return;
				void Promise.resolve(pauseRecordingRef.current?.()).then((didPause) => {
					if (didPause) {
						void window.electronAPI?.showHotkeyNotification?.("paused");
					}
				});
				return;
			}

			if (action === "resume") {
				if (!recordingRef.current || savingRef.current) return;
				void Promise.resolve(resumeRecordingRef.current?.()).then((didResume) => {
					if (didResume) {
						void window.electronAPI?.showHotkeyNotification?.("resumed");
					}
				});
				return;
			}

			if (action === "stop") {
				const hadPendingStart =
					pendingHotkeyStartRef.current ||
					hotkeyStartAwaitingSourceRef.current ||
					recordAfterSourceSelectionRef.current ||
					startWhenDevicesReadyInFlight.current !== null;
				startGenerationRef.current += 1;
				hotkeyStartAwaitingSourceRef.current = false;
				recordAfterSourceSelectionRef.current = false;
				sourceSelectionCompletedRef.current = false;
				pendingHotkeyStartRef.current = false;
				startWhenDevicesReadyInFlight.current = null;

				let notified = false;
				const notifyStopped = () => {
					if (notified) return;
					notified = true;
					void window.electronAPI?.showHotkeyNotification?.("stopped");
				};

				if (hadPendingStart && !recordingRef.current) {
					void Promise.resolve(stopActiveRecordingRef.current?.()).finally(() => {
						notifyStopped();
					});
					return;
				}
				void Promise.resolve(stopActiveRecordingRef.current?.(notifyStopped)).then((didStop) => {
					if (didStop) {
						notifyStopped();
					}
				});
			}
		});
	}, [applySelectedSource, openSourceSelector, startWhenDevicesReady]);

	const openShortcutsSettings = useCallback(() => {
		closeDeviceSettings();
		void window.electronAPI?.openShortcutsWindow?.();
	}, [closeDeviceSettings]);

	const sendHudOverlayHide = useCallback(() => {
		window.electronAPI?.hudOverlayHide?.();
	}, []);
	const sendHudOverlayClose = useCallback(() => {
		window.electronAPI?.hudOverlayClose?.();
	}, []);
	const openStudio = useCallback(() => {
		if (!saving) window.electronAPI.switchToEditor();
	}, [saving]);
	const openNotes = useCallback(() => {
		if (!saving) window.electronAPI.openNotes();
	}, [saving]);

	/** Switches the HUD between horizontal and vertical tray layouts. */
	const toggleTrayLayout = useCallback(() => {
		// Popovers are laid out relative to the bar, so leaving one open across an
		// orientation flip means resizing and re-flowing in the same frame. Closing
		// first keeps the flip to a single, clean size change.
		closePopovers();
		setTrayLayout((previous) => {
			const nextLayout = previous === "horizontal" ? "vertical" : "horizontal";
			saveUserPreferences({ trayLayout: nextLayout });
			return nextLayout;
		});
	}, [closePopovers]);

	/**
	 * Write a recording preference back to the main-process session store.
	 *
	 * The HUD is destroyed and rebuilt for every recording, so toggles and device
	 * choices need to share the same best-effort persistence path. Failing to
	 * persist a preference must not stop a recording.
	 */
	const persistRecordingPrefs = useCallback(
		(patch: {
			camEnabled?: boolean;
			camDeviceId?: string;
			camDeviceName?: string;
			camQuality?: WebcamQualityId;
			micEnabled?: boolean;
			micDeviceId?: string;
			micDeviceName?: string;
			systemAudioEnabled?: boolean;
			cursorCaptureMode?: "editable-overlay" | "system";
		}) => {
			void window.electronAPI?.setRecordingPrefs?.(patch).catch((error) => {
				console.warn("Failed to persist the device preference:", error);
			});
		},
		[],
	);

	const toggleSystemAudio = useCallback(() => {
		if (controlsLocked) return;
		const next = !systemAudioEnabled;
		setSystemAudioEnabled(next);
		persistRecordingPrefs({ systemAudioEnabled: next });
	}, [controlsLocked, persistRecordingPrefs, setSystemAudioEnabled, systemAudioEnabled]);

	const toggleCursorMode = useCallback(() => {
		if (controlsLocked) return;
		const next = cursorCaptureMode === "editable-overlay" ? "system" : "editable-overlay";
		setCursorCaptureMode(next);
		persistRecordingPrefs({ cursorCaptureMode: next });
	}, [controlsLocked, cursorCaptureMode, persistRecordingPrefs, setCursorCaptureMode]);

	// Refuses a microphone the OS does not list, as the camera toggle does (#995). A second
	// click while the check runs takes the first one back: the last click wins.
	const micTurningOn = useRef(false);
	// A take that starts while the check runs was decided without the microphone: keep it so.
	useEffect(() => {
		if (controlsLocked) micTurningOn.current = false;
	}, [controlsLocked]);
	const toggleMicrophone = useCallback(() => {
		if (controlsLocked) return;
		if (microphoneEnabled) {
			setMicrophoneEnabled(false);
			persistRecordingPrefs({ micEnabled: false });
			return;
		}
		if (micTurningOn.current) {
			micTurningOn.current = false;
			return;
		}
		micTurningOn.current = true;
		void canTurnMicrophoneOn(tEditor).then((ok) => {
			const wanted = micTurningOn.current;
			micTurningOn.current = false;
			if (!ok || !wanted) return;
			setMicrophoneEnabled(true);
			persistRecordingPrefs({ micEnabled: true });
		});
	}, [controlsLocked, microphoneEnabled, persistRecordingPrefs, setMicrophoneEnabled, tEditor]);

	const toggleWebcam = useCallback(() => {
		if (controlsLocked) return;
		const next = !webcamEnabled;
		void setWebcamEnabled(next).then((ok) => {
			if (ok) persistRecordingPrefs({ camEnabled: next });
		});
	}, [controlsLocked, persistRecordingPrefs, setWebcamEnabled, webcamEnabled]);

	// Selecting a device never switches it on. If the device is already live the
	// recorder re-acquires on the id change; if it isn't, this just records which
	// one the next toggle should use.
	const handleSelectMicDevice = useCallback(
		(device: MicrophoneDevice) => {
			setSelectedMicId(device.deviceId);
			setMicrophoneDeviceId(device.deviceId);
			setMicrophoneDeviceName(device.label);
			persistRecordingPrefs({ micDeviceId: device.deviceId, micDeviceName: device.label });
		},
		[persistRecordingPrefs, setMicrophoneDeviceId, setMicrophoneDeviceName, setSelectedMicId],
	);

	const handleSelectCameraDevice = useCallback(
		(device: CameraDevice) => {
			setSelectedCameraId(device.deviceId);
			setWebcamDeviceId(device.deviceId);
			setWebcamDeviceName(device.label);
			persistRecordingPrefs({ camDeviceId: device.deviceId, camDeviceName: device.label });
		},
		[persistRecordingPrefs, setSelectedCameraId, setWebcamDeviceId, setWebcamDeviceName],
	);

	const handleSelectCameraQuality = useCallback(
		(quality: WebcamQualityId) => {
			// The same guard the other controls carry. The gear is disabled mid-take,
			// but a settings panel already open stays mounted, so this stays
			// clickable. `webcamQuality` is a dependency of the webcam acquisition
			// effect: changing it re-runs that effect's cleanup, which stops every
			// track of the live stream -- the very stream the browser, macOS and
			// Linux paths are recording. The camera would end partway through the
			// take, silently.
			if (controlsLocked) return;
			setWebcamQuality(quality);
			persistRecordingPrefs({ camQuality: quality });
		},
		[controlsLocked, persistRecordingPrefs, setWebcamQuality],
	);

	const toggleDeviceSettings = useCallback(() => {
		if (controlsLocked) return;
		if (isDeviceSettingsOpen) {
			closeDeviceSettings();
			return;
		}
		const host = isCompactHud
			? window.open("about:blank", "openscreen-hud-settings", "popup")
			: "inline";
		if (!host) return;
		setIsLanguageMenuOpen(false);
		setDeviceSettingsHost(host);
	}, [closeDeviceSettings, controlsLocked, isCompactHud, isDeviceSettingsOpen]);

	const handleSelectLocale = useCallback(
		(nextLocale: string) => {
			setLocale(nextLocale as Parameters<typeof setLocale>[0]);
			resolveSystemLocaleSuggestion();
			setIsLanguageMenuOpen(false);
		},
		[resolveSystemLocaleSuggestion, setLocale],
	);

	const toggleLanguageMenu = useCallback(() => {
		if (saving) return;
		closeDeviceSettings();
		if (isCompactHud) {
			const trigger = languageTriggerRef.current?.getBoundingClientRect();
			const menu = window.electronAPI?.showHudLanguageMenu?.(
				locale,
				Math.round(trigger?.left ?? 0),
				Math.round(trigger?.top ?? 0),
			);
			if (!menu) return;
			setNativeLanguageMenuOpen(true);
			void menu
				.then((selection) => {
					if (selection) handleSelectLocale(selection);
				})
				.catch(console.warn)
				.finally(() => setNativeLanguageMenuOpen(false));
			return;
		}
		setIsLanguageMenuOpen((open) => !open);
	}, [closeDeviceSettings, handleSelectLocale, isCompactHud, locale, saving]);

	const enableHudMouseEvents = useCallback(() => {
		setHudMouseEventsEnabled(true);
	}, [setHudMouseEventsEnabled]);

	// ---------------------------------------------------------------------------
	// Dragging
	//
	// Deltas are absolute (total travel since pointerdown), not incremental: the
	// main process pins the window's origin at drag start and every move is
	// `origin + delta`. Accumulating per-frame deltas instead meant every rounded
	// setPosition compounded, and a dropped message drifted permanently. Absolute
	// deltas are self-correcting, and there's no requestAnimationFrame in the path
	// — pointermove is already delivered at most once per frame, so the rAF only
	// ever added a frame of latency to a gesture the user is watching.
	// ---------------------------------------------------------------------------
	const dragOriginRef = useRef<{ x: number; y: number } | null>(null);
	const lastDragDeltaRef = useRef<{ x: number; y: number }>({ x: 0, y: 0 });

	const handleHudDragPointerDown = useCallback(
		(event: React.PointerEvent<HTMLDivElement>) => {
			event.preventDefault();
			event.stopPropagation();
			setHudMouseEventsEnabled(true);
			event.currentTarget.setPointerCapture(event.pointerId);
			dragOriginRef.current = { x: event.screenX, y: event.screenY };
			lastDragDeltaRef.current = { x: 0, y: 0 };
			isDraggingHudRef.current = true;
			window.electronAPI?.beginHudOverlayDrag?.();
		},
		[setHudMouseEventsEnabled],
	);

	const handleHudDragPointerMove = useCallback((event: React.PointerEvent<HTMLDivElement>) => {
		const origin = dragOriginRef.current;
		if (!origin) return;
		const deltaX = event.screenX - origin.x;
		const deltaY = event.screenY - origin.y;
		const last = lastDragDeltaRef.current;
		if (last.x === deltaX && last.y === deltaY) return;
		lastDragDeltaRef.current = { x: deltaX, y: deltaY };
		window.electronAPI?.dragHudOverlayTo?.(deltaX, deltaY);
	}, []);

	const handleHudDragPointerEnd = useCallback(
		(event: React.PointerEvent<HTMLDivElement>) => {
			if (!dragOriginRef.current) return;
			dragOriginRef.current = null;
			if (event.currentTarget.hasPointerCapture(event.pointerId)) {
				event.currentTarget.releasePointerCapture(event.pointerId);
			}
			isDraggingHudRef.current = false;
			window.electronAPI?.endHudOverlayDrag?.();
			measureHudSize();
		},
		[measureHudSize],
	);

	const handleRootPointerMove = useCallback(
		(event: React.PointerEvent<HTMLDivElement>) => {
			// The pointer is captured by the drag handle anyway; skip the DOM walk.
			if (isDraggingHudRef.current) return;
			const target = event.target as HTMLElement | null;
			setHudMouseEventsEnabled(
				isPopoverOpen || Boolean(target?.closest("[data-hud-interactive='true']")),
			);
		},
		[isPopoverOpen, setHudMouseEventsEnabled],
	);

	const handlePointerLeave = useCallback(() => {
		if (!isPopoverOpen) {
			setHudMouseEventsEnabled(false);
		}
	}, [isPopoverOpen, setHudMouseEventsEnabled]);

	const dismissSoftwareFallbackForever = useCallback(() => {
		dismissSoftwareEncoderFallbackNotice(true);
	}, [dismissSoftwareEncoderFallbackNotice]);
	const dismissSoftwareFallbackOnce = useCallback(() => {
		dismissSoftwareEncoderFallbackNotice();
	}, [dismissSoftwareEncoderFallbackNotice]);

	// The Record button says what pressing it does. The source's name lives on the source
	// button, and naming it here as well is what made this button read "Display 1".
	//
	// On Linux the ScreenCast portal owns the choice, so there is no in-app selection to
	// demand: the idle label says what pressing record will do, and the portal reports a
	// KIND, never a window title, so no source is named at all. Naming a source we were never
	// told is what put a window's name on a full-screen recording.
	const recordLabel = saving
		? t("recording.saving")
		: recording
			? t("recording.stop")
			: portalOwnsSource
				? t("recording.systemPicker")
				: hasSelectedSource
					? t("recording.start")
					: t("recording.selectSource");

	// Stable identity, or the panel's memo boundary would break on every parent
	// render — including the once-a-second one during a recording.
	const deviceSettingsLabels = useMemo<HudDeviceSettingsLabels>(
		() => ({
			title: t("deviceSettings.title"),
			close: t("deviceSettings.close"),
			microphone: t("audio.inputDevice"),
			camera: t("webcam.cameraDevice"),
			micLevel: t("deviceSettings.micLevel"),
			micHint: t("deviceSettings.micHint"),
			noMicrophones: t("deviceSettings.noMicrophones"),
			searching: t("webcam.searching"),
			noCameras: t("webcam.noneFound"),
			cameraUnavailable: t("webcam.unavailable"),
			preview: t("deviceSettings.preview"),
			previewUnavailable: t("deviceSettings.previewUnavailable"),
			about: t("deviceSettings.about"),
			checkForUpdates: tCommon("actions.checkForUpdates"),
			checkingForUpdates: t("deviceSettings.checkingForUpdates"),
			shortcuts: tShortcuts("title"),
			cameraQuality: t("webcam.quality"),
			cameraQualityOptions: {
				"1080p": t("webcam.quality1080p"),
				"1440p": t("webcam.quality1440p"),
				"2160p": t("webcam.quality2160p"),
			},
		}),
		[t, tCommon, tShortcuts],
	);

	const versionLabel = appInfo ? t("deviceSettings.version", { version: appInfo.version }) : null;

	const showPresenterOverlayWarning = Boolean(recording && presenterOverlay?.cameraInterrupted);
	const hasNotices =
		Boolean(systemLocaleSuggestion) ||
		softwareEncoderFallbackNoticeVisible ||
		showPresenterOverlayWarning;
	const notices = hasNotices ? (
		<div
			ref={isCompactHud ? undefined : setHudNoticesEl}
			data-testid="hud-notice-column"
			className={styles.hudNoticeColumn}
		>
			{showPresenterOverlayWarning && (
				<div
					role="alert"
					data-hud-interactive="true"
					data-testid="presenter-overlay-notice"
					className={`${styles.hudNotice} w-full p-3 ${styles.electronNoDrag}`}
				>
					<div className="text-[14px] font-semibold text-amber-300">
						{tCommon("presenterOverlay.interruptedTitle")}
					</div>
					<div className="mt-1 text-[12.5px] leading-relaxed text-white/75">
						{tCommon("presenterOverlay.interruptedDescription")}
					</div>
				</div>
			)}
			{systemLocaleSuggestion && (
				<HudNotice
					title={t("systemLanguagePrompt.title")}
					description={t("systemLanguagePrompt.description", {
						language: suggestedLanguageName,
					})}
					dismissLabel={t("systemLanguagePrompt.keepDefault")}
					confirmLabel={t("systemLanguagePrompt.switch", {
						language: suggestedLanguageName,
					})}
					onDismiss={dismissSystemLocaleSuggestion}
					onConfirm={acceptSystemLocaleSuggestion}
					confirmOnEnter={!isPopoverOpen}
				/>
			)}

			{softwareEncoderFallbackNoticeVisible && (
				<HudNotice
					title={t("softwareEncoderFallback.title")}
					description={t("softwareEncoderFallback.description")}
					dismissLabel={t("softwareEncoderFallback.dontShowAgain")}
					confirmLabel={t("softwareEncoderFallback.dismiss")}
					onDismiss={dismissSoftwareFallbackForever}
					onConfirm={dismissSoftwareFallbackOnce}
				/>
			)}
		</div>
	) : null;

	const deviceSettings = isDeviceSettingsOpen ? (
		<HudDeviceSettings
			detached={settingsPopup !== null}
			showMicrophone={microphoneOffered}
			micDevices={micDevices}
			cameraDevices={cameraDevices}
			activeMicId={microphoneDeviceId || selectedMicId}
			activeCameraId={webcamDeviceId || selectedCameraId}
			cameraLoading={isCameraDevicesLoading}
			cameraError={cameraDevicesError}
			labels={deviceSettingsLabels}
			versionLabel={versionLabel}
			// `canCheckForUpdates` is the install channel's answer, fixed for the
			// process. The recording veto is applied here because the gear is
			// disabled mid-take but a panel already open stays mounted, and the
			// main process refuses the check then — an offered button would be dead.
			canCheckForUpdates={(appInfo?.canCheckForUpdates ?? false) && !recording}
			checkingForUpdates={isCheckingForUpdates}
			cameraQuality={webcamQuality}
			onSelectCameraQuality={handleSelectCameraQuality}
			onSelectMic={handleSelectMicDevice}
			onSelectCamera={handleSelectCameraDevice}
			onCheckForUpdates={handleCheckForUpdates}
			onOpenShortcuts={openShortcutsSettings}
			onClose={closeDeviceSettings}
			panelRef={setPopoverEl}
		/>
	) : null;

	return (
		// Avoid w-screen/h-screen: 100vw can exceed the inner layout width when scrollbars
		// affect the viewport (Windows), causing a horizontal scrollbar (issue #305).
		<div
			// No `electronDrag` here. This root is the whole 820x560 window, nearly all of
			// it invisible, and a drag region is honoured by the compositor whether or not
			// anything is painted there. On Windows/macOS that stayed hidden because
			// `setIgnoreMouseEvents` makes the transparent area input-transparent at the OS
			// level; on Linux that call is a no-op, so pressing empty space next to the bar
			// dragged the HUD from a spot the user was aiming *past*. The drag region
			// belongs on the grab handle, which is where it now lives.
			className="h-full w-full min-w-0 max-w-full overflow-x-hidden overflow-y-hidden bg-transparent"
			onPointerMove={handleRootPointerMove}
			onPointerLeave={handlePointerLeave}
		>
			{settingsPopup && deviceSettings && (
				<HudDetachedWindow
					popup={settingsPopup}
					title={deviceSettingsLabels.title}
					onClose={closeDeviceSettings}
				>
					{deviceSettings}
				</HudDetachedWindow>
			)}
			{/* Flex layout places in-window panels above the bar without positioning them individually. */}
			<div ref={hudAnchorRef} className={styles.hudAnchor}>
				<HudLayoutProvider value={hudLayout}>
					<div
						ref={setHudBarEl}
						data-hud-interactive="true"
						data-tray-layout={trayLayout}
						className={`${styles.hudBar} ${isVertical ? styles.hudBarVertical : styles.hudBarHorizontal}`}
						onPointerEnter={enableHudMouseEvents}
						onPointerDown={enableHudMouseEvents}
						onMouseEnter={enableHudMouseEvents}
						onMouseLeave={handlePointerLeave}
					>
						<HudDragHandle
							vertical={isVertical}
							nativeDrag={isLinuxHud}
							onPointerDown={handleHudDragPointerDown}
							onPointerMove={handleHudDragPointerMove}
							onPointerEnd={handleHudDragPointerEnd}
						/>

						<HudDivider vertical={isVertical} />

						<HudTrayLayoutButton
							vertical={isVertical}
							label={isVertical ? t("tooltips.useHorizontalTray") : t("tooltips.useVerticalTray")}
							onClick={toggleTrayLayout}
						/>

						{/* No source button on Linux: `SelectSources` has no parameter
					    naming a source, so nothing this picker returned could reach
					    the capture. It raised a second portal dialog of its own —
					    via `desktopCapturer.getSources()` — whose grant was then
					    discarded, which is why picking a window here changed
					    nothing. The compositor's picker is the only one that
					    decides, and it appears when recording starts. */}
						{!portalOwnsSource && (
							<HudSourceButton
								vertical={isVertical}
								label={
									hasSelectedSource ? selectedSource : (rememberedSourceName ?? selectedSource)
								}
								tooltip={
									hasSelectedSource || rememberedSourceName !== null
										? t("tooltips.changeSource")
										: t("recording.selectSource")
								}
								remembered={!hasSelectedSource && rememberedSourceName !== null}
								disabled={controlsLocked}
								onClick={openSourceSelector}
							/>
						)}

						<HudDivider vertical={isVertical} />

						{/* System audio / mic / camera / cursor — each its own standalone
					    transparent icon button (no shared group pill), matching the
					    design exactly: rest color is muted gray, active/enabled color
					    is the accent green. */}
						<HudSystemAudioButton
							enabled={systemAudioEnabled}
							locked={controlsLocked}
							name={t("audio.systemAudio")}
							tooltip={t("tooltips.systemAudio")}
							onClick={toggleSystemAudio}
						/>
						{/* The gear configures the two toggles beside it, so the three sit
					    closer together than the bar's normal control spacing — proximity
					    is the design's own grouping device, no extra furniture needed. */}
						<div
							className={`${styles.hudControlGroup} ${isVertical ? styles.hudControlGroupVertical : ""}`}
						>
							{microphoneOffered && (
								<HudMicButton
									enabled={microphoneEnabled}
									locked={controlsLocked}
									name={t("audio.microphone")}
									tooltip={t("tooltips.microphone")}
									onClick={toggleMicrophone}
								/>
							)}
							<HudCameraButton
								enabled={webcamEnabled}
								locked={controlsLocked}
								name={t("webcam.camera")}
								tooltip={t("tooltips.camera")}
								onClick={toggleWebcam}
							/>
							{/* A Linux monitor take cannot exclude the preview: hide the control, not grey it out. */}
							{cameraPreview.supported && webcamEnabled && cameraPreview.available && (
								<HudCameraPreviewButton
									visible={cameraPreviewShown}
									disabled={saving}
									label={t(cameraPreviewShown ? "floatingCamera.hide" : "floatingCamera.show")}
									onClick={cameraPreview.toggle}
								/>
							)}
							<HudSettingsButton
								buttonRef={settingsTriggerRef}
								locked={controlsLocked}
								expanded={isDeviceSettingsOpen}
								label={t("deviceSettings.title")}
								onClick={toggleDeviceSettings}
							/>
						</div>
						{supportsCursorModeToggle && (
							<HudCursorButton
								editableOverlay={cursorCaptureMode === "editable-overlay"}
								locked={controlsLocked}
								name={t("cursor.name")}
								tooltip={
									cursorCaptureMode === "editable-overlay"
										? t("cursor.editableTip")
										: t("cursor.systemTip")
								}
								onClick={toggleCursorMode}
							/>
						)}

						<HudDivider vertical={isVertical} />

						<HudRecordButton
							recording={recording}
							paused={paused}
							saving={saving}
							elapsedSeconds={elapsedSeconds}
							label={recordLabel}
							savingLabel={t("recording.saving")}
							onClick={handleRecordClick}
						/>

						{!recording && (
							<HudStudioButton
								disabled={saving}
								label={t("tooltips.openStudio")}
								onClick={openStudio}
							/>
						)}

						{recording && (
							<HudRecordingControls
								vertical={isVertical}
								paused={paused}
								saving={saving}
								canPause={canPauseRecording}
								pauseLabel={paused ? t("tooltips.resumeRecording") : t("tooltips.pauseRecording")}
								restartLabel={t("tooltips.restartRecording")}
								cancelLabel={t("tooltips.cancelRecording")}
								onTogglePause={togglePaused}
								onRestart={restartRecording}
								onCancel={cancelRecording}
							/>
						)}

						<HudNotesButton disabled={saving} label={t("tooltips.openNotes")} onClick={openNotes} />

						<HudDivider vertical={isVertical} />

						{/* Right sidebar controls */}
						<div
							className={`flex items-center gap-[5px] ${isVertical ? "flex-col" : ""} ${styles.electronNoDrag}`}
						>
							{/* Hidden mid-take: an update cannot install during one anyway. */}
							{updateBadge && !recording && (
								<HudUpdateButton
									label={tCommon("actions.updateTo", { version: updateBadge.version })}
									onClick={applyUpdate}
								/>
							)}

							<HudLanguageButton
								buttonRef={languageTriggerRef}
								vertical={isVertical}
								code={languageCode}
								label={t("languageWithName", { language: activeLanguageLabel })}
								disabled={saving}
								expanded={isLanguageMenuOpen || nativeLanguageMenuOpen}
								onClick={toggleLanguageMenu}
							/>

							<HudDivider vertical={isVertical} />

							<HudWindowControls
								vertical={isVertical}
								disabled={saving}
								hideLabel={t("tooltips.hideHUD")}
								hideTooltip={t(isCompactHud ? "tooltips.hideHUD" : "tooltips.hideHUDTip")}
								closeLabel={t("tooltips.closeApp")}
								onHide={sendHudOverlayHide}
								onClose={sendHudOverlayClose}
							/>
						</div>
					</div>
				</HudLayoutProvider>

				{!isCompactHud && (isPopoverOpen || hasNotices) && (
					// column-reverse: first child sits closest to the bar.
					<div className={styles.hudAbove}>
						{deviceSettings}

						{isLanguageMenuOpen && (
							<HudLanguageMenu
								locales={AVAILABLE_LOCALES}
								activeLocale={locale}
								getName={getLocaleName as (loc: string) => string}
								onSelect={handleSelectLocale}
								panelRef={setPopoverEl}
								onEnsureInteractive={enableHudMouseEvents}
							/>
						)}

						{notices}
					</div>
				)}
			</div>
			{/* This window's toasts, and only this window mounts a toaster (App skips its own
			    for the HUD). Centred above the whole stack rather than in sonner's corner,
			    which is where the bar is (#1149). The wrapper marks them interactive: the
			    window is click-through everywhere else, so without it a toast's close button
			    passed the click to the app behind. It has no box of its own, the toasts are
			    `fixed`, so it adds nothing to the hit area but the toasts themselves. */}
			{isCompactHud ? (
				notificationWindow && (
					<HudDetachedWindow popup={notificationWindow}>
						<div className="h-screen overflow-auto">
							<div ref={detachedNotificationsRef} className={styles.hudDetachedNotifications}>
								{notices}
								<Toaster position="bottom-center" expand />
							</div>
						</div>
					</HudDetachedWindow>
				)
			) : (
				<div ref={hudToasterRef} data-hud-interactive="true" data-testid="hud-toaster">
					<Toaster
						position="bottom-center"
						offset={{ bottom: hudToastBottom }}
						mobileOffset={{ bottom: hudToastBottom }}
					/>
				</div>
			)}
		</div>
	);
}

/** Keep settings and notifications in the HUD renderer when they need their own toplevel. */
function HudDetachedWindow({
	popup,
	title,
	onClose,
	children,
}: {
	popup: Window;
	title?: string;
	onClose?: () => void;
	children: ReactNode;
}) {
	const doc = popup.document;
	const { locale } = useI18n();

	useLayoutEffect(() => {
		if (title) doc.title = title;
		doc.documentElement.dir = document.documentElement.dir;
		doc.documentElement.className = document.documentElement.className;
		const styles = Array.from(document.querySelectorAll('link[rel="stylesheet"], style'), (node) =>
			doc.importNode(node, true),
		);
		doc.head.append(...styles);
		const handleKey = (event: KeyboardEvent) => {
			if (event.key === "Escape") onClose?.();
		};
		popup.addEventListener("keydown", handleKey);
		if (onClose) popup.addEventListener("pagehide", onClose);
		return () => {
			popup.removeEventListener("keydown", handleKey);
			if (onClose) popup.removeEventListener("pagehide", onClose);
			for (const style of styles) style.remove();
		};
	}, [doc, popup, title, onClose]);

	return createPortal(
		<div lang={locale} className={onClose ? "dark h-screen overflow-hidden" : "dark"}>
			{children}
		</div>,
		doc.body,
	);
}
