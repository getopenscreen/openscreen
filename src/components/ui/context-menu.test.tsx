// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, renderHook, screen } from "@testing-library/react";
import type { MouseEvent as ReactMouseEvent } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
	ContextMenu,
	type ContextMenuEntryInput,
	normalizeContextMenuEntries,
	useContextMenu,
} from "./context-menu";

afterEach(cleanup);

const item = (id: string, onSelect = vi.fn()) => ({ id, label: `Label ${id}`, onSelect });
const separator = (id: string) => ({ type: "separator" as const, id });

describe("normalizeContextMenuEntries", () => {
	it("drops holes and leading, trailing and doubled separators", () => {
		const entries: ContextMenuEntryInput[] = [
			separator("s0"),
			item("a"),
			false,
			separator("s1"),
			null,
			separator("s2"),
			item("b"),
			undefined,
			separator("s3"),
		];
		expect(normalizeContextMenuEntries(entries).map((e) => e.id)).toEqual(["a", "s1", "b"]);
	});

	it("keeps nothing when only separators remain", () => {
		expect(normalizeContextMenuEntries([separator("s0"), false, separator("s1")])).toEqual([]);
	});
});

describe("ContextMenu", () => {
	it("renders nothing when no item applies", () => {
		render(<ContextMenu x={10} y={10} entries={[false, separator("s")]} onClose={vi.fn()} />);
		expect(screen.queryByRole("menu")).toBeNull();
	});

	it("shows its items and runs the chosen one, then closes", () => {
		const onSelect = vi.fn();
		const onClose = vi.fn();
		render(
			<ContextMenu x={10} y={10} entries={[item("a", onSelect), item("b")]} onClose={onClose} />,
		);
		expect(screen.getAllByRole("menuitem")).toHaveLength(2);
		fireEvent.click(screen.getByRole("menuitem", { name: "Label a" }));
		expect(onSelect).toHaveBeenCalledTimes(1);
		expect(onClose).toHaveBeenCalledTimes(1);
	});

	it("renders a label as text, not as markup", () => {
		const label = '<img src=x onerror="alert(1)">.mp4';
		render(
			<ContextMenu
				x={0}
				y={0}
				entries={[{ id: "a", label, onSelect: vi.fn() }]}
				onClose={vi.fn()}
			/>,
		);
		expect(screen.getByRole("menuitem")).toHaveTextContent(label);
		expect(document.querySelector("img")).toBeNull();
	});

	it("closes on Escape", () => {
		const onClose = vi.fn();
		render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
		expect(onClose).toHaveBeenCalledTimes(1);
	});

	it("closes on a pointer press outside, and not on one inside", () => {
		const onClose = vi.fn();
		render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		fireEvent.pointerDown(screen.getByRole("menuitem"));
		expect(onClose).not.toHaveBeenCalled();
		fireEvent.pointerDown(document.body);
		expect(onClose).toHaveBeenCalledTimes(1);
	});

	it("closes on resize and on window blur", () => {
		const onClose = vi.fn();
		render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		fireEvent(window, new Event("resize"));
		fireEvent(window, new Event("blur"));
		expect(onClose).toHaveBeenCalledTimes(2);
	});

	it("moves focus with the arrow keys, wrapping at both ends", () => {
		render(<ContextMenu x={0} y={0} entries={[item("a"), item("b")]} onClose={vi.fn()} />);
		const menu = screen.getByRole("menu");
		const [first, second] = screen.getAllByRole("menuitem");
		fireEvent.keyDown(menu, { key: "ArrowDown" });
		expect(first).toHaveFocus();
		fireEvent.keyDown(menu, { key: "ArrowDown" });
		expect(second).toHaveFocus();
		fireEvent.keyDown(menu, { key: "ArrowDown" });
		expect(first).toHaveFocus();
		fireEvent.keyDown(menu, { key: "End" });
		expect(second).toHaveFocus();
		fireEvent.keyDown(menu, { key: "Home" });
		expect(first).toHaveFocus();
	});

	it("stays inside the window", () => {
		Object.defineProperty(window, "innerWidth", { value: 1000, configurable: true });
		Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
		const rect = { width: 200, height: 100, top: 0, left: 0, right: 200, bottom: 100 };
		const spy = vi
			.spyOn(HTMLElement.prototype, "getBoundingClientRect")
			.mockReturnValue({ ...rect, x: 0, y: 0, toJSON: () => ({}) });
		render(<ContextMenu x={990} y={790} entries={[item("a")]} onClose={vi.fn()} />);
		const menu = screen.getByRole("menu");
		expect(menu.style.left).toBe("792px");
		expect(menu.style.top).toBe("692px");
		spy.mockRestore();
	});

	it("gives focus back to the opener when it goes", () => {
		const opener = document.createElement("button");
		document.body.appendChild(opener);
		opener.focus();
		const { unmount } = render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={vi.fn()} />);
		expect(opener).not.toHaveFocus();
		unmount();
		expect(opener).toHaveFocus();
		opener.remove();
	});

	it("closes on Escape even when focus moved to body, and stops modals underneath from hearing it", () => {
		const onClose = vi.fn();
		const modalListener = vi.fn();
		document.addEventListener("keydown", modalListener);
		render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		document.body.focus();
		fireEvent.keyDown(document.body, { key: "Escape" });
		document.removeEventListener("keydown", modalListener);
		expect(onClose).toHaveBeenCalledTimes(1);
		expect(modalListener).not.toHaveBeenCalled();
	});

	it("restores focus to the opener after an action that does not move focus", () => {
		const opener = document.createElement("button");
		document.body.appendChild(opener);
		opener.focus();
		const onClose = vi.fn();
		const { unmount } = render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		fireEvent.click(screen.getByRole("menuitem", { name: "Label a" }));
		unmount();
		expect(onClose).toHaveBeenCalledTimes(1);
		expect(opener).toHaveFocus();
		opener.remove();
	});

	it("does not steal focus back when an action moves focus to another live control", () => {
		const opener = document.createElement("button");
		const target = document.createElement("button");
		document.body.append(opener, target);
		opener.focus();
		const onClose = vi.fn();
		const { unmount } = render(
			<ContextMenu
				x={0}
				y={0}
				entries={[
					item(
						"a",
						vi.fn(() => target.focus()),
					),
				]}
				onClose={onClose}
			/>,
		);
		fireEvent.click(screen.getByRole("menuitem", { name: "Label a" }));
		unmount();
		expect(onClose).toHaveBeenCalledTimes(1);
		expect(target).toHaveFocus();
		opener.remove();
		target.remove();
	});

	it("stays open when scrolling inside the menu and closes when scrolling outside", () => {
		const onClose = vi.fn();
		render(<ContextMenu x={0} y={0} entries={[item("a")]} onClose={onClose} />);
		fireEvent.wheel(screen.getByRole("menuitem"));
		expect(onClose).not.toHaveBeenCalled();
		fireEvent.wheel(document.body);
		expect(onClose).toHaveBeenCalledTimes(1);
	});

	it("wraps ArrowUp from the menu container straight to the last item", () => {
		render(
			<ContextMenu x={0} y={0} entries={[item("a"), item("b"), item("c")]} onClose={vi.fn()} />,
		);
		const menu = screen.getByRole("menu");
		const items = screen.getAllByRole("menuitem");
		expect(menu).toHaveAttribute("aria-orientation", "vertical");
		fireEvent.keyDown(menu, { key: "ArrowUp" });
		expect(items[2]).toHaveFocus();
	});

	it("shows an optional shortcut hint without changing the accessible item name", () => {
		render(
			<ContextMenu
				x={0}
				y={0}
				entries={[
					{
						id: "a",
						label: "Label a",
						shortcut: "Ctrl + D",
						ariaKeyShortcuts: "Control+D",
						onSelect: vi.fn(),
					},
				]}
				onClose={vi.fn()}
			/>,
		);
		const row = screen.getByRole("menuitem", { name: "Label a" });
		expect(row).toHaveAttribute("aria-keyshortcuts", "Control+D");
		const badge = row.querySelector("kbd");
		expect(badge).toHaveTextContent("Ctrl + D");
		expect(badge).toHaveAttribute("dir", "ltr");
		expect(badge).toHaveAttribute("aria-hidden", "true");
	});

	it("stops native keydown events from bubbling to document or window listeners", () => {
		const docListener = vi.fn();
		const winListener = vi.fn();
		document.addEventListener("keydown", docListener);
		window.addEventListener("keydown", winListener);
		try {
			render(<ContextMenu x={0} y={0} entries={[item("a"), item("b")]} onClose={vi.fn()} />);
			const menu = screen.getByRole("menu");
			for (const key of ["ArrowDown", "Enter", " ", "Tab", "Delete"]) {
				fireEvent.keyDown(menu, { key });
			}
			expect(docListener).not.toHaveBeenCalled();
			expect(winListener).not.toHaveBeenCalled();
		} finally {
			document.removeEventListener("keydown", docListener);
			window.removeEventListener("keydown", winListener);
		}
	});

	it("does not preventDefault when clicking an SVG icon inside a menuitem", () => {
		render(
			<ContextMenu
				x={0}
				y={0}
				entries={[
					{
						id: "a",
						label: "Label a",
						icon: (
							<svg data-testid="menu-icon" aria-hidden="true">
								<title>icon</title>
							</svg>
						),
						onSelect: vi.fn(),
					},
				]}
				onClose={vi.fn()}
			/>,
		);
		const icon = screen.getByTestId("menu-icon");
		const notCanceled = fireEvent.pointerDown(icon);
		expect(notCanceled).toBe(true);
	});

	it("prevents default and stops contextmenu events from bubbling out of the portal", () => {
		const parentContextMenu = vi.fn();
		render(
			<div onContextMenu={parentContextMenu}>
				<ContextMenu x={0} y={0} entries={[item("a")]} onClose={vi.fn()} />
			</div>,
		);
		const row = screen.getByRole("menuitem", { name: "Label a" });
		const notCanceled = fireEvent.contextMenu(row);
		expect(notCanceled).toBe(false);
		expect(parentContextMenu).not.toHaveBeenCalled();
	});
});

describe("useContextMenu", () => {
	it("opens at the pointer with its subject, and closes", () => {
		const { result } = renderHook(() => useContextMenu<string>());
		const preventDefault = vi.fn();
		const stopPropagation = vi.fn();
		act(() => {
			result.current.openAt(
				{ clientX: 12, clientY: 34, preventDefault, stopPropagation } as unknown as ReactMouseEvent,
				"clip-1",
			);
		});
		expect(result.current.state).toEqual({ x: 12, y: 34, data: "clip-1" });
		expect(preventDefault).toHaveBeenCalled();
		expect(stopPropagation).toHaveBeenCalled();
		act(() => result.current.close());
		expect(result.current.state).toBeNull();
	});
});
