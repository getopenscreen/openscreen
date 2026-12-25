import {
	type KeyboardEvent as ReactKeyboardEvent,
	type MouseEvent as ReactMouseEvent,
	type ReactNode,
	useCallback,
	useEffect,
	useLayoutEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { createPortal } from "react-dom";
import { moveMenuFocus } from "@/lib/menuKeyboard";
import styles from "./context-menu.module.css";

export interface ContextMenuActionItem {
	type?: "item";
	id: string;
	/** Rendered as text, never as markup: it can carry a file name. */
	label: string;
	icon?: ReactNode;
	/** Optional display shortcut (e.g. "Space", "Del"). */
	shortcut?: string;
	/** Optional WAI-ARIA 1.2 `aria-keyshortcuts` string (e.g. "Control+D", "Space"). */
	ariaKeyShortcuts?: string;
	danger?: boolean;
	onSelect: () => void | Promise<void>;
}

export interface ContextMenuSeparator {
	type: "separator";
	id: string;
}

export type ContextMenuEntry = ContextMenuActionItem | ContextMenuSeparator;

/** What a caller may put in the list: `condition && { … }` leaves a hole, which is dropped. */
export type ContextMenuEntryInput = ContextMenuEntry | false | null | undefined;

const VIEWPORT_MARGIN_PX = 8;

function isSeparator(entry: ContextMenuEntry): entry is ContextMenuSeparator {
	return entry.type === "separator";
}

/**
 * Drops the holes, then every separator that would sit first, last or next to another, so a
 * caller can omit the items that do not apply without tracking the separators around them.
 */
export function normalizeContextMenuEntries(
	entries: readonly ContextMenuEntryInput[],
): ContextMenuEntry[] {
	const result: ContextMenuEntry[] = [];
	for (const entry of entries) {
		if (!entry) continue;
		if (isSeparator(entry) && (result.length === 0 || isSeparator(result[result.length - 1]))) {
			continue;
		}
		result.push(entry);
	}
	while (result.length > 0 && isSeparator(result[result.length - 1])) result.pop();
	return result;
}

interface ContextMenuProps {
	x: number;
	y: number;
	entries: readonly ContextMenuEntryInput[];
	onClose: () => void;
}

/**
 * A menu at the pointer. It shows nothing when no item applies: an option that does nothing in
 * the current context is hidden, not greyed out.
 */
export function ContextMenu({ x, y, entries, onClose }: ContextMenuProps) {
	const items = useMemo(() => normalizeContextMenuEntries(entries), [entries]);
	const menuRef = useRef<HTMLDivElement | null>(null);
	const [position, setPosition] = useState({ left: x, top: y });
	const hasActions = items.some((entry) => !isSeparator(entry));

	// Kept inside the window: measured after layout, before paint.
	// biome-ignore lint/correctness/useExhaustiveDependencies: re-clamp when item count changes menu height
	useLayoutEffect(() => {
		const menu = menuRef.current;
		if (!menu) return;
		const rect = menu.getBoundingClientRect();
		const maxLeft = window.innerWidth - rect.width - VIEWPORT_MARGIN_PX;
		const maxTop = window.innerHeight - rect.height - VIEWPORT_MARGIN_PX;
		setPosition({
			left: Math.max(VIEWPORT_MARGIN_PX, Math.min(x, maxLeft)),
			top: Math.max(VIEWPORT_MARGIN_PX, Math.min(y, maxTop)),
		});
	}, [x, y, items.length]);

	// Focus moves into the menu and returns to the opener unless the chosen action moved focus to
	// another live control or dialog.
	useEffect(() => {
		if (!hasActions) return;
		const menu = menuRef.current;
		const opener = document.activeElement;
		menu?.focus();
		return () => {
			const active = document.activeElement;
			const focusStayedInMenuOrBody =
				!active || active === document.body || Boolean(menu?.contains(active));
			if (focusStayedInMenuOrBody && opener instanceof HTMLElement && opener.isConnected) {
				opener.focus();
			}
		};
	}, [hasActions]);

	useEffect(() => {
		if (!hasActions) return;
		const closeOutside = (event: Event) => {
			if (event.target instanceof Node && menuRef.current?.contains(event.target)) return;
			onClose();
		};
		const closeOnWheelOutside = (event: WheelEvent) => {
			if (event.target instanceof Node && menuRef.current?.contains(event.target)) return;
			onClose();
		};
		// Captured on the document so Escape closes the menu even after a click on padding or a
		// separator drops focus to <body> (issue #1015), without reaching a dialog underneath.
		const onDocKeyDown = (event: KeyboardEvent) => {
			if (event.key !== "Escape") return;
			event.preventDefault();
			event.stopPropagation();
			onClose();
		};
		document.addEventListener("pointerdown", closeOutside, true);
		document.addEventListener("contextmenu", closeOutside, true);
		document.addEventListener("keydown", onDocKeyDown, true);
		window.addEventListener("wheel", closeOnWheelOutside, { passive: true });
		window.addEventListener("blur", onClose);
		window.addEventListener("resize", onClose);
		return () => {
			document.removeEventListener("pointerdown", closeOutside, true);
			document.removeEventListener("contextmenu", closeOutside, true);
			document.removeEventListener("keydown", onDocKeyDown, true);
			window.removeEventListener("wheel", closeOnWheelOutside);
			window.removeEventListener("blur", onClose);
			window.removeEventListener("resize", onClose);
		};
	}, [hasActions, onClose]);

	if (!hasActions) return null;

	const handleKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
		// The menu is modal while it is open: a dialog under it must not also hear an arrow key
		// or Enter (the project list opens its highlighted row on Enter), and window-level editor
		// shortcuts (Space play/pause, Delete, Tab, arrows) must not fire beneath it.
		event.stopPropagation();
		event.nativeEvent.stopPropagation();
		if (event.key === "Escape" || event.key === "Tab") {
			event.preventDefault();
			onClose();
			return;
		}
		if (event.key === "Home" || event.key === "End") {
			event.preventDefault();
			const rows = event.currentTarget.querySelectorAll<HTMLElement>('[role="menuitem"]');
			(event.key === "Home" ? rows[0] : rows[rows.length - 1])?.focus();
			return;
		}
		moveMenuFocus(event);
	};

	return createPortal(
		<div
			ref={menuRef}
			className={styles.menu}
			role="menu"
			aria-orientation="vertical"
			tabIndex={-1}
			style={{ left: position.left, top: position.top }}
			onPointerDown={(event) => {
				if (!(event.target instanceof Element && event.target.closest('[role="menuitem"]'))) {
					event.preventDefault();
				}
			}}
			onKeyDown={handleKeyDown}
			onContextMenu={(event) => {
				event.preventDefault();
				event.stopPropagation();
			}}
		>
			{items.map((entry) =>
				isSeparator(entry) ? (
					<div key={entry.id} className={styles.separator} role="separator" />
				) : (
					<button
						key={entry.id}
						type="button"
						role="menuitem"
						aria-keyshortcuts={entry.ariaKeyShortcuts}
						className={`${styles.row}${entry.danger ? ` ${styles.danger}` : ""}`}
						onClick={() => {
							onClose();
							void entry.onSelect();
						}}
					>
						{entry.icon}
						<span>{entry.label}</span>
						{entry.shortcut ? (
							<kbd aria-hidden="true" dir="ltr" className={styles.shortcut}>
								{entry.shortcut}
							</kbd>
						) : null}
					</button>
				),
			)}
		</div>,
		document.body,
	);
}

/** The position and subject of the open menu, and the handler that opens it. */
export function useContextMenu<T>() {
	const [state, setState] = useState<{ x: number; y: number; data: T } | null>(null);
	const openAt = useCallback((event: ReactMouseEvent, data: T) => {
		// Stopped here so the surface under this one (the timeline under a clip, the preview
		// under an overlay) does not open its own menu on top.
		event.preventDefault();
		event.stopPropagation();
		setState({ x: event.clientX, y: event.clientY, data });
	}, []);
	const close = useCallback(() => setState(null), []);
	return { state, openAt, close };
}
