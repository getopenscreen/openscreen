import { cleanup, render, screen } from "@testing-library/react";
import { userEvent } from "@vitest/browser/context";
import { afterEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { I18nProvider } from "@/contexts/I18nContext";
import type { ArrowObject } from "../model/types";
import { EditorSession } from "../session/EditorSession";
import { EditorSessionProvider } from "../session/sessionStore";
import { EditorShell } from "./EditorShell";

afterEach(cleanup);

function image(width: number, height: number): string {
	const canvas = document.createElement("canvas");
	canvas.width = width;
	canvas.height = height;
	const context = canvas.getContext("2d");
	if (!context) throw new Error("Canvas is unavailable.");
	context.fillStyle = "#ffffff";
	context.fillRect(0, 0, width, height);
	return canvas.toDataURL("image/png");
}

async function mount() {
	const session = await EditorSession.open(image(400, 240), "test.png");
	session.setViewport(800, 400);
	const onSave = vi.fn(async () => true);
	render(
		<I18nProvider>
			<TooltipProvider>
				<EditorSessionProvider session={session}>
					<EditorShell onSave={onSave}>
						<input data-testid="note" />
					</EditorShell>
				</EditorSessionProvider>
			</TooltipProvider>
		</I18nProvider>,
	);
	return { session, onSave };
}

/** A key pressed down on an element, as the editor's own key listener sees it. */
function key(target: Element, key: string, modifiers: KeyboardEventInit = {}) {
	target.dispatchEvent(
		new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...modifiers }),
	);
}

const arrow: ArrowObject = {
	id: "arrow-1",
	kind: "arrow",
	x: 40,
	y: 30,
	rotation: 0,
	color: "#ef4444",
	strokeWidth: 4,
	points: [0, 0, 80, 40],
};

describe("image editor shell", () => {
	it("switches tools from the Draw menu", async () => {
		const { session } = await mount();

		await userEvent.click(screen.getByRole("button", { name: "Draw" }));
		await userEvent.click(await screen.findByRole("menuitem", { name: "Arrow" }));

		expect(session.snapshot.tool).toBe("arrow");
	});

	it("picks the selection outline from the Select menu", async () => {
		const { session } = await mount();

		await userEvent.click(screen.getByRole("button", { name: "Select" }));
		await userEvent.click(await screen.findByRole("menuitem", { name: "Ellipse" }));

		expect(session.snapshot.selectionShape).toBe("ellipse");
	});

	it("zooms from the toolbar and shows the zoom", async () => {
		const { session } = await mount();

		await userEvent.click(screen.getByRole("button", { name: "Zoom in" }));
		expect(session.snapshot.zoom).toBe(1.25);
		expect(screen.getByRole("button", { name: "Zoom level" }).textContent).toBe("125%");

		await userEvent.click(screen.getByRole("button", { name: "Zoom level" }));
		await userEvent.click(await screen.findByRole("menuitem", { name: "Fit window" }));

		// 400 × 240 in an 800 × 400 viewport: the height is the limiting side.
		expect(session.snapshot.zoom).toBeCloseTo(5 / 3);
	});

	it("undoes and redoes from the Edit menu, which is greyed out when it cannot", async () => {
		const { session } = await mount();
		const pick = async (name: RegExp) => {
			await userEvent.click(screen.getByRole("button", { name: "Edit" }));
			const item = await screen.findByRole("menuitem", { name });
			const disabled = item.getAttribute("aria-disabled") === "true";
			// A greyed-out entry cannot be clicked; leave the menu the way a user would.
			if (disabled) await userEvent.keyboard("{Escape}");
			else await userEvent.click(item);
			return disabled;
		};

		expect(await pick(/^Undo/)).toBe(true);

		session.addObject(arrow);
		expect(await pick(/^Undo/)).toBe(false);
		expect(session.document.objects).toEqual([]);
		expect(await pick(/^Redo/)).toBe(false);
		expect(session.document.objects).toEqual([arrow]);
	});

	it("takes single keys, but not while the user is typing or a button would use them", async () => {
		const { session } = await mount();

		key(document.body, "0");
		expect(session.snapshot.zoom).toBeCloseTo(5 / 3);
		key(document.body, "1");
		expect(session.snapshot.zoom).toBe(1);
		key(document.body, "+");
		expect(session.snapshot.zoom).toBe(1.25);
		key(document.body, "-");
		expect(session.snapshot.zoom).toBe(1);

		key(document.body, "3");
		expect(session.snapshot.zoom).toBe(3);
		// Space on a focused button belongs to the button, not to the zoom.
		screen.getByRole("button", { name: "Save" }).focus();
		key(document.activeElement ?? document.body, " ");
		expect(session.snapshot.zoom).toBe(3);

		// Digits typed into a field belong to the field.
		const note = screen.getByTestId("note");
		(note as HTMLInputElement).focus();
		await userEvent.type(note, "02");
		expect(session.snapshot.zoom).toBe(3);
		expect((note as HTMLInputElement).value).toBe("02");
	});

	it("undoes and redoes from the keyboard, but not while the user is typing", async () => {
		const { session } = await mount();
		session.addObject(arrow);

		key(document.body, "z", { ctrlKey: true });
		expect(session.document.objects).toEqual([]);
		key(document.body, "z", { ctrlKey: true, shiftKey: true });
		expect(session.document.objects).toEqual([arrow]);

		const note = screen.getByTestId("note");
		(note as HTMLInputElement).focus();
		key(note, "z", { ctrlKey: true });
		expect(session.document.objects).toEqual([arrow]);
	});

	it("shows whether the image is saved and saves it from the toolbar", async () => {
		const { session, onSave } = await mount();
		expect(screen.getByText("Saved")).toBeTruthy();

		session.addObject(arrow);
		await vi.waitFor(() => expect(screen.getByText("Unsaved")).toBeTruthy());

		await userEvent.click(screen.getByRole("button", { name: "Save" }));
		expect(onSave).toHaveBeenCalled();
	});
});
