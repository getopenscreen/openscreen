// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@/components/ui/tooltip";
import { I18nProvider } from "@/contexts/I18nContext";
import { ShortcutsProvider } from "@/contexts/ShortcutsContext";
import { useProjectStore } from "@/lib/ai-edition/store/projectStore";
import { saveUserPreferences } from "@/lib/userPreferences";
import { TransportBar } from "./TransportBar";

vi.mock("@/native/client", () => ({
	nativeBridgeClient: { aiEdition: {} },
}));

class StubResizeObserver {
	observe = vi.fn();
	unobserve = vi.fn();
	disconnect = vi.fn();
}

function providers(children: ReactNode) {
	return (
		<I18nProvider>
			<ShortcutsProvider>
				<TooltipProvider>{children}</TooltipProvider>
			</ShortcutsProvider>
		</I18nProvider>
	);
}

const clips = [
	{
		id: "clip_a",
		assetId: "asset_1",
		sourceStartSec: 0,
		sourceEndSec: 30,
		timelineStartSec: 0,
		timelineEndSec: 30,
		wordRefs: [],
		origin: "user" as const,
		reason: "",
	},
];

const noop = vi.fn();

describe("TransportBar reads the playhead from the store", () => {
	beforeEach(() => {
		useProjectStore.setState({ currentTimeSec: 0 });
	});

	afterEach(() => {
		cleanup();
		vi.clearAllMocks();
	});

	// The counterpart to useTimeline.test.ts's "not re-rendered by playhead ticks":
	// now that the editor shell no longer subscribes to the playhead, the pieces that
	// DO display it have to pick it up themselves. Nothing here re-renders the parent
	// — the store write alone must move the timecode.
	it("updates the timecode on a store write, with no parent re-render", () => {
		let parentRenders = 0;
		function Parent() {
			parentRenders++;
			return (
				<TransportBar
					playing={false}
					overrideTimeSec={null}
					clips={clips}
					trimRanges={[]}
					speedRegions={[]}
					onTogglePlay={noop}
				/>
			);
		}

		render(providers(<Parent />));
		const rendersAfterMount = parentRenders;
		expect(screen.getByText("0:00.0")).toBeInTheDocument();

		act(() => {
			useProjectStore.getState().setCurrentTime(12.3);
		});

		expect(screen.getByText("0:12.3")).toBeInTheDocument();
		expect(parentRenders).toBe(rendersAfterMount);
	});

	// A timeline scrub drag writes the store on a rAF, so for the frame in between the
	// pointer position is only in `overrideTimeSec` — it has to win over the store.
	it("prefers the live scrub override over the store value", () => {
		useProjectStore.setState({ currentTimeSec: 12.3 });
		render(
			providers(
				<TransportBar
					playing={false}
					overrideTimeSec={4.5}
					clips={clips}
					trimRanges={[]}
					speedRegions={[]}
					onTogglePlay={noop}
				/>,
			),
		);
		expect(screen.getByText("0:04.5")).toBeInTheDocument();
	});
});

describe("TransportBar clock switch", () => {
	beforeEach(() => {
		localStorage.clear();
		vi.stubGlobal("ResizeObserver", StubResizeObserver);
		useProjectStore.setState({ currentTimeSec: 25 });
	});

	afterEach(() => {
		cleanup();
		vi.unstubAllGlobals();
		localStorage.clear();
		// A click puts jsdom's :focus-visible heuristic into pointer mode for the whole document,
		// and the tooltip trigger only opens on a focus that is visible. A key press restores
		// keyboard mode, so the tooltip tests that follow can still open theirs by focus.
		fireEvent.keyDown(document.body, { key: "Tab" });
	});

	// A 5s cut at 10..15 and 2x over 20..30 make the 30s clip a 20s video. At raw 25 the video
	// is at 17.5: 10s kept, 5s kept after the cut, then 5s at 2x is 2.5s.
	const trimRanges = [
		{
			id: "trim_1",
			assetId: "asset_1",
			clipId: "clip_a",
			startSec: 10,
			endSec: 15,
			origin: "user" as const,
			reason: "",
		},
	];
	const speedRegions = [{ startMs: 20_000, endMs: 30_000, speed: 2 }];

	function renderEdited() {
		render(
			providers(
				<TransportBar
					playing={false}
					overrideTimeSec={null}
					clips={clips}
					trimRanges={trimRanges}
					speedRegions={speedRegions}
					onTogglePlay={noop}
				/>,
			),
		);
		return screen.getByRole("button", { name: "Exported video time" });
	}

	// The role=tooltip node is Radix's screen-reader copy: the text alone, without the visible copy.
	async function tooltipText(button: HTMLElement) {
		act(() => button.focus());
		return (await screen.findByRole("tooltip")).textContent;
	}

	it("reads the timeline's clock by default, and gives the exported video's on hover", async () => {
		const clock = renderEdited();
		expect(clock).toHaveAttribute("aria-pressed", "false");
		expect(clock).toHaveAccessibleDescription("0:25.0/0:30.0");
		expect(screen.queryByText("Output")).toBeNull();
		expect(await tooltipText(clock)).toBe(
			"In the exported video: 0:17.5 / 0:20.0. Click to show this time instead",
		);
	});

	it("switches to the exported video's clock on a click, and back on the next", () => {
		const clock = renderEdited();
		act(() => clock.click());
		expect(clock).toHaveAttribute("aria-pressed", "true");
		expect(clock).toHaveTextContent("Output0:17.5/0:20.0");
		expect(clock).toHaveAccessibleDescription("0:17.5/0:20.0");

		act(() => {
			useProjectStore.getState().setCurrentTime(12);
		});
		// Inside the cut: the video is at the edge of what it kept before it.
		expect(clock).toHaveTextContent("Output0:10.0/0:20.0");

		act(() => clock.click());
		expect(clock).toHaveAttribute("aria-pressed", "false");
		expect(clock).toHaveTextContent("0:12.0/0:30.0");
	});

	// Starts on the exported video's clock rather than clicking to it: after a click, focus is not
	// :focus-visible, so the tooltip would not open on it.
	it("explains the exported video's clock while it is shown", async () => {
		saveUserPreferences({ transportClock: "output" });
		const clock = renderEdited();
		expect(await tooltipText(clock)).toBe(
			"Time in the exported video, after cuts and speed changes. Click to show timeline time",
		);
	});

	it("remembers the clock it was switched to", () => {
		const first = renderEdited();
		act(() => first.click());
		cleanup();
		const clock = renderEdited();
		expect(clock).toHaveAttribute("aria-pressed", "true");
		expect(clock).toHaveTextContent("Output0:17.5/0:20.0");
	});
});

describe("TransportBar play button", () => {
	beforeEach(() => {
		vi.stubGlobal("ResizeObserver", StubResizeObserver);
	});

	afterEach(() => {
		cleanup();
		vi.unstubAllGlobals();
		(window as unknown as { electronAPI?: unknown }).electronAPI = undefined;
	});

	function renderTransport(playing: boolean) {
		render(
			providers(
				<TransportBar
					playing={playing}
					overrideTimeSec={null}
					clips={clips}
					trimRanges={[]}
					speedRegions={[]}
					onTogglePlay={noop}
				/>,
			),
		);
	}

	// Opens the tooltip the way the keyboard does, without the hover delay.
	async function openTooltip(button: HTMLElement) {
		act(() => button.focus());
		await screen.findByRole("tooltip");
		return document.querySelector<HTMLElement>('[data-slot="tooltip-content"]');
	}

	// The icon swaps, so the name swaps with it. It is an action, not a toggle: no aria-pressed.
	it("is named for what pressing it does, and swaps with the icon", () => {
		renderTransport(false);
		const play = screen.getByRole("button", { name: "Play" });
		expect(play).not.toHaveAttribute("aria-pressed");
		expect(play).not.toHaveAttribute("title");

		cleanup();
		renderTransport(true);
		expect(screen.getByRole("button", { name: "Pause" })).toBeInTheDocument();
		expect(screen.queryByRole("button", { name: "Play" })).toBeNull();
	});

	it("shows the default binding as a chip, not as text in the name", async () => {
		renderTransport(false);
		const tooltip = await openTooltip(screen.getByRole("button", { name: "Play" }));
		expect(tooltip?.querySelector("kbd")).toHaveTextContent("Space");
		expect(tooltip?.querySelector("kbd")?.previousSibling?.textContent).toBe("Play");
	});

	// Play/Pause is remappable, so a key written into the string would lie after the remap.
	it("shows the binding the user chose", async () => {
		const getShortcuts = vi.fn(async () => ({ playPause: { key: "k" } }));
		(window as unknown as { electronAPI?: unknown }).electronAPI = { getShortcuts };
		renderTransport(true);
		await waitFor(() => expect(getShortcuts).toHaveBeenCalled());
		// Let the saved bindings land in the provider.
		await act(() => Promise.resolve());
		const tooltip = await openTooltip(screen.getByRole("button", { name: "Pause" }));
		expect(tooltip?.querySelector("kbd")).toHaveTextContent("K");
		expect(tooltip?.querySelector("kbd")).not.toHaveTextContent("Space");
	});
});
