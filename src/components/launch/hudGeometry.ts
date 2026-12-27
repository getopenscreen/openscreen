/**
 * Geometry for the HUD overlay. Measure the bar and visible content, and cap them
 * against the screen, not `window.innerWidth` or `window.innerHeight`. Measuring
 * viewport-sized content here creates a loop: resizing reflows the content,
 * ResizeObserver fires again, and the bar flickers or jumps.
 *
 * Windows and macOS reserve panel space up front. On X11 the window fits the
 * visible stack and re-anchors after resizing. The compact Wayland window
 * keeps settings, menus, and notifications outside the bar.
 */

/** Gap between the window's bottom edge and the bar's bottom edge. */
export const HUD_BAR_BOTTOM = 20;
/** Hard minimum breathing room on every edge, so drop shadows aren't clipped. */
export const HUD_EDGE_SLACK = 24;
/** Vertical gap between the bar and the popover stack floating above it. */
export const HUD_POPOVER_GAP = 8;
/**
 * Room for in-window tooltips on X11. The compact Wayland
 * window uses native tooltips instead and does not need this space.
 *
 * Tooltips are portalled and never part of the stack the renderer measures, so the
 * window cannot discover their height the way it discovers a popover's. Sized for
 * the tallest: four lines at the tooltip's 16px leading, plus its 6px padding on
 * each side, a 1px border on each side and the 8px gap to the bar
 * (4 × 16 + 12 + 2 + 8 = 86). A taller tooltip is moved back over the bar by
 * Radix's collision handling rather than resizing the window on every hover.
 */
export const HUD_TOOLTIP_STACK_HEIGHT = 86;
/** Gap between stacked floating elements (popover, notices). */
export const HUD_STACK_GAP = 10;
/** Width of the device / language popovers. */
export const HUD_POPOVER_WIDTH = 220;
/** Width of the top notices (locale suggestion, software-encoder fallback). */
export const HUD_NOTICE_WIDTH = 360;
/** Width reserved for in-window panels and notices so opening one doesn't widen the HUD. */
export const HUD_STACK_WIDTH = Math.max(HUD_POPOVER_WIDTH, HUD_NOTICE_WIDTH);
/** Cap on any popover's height; past this it scrolls internally. */
export const HUD_POPOVER_MAX_HEIGHT = 320;
/** Floor for the popover cap on very short screens. */
export const HUD_POPOVER_MIN_HEIGHT = 140;
/**
 * Scroll cap for the device settings panel. It's the tallest in-window panel, so
 * Windows and macOS reserve this height to avoid a resize and a visible bar jump
 * when settings opens. X11 only fits its height while it's open.
 */
export const HUD_MODAL_MAX_HEIGHT = 470;
export const HUD_MODAL_MIN_HEIGHT = 200;
/**
 * Slack granted *beyond* what is strictly required, on each axis. This is pure
 * hysteresis: the bar can grow by this much (recording controls appearing, a
 * longer source name) before the window has to resize at all, which is what
 * keeps the common interactions completely free of native window churn.
 */
export const HUD_GROWTH_RESERVE = 120;
/**
 * Growth reserve for a platform. Windows and macOS can make the overhang
 * click-through; X11 and the compact Wayland window would intercept clicks there.
 * Linux therefore takes a discrete resize when the bar grows past its current size.
 */
export function hudGrowthReserve(platform: string): number {
	return platform === "linux" ? 0 : HUD_GROWTH_RESERVE;
}
/** Floor shared with the native HUD's minimum width. */
export const HUD_MIN_WINDOW_WIDTH = 120;
/**
 * Room left for desktop panels the platform never reported: GNOME's 32px top bar plus a
 * bottom dock at Ubuntu's largest icon size, with some to spare.
 */
export const HUD_UNREPORTED_PANELS_ALLOWANCE = 128;

/**
 * The height the HUD budgets its window against: the work area, as the platform reports it.
 *
 * Wayland reports none. No protocol tells a client where the shell's panels are, so
 * Chromium's `screen.availHeight` there is the display's full height, even on a GNOME
 * desktop whose top bar and dock take part of it. The vertical tray asks for more than it
 * can have, so on a 1080p display it was granted all 1080px: a window that cannot fit below
 * GNOME's top bar, so the bottom of the bar (Open Studio, Hide, Quit) stayed off screen
 * wherever it was dragged. The compositor also resizes a Wayland window from its top-left
 * corner, so every flip to vertical pushed the bar down under the dock, and mutter moves a
 * resized window back into the work area only when it fits there. Budgeted below the
 * display's height, the window fits: it can be dragged fully on screen, and mutter puts a
 * flipped tray back on screen by itself when the window was inside the work area before.
 *
 * Linux only, and only when nothing was reported: on X11 the panels are in `availHeight`
 * already, and on Windows a full-height work area is an auto-hidden taskbar.
 */
export function computeHudAvailableHeight(
	screen: { availHeight: number; height: number },
	platform: string,
): number {
	if (platform === "linux" && screen.availHeight >= screen.height) {
		return Math.max(0, screen.availHeight - HUD_UNREPORTED_PANELS_ALLOWANCE);
	}
	return screen.availHeight;
}

export interface HudSize {
	width: number;
	height: number;
}

export interface HudSizeInput {
	barWidth: number;
	barHeight: number;
	/** 0 when no notice is on screen. */
	noticeHeight: number;
	/** Work-area height of the display, NOT the window height. */
	availableHeight: number;
	/** Room reserved above the bar: the tallest surface that can float there. */
	stackMaxHeight: number;
	/**
	 * Measured height of the stack open above the bar right now, the gap to the bar
	 * included. When set it replaces `stackMaxHeight` and `noticeHeight`: the window
	 * hugs what is visible instead of reserving the tallest panel. Linux does this
	 * because its HUD is not click-through, so an empty reserve intercepts desktop
	 * clicks; the window has to shrink again when a panel closes.
	 */
	openStackHeight?: number;
	/** Height of the toast stack on screen, 0 when none. */
	toastsHeight?: number;
	/** Only relevant when panels and tooltips are not inside the HUD window. */
	compactStackWidth?: number;
	/** Slack to grant on each axis; defaults to `HUD_GROWTH_RESERVE`. */
	growthReserve?: number;
}

/** Room left above the bar for whatever is floating there. */
function stackRoom(barHeight: number, availableHeight: number): number {
	return availableHeight - HUD_BAR_BOTTOM - barHeight - HUD_POPOVER_GAP - HUD_EDGE_SLACK * 2;
}

/**
 * How tall a popover may be given the room left above the bar. The vertical tray
 * can be several hundred pixels tall, so on a short screen the popover has to
 * give way rather than push the window off the top of the display.
 */
export function computeHudPopoverMaxHeight(barHeight: number, availableHeight: number): number {
	const room = stackRoom(barHeight, availableHeight);
	return Math.round(Math.min(HUD_POPOVER_MAX_HEIGHT, Math.max(HUD_POPOVER_MIN_HEIGHT, room)));
}

/** Same, for the taller device-settings panel. */
export function computeHudModalMaxHeight(barHeight: number, availableHeight: number): number {
	const room = stackRoom(barHeight, availableHeight);
	return Math.round(Math.min(HUD_MODAL_MAX_HEIGHT, Math.max(HUD_MODAL_MIN_HEIGHT, room)));
}

/** Tallest the bar itself is allowed to get before it scrolls internally. */
export function computeHudBarMaxHeight(availableHeight: number): number {
	return Math.round(
		Math.max(
			HUD_POPOVER_MIN_HEIGHT,
			availableHeight -
				HUD_BAR_BOTTOM -
				HUD_POPOVER_GAP -
				HUD_POPOVER_MIN_HEIGHT -
				HUD_EDGE_SLACK * 2,
		),
	);
}

/**
 * `required` is the smallest window that shows everything without clipping;
 * `granted` is what we actually ask for. The gap between them is the hysteresis
 * that stops small content changes from resizing the window.
 */
export function computeHudWindowSize(input: HudSizeInput): {
	required: HudSize;
	granted: HudSize;
} {
	const stackWidth = Math.max(
		Math.ceil(input.barWidth),
		input.compactStackWidth ?? HUD_STACK_WIDTH,
	);
	const requiredWidth = Math.max(HUD_MIN_WINDOW_WIDTH, Math.ceil(stackWidth) + HUD_EDGE_SLACK * 2);

	const noticeBlock = input.noticeHeight > 0 ? HUD_STACK_GAP + Math.ceil(input.noticeHeight) : 0;
	// Toasts float above the whole stack, so they need room whenever one is on
	// screen — on Linux with no growth reserve that room has to be asked for
	// explicitly or the window cuts the toast off.
	const toastBlock =
		input.toastsHeight && input.toastsHeight > 0
			? HUD_STACK_GAP + Math.ceil(input.toastsHeight)
			: 0;
	// `openStackHeight` already contains the gap to the bar and any notice, so it
	// stands in for both the reserve and the notice block on its own.
	const stackBlock =
		input.openStackHeight !== undefined
			? Math.max(0, Math.ceil(input.openStackHeight))
			: HUD_POPOVER_GAP + Math.ceil(input.stackMaxHeight) + noticeBlock;
	const rawHeight =
		HUD_BAR_BOTTOM + Math.ceil(input.barHeight) + stackBlock + toastBlock + HUD_EDGE_SLACK;

	// The main process clamps the whole window to the work area on Linux, so clamp here too:
	// otherwise the caller would record an allocation the window never actually
	// got, then skip a resize it genuinely needs later on.
	const ceiling = input.availableHeight > 0 ? input.availableHeight : Number.POSITIVE_INFINITY;
	const requiredHeight = Math.min(rawHeight, ceiling);
	const reserve = input.growthReserve ?? HUD_GROWTH_RESERVE;

	return {
		required: { width: requiredWidth, height: requiredHeight },
		granted: {
			width: requiredWidth + reserve * 2,
			height: Math.min(rawHeight + reserve, ceiling),
		},
	};
}

/**
 * The Linux HUD window: exactly the bar. Wayland cannot make a transparent reserve
 * click-through, and a compositor that frames and blurs windows (Hyprland) shows any
 * reserve as a glass box around the bar, so nothing else may be in this window. What
 * floats is shown in a window of its own (hudPanel.ts), and the tooltips are native ones
 * (HudTooltip), which Chromium draws outside the window.
 */
export function computeHudLinuxWindowSize(input: {
	barWidth: number;
	barHeight: number;
	availableHeight: number;
}): HudSize {
	const size = { width: Math.ceil(input.barWidth), height: Math.ceil(input.barHeight) };
	if (input.availableHeight > 0) size.height = Math.min(size.height, input.availableHeight);
	return size;
}

/** Sonner's toast width (its TOAST_WIDTH), which a centred toast takes whatever it says. */
export const HUD_TOAST_WIDTH = 356;
/** How far sonner lifts each toast behind the front one in its collapsed stack (its GAP). */
export const HUD_TOAST_LIFT = 14;
/** How many toasts sonner shows at once (its VISIBLE_TOASTS_AMOUNT). */
export const HUD_TOAST_VISIBLE = 3;

/**
 * Where the HUD's toasts sit: their bottom edge this far above the window's bottom edge,
 * which is above the whole stack (the bar and anything open over it).
 *
 * Sonner's default corner of the window is where the bar is, so a toast covered Record,
 * Pause and Stop, and since sonner holds a toast while the pointer is over it, it stayed as
 * long as the user was reaching for the controls under it (#1149). Above the stack is the
 * reserve the window keeps for floating surfaces anyway, in either orientation.
 */
export function computeHudToastBottom(stackHeight: number): number {
	return HUD_BAR_BOTTOM + Math.ceil(stackHeight) + HUD_STACK_GAP;
}

/**
 * Height of sonner's collapsed stack: the front toast, plus one lift per toast behind it.
 * Zero when nothing is up, or before sonner has measured the front toast.
 */
export function computeHudToastsHeight(frontHeight: number, count: number): number {
	if (count <= 0 || !(frontHeight > 0)) return 0;
	return Math.ceil(frontHeight) + (Math.min(count, HUD_TOAST_VISIBLE) - 1) * HUD_TOAST_LIFT;
}

/**
 * The stack plus the toasts floating above it: what has to stay on screen. Both are centred
 * on the window, so only the width and the height grow.
 */
export function addHudToastsToStack(stack: HudSize, toastsHeight: number): HudSize {
	if (toastsHeight <= 0) return stack;
	return {
		width: Math.max(stack.width, HUD_TOAST_WIDTH),
		height: stack.height + HUD_STACK_GAP + Math.ceil(toastsHeight),
	};
}

/**
 * How far past its trigger a tooltip has to sit to clear the BAR, on the side it opens.
 *
 * Radix places a tooltip against the small trigger, but the bar is the surface the eye sees. It
 * pads the button (8px from the button's top edge to the bar's), and a vertical bar widens to
 * fit the timer while recording (Pause, Restart and Cancel then sit about 28px inside its right
 * edge). Both ate into the tooltip's gap, so it overlapped the bar. Measured at the moment the
 * tooltip opens, it holds for either orientation and either state.
 */
export function computeHudTooltipClearance(
	trigger: { top: number; right: number },
	bar: { top: number; right: number },
	side: "top" | "right",
): number {
	const inset = side === "top" ? trigger.top - bar.top : bar.right - trigger.right;
	return Math.max(0, Math.round(inset));
}
