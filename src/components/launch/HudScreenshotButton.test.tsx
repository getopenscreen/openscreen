// @vitest-environment jsdom
import { fireEvent, render } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "../ui/tooltip";
import { HudLayoutProvider, HudScreenshotButton } from "./HudControls";

describe("HudScreenshotButton", () => {
	it("renders the bar button and fires the region trigger", () => {
		const onClick = vi.fn();
		const view = render(
			<TooltipProvider>
			<HudLayoutProvider value={false}>
				<HudScreenshotButton locked={false} name="Capture a region" tooltip="Capture a region" onClick={onClick} />
			</HudLayoutProvider>
		</TooltipProvider>,
		);
		const button = view.getByTestId("launch-screenshot-button");
		expect(button.getAttribute("aria-label")).toBe("Capture a region");
		expect(button.getAttribute("aria-disabled")).toBeNull();
		fireEvent.click(button);
		expect(onClick).toHaveBeenCalledTimes(1);
	});

	it("stays dimmed and silent while the bar is locked (recording or countdown)", () => {
		const onClick = vi.fn();
		const view = render(
			<TooltipProvider>
			<HudLayoutProvider value={false}>
				<HudScreenshotButton locked name="Capture a region" tooltip="Capture a region" onClick={onClick} />
			</HudLayoutProvider>
		</TooltipProvider>,
		);
		const button = view.getByTestId("launch-screenshot-button");
		expect(button.getAttribute("aria-disabled")).toBe("true");
		fireEvent.click(button);
		expect(onClick).not.toHaveBeenCalled();
	});
});
