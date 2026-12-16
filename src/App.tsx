import { lazy, Suspense, useEffect, useState } from "react";
import "./styles/fonts.css";
import "./styles/design-tokens.css";
import { installBrowserShims } from "./native/browserShim";

installBrowserShims();

import { CountdownOverlay } from "./components/launch/CountdownOverlay.tsx";
import { FloatingCameraPreview } from "./components/launch/FloatingCameraPreview";
import { HotkeyNotificationOverlay } from "./components/launch/HotkeyNotificationOverlay";
import { LaunchWindow } from "./components/launch/LaunchWindow";
import { NotesWindow } from "./components/launch/NotesWindow.tsx";
import { SourceSelector } from "./components/launch/SourceSelector";
import { PermissionsWindow } from "./components/permissions/PermissionsWindow";
import { Toaster } from "./components/ui/sonner";
import { TooltipProvider } from "./components/ui/tooltip";
import { EditorDialogsProvider } from "./contexts/EditorDialogsContext";
import { useScopedT } from "./contexts/I18nContext";
import { ShortcutsProvider } from "./contexts/ShortcutsContext";
import { loadAllCustomFonts } from "./lib/customFonts";
import { registerTextFontFaces } from "./lib/textFonts";

const VideoEditorEntry = lazy(() =>
	import("./components/ai-edition/AiEditionShell").then((module) => ({
		default: module.default,
	})),
);
const CliExportRunner = lazy(() => import("./cli/CliExportRunner"));
const CliRecordRunner = lazy(() => import("./cli/CliRecordRunner"));
const CliSourcesRunner = lazy(() => import("./cli/CliSourcesRunner"));
const CliCaptionsRunner = lazy(() => import("./cli/CliCaptionsRunner"));
const ShortcutsConfigDialog = lazy(() =>
	import("./components/video-editor/ShortcutsConfigDialog").then((module) => ({
		default: module.ShortcutsConfigDialog,
	})),
);
const ShortcutsWindow = lazy(() =>
	import("./components/launch/ShortcutsWindow").then((module) => ({
		default: module.ShortcutsWindow,
	})),
);
const ProviderSettingsDialog = lazy(() =>
	import("./components/ai-edition/ProviderSettings").then((module) => ({
		default: module.ProviderSettingsDialog,
	})),
);

export default function App() {
	const [windowType, setWindowType] = useState(
		() => new URLSearchParams(window.location.search).get("windowType") || "",
	);
	const showNotes = new URLSearchParams(window.location.search).get("showNotes") === "true";

	const tEditor = useScopedT("editor");

	useEffect(() => {
		const type = new URLSearchParams(window.location.search).get("windowType") || "";
		if (type !== windowType) {
			setWindowType(type);
		}

		if (
			[
				"hud-overlay",
				"source-selector",
				"countdown-overlay",
				"camera-preview",
				"hotkey-notification",
			].includes(type)
		) {
			document.body.style.background = "transparent";
			document.documentElement.style.background = "transparent";
			document.getElementById("root")?.style.setProperty("background", "transparent");
		}

		// HUD is a fixed-size BrowserWindow; pin the document shell and hide overflow
		// so the renderer can't introduce scrollbars (see issue #305).
		if (type === "hud-overlay" || type === "camera-preview" || type === "hotkey-notification") {
			document.documentElement.style.height = "100%";
			document.documentElement.style.overflow = "hidden";
			document.body.style.height = "100%";
			document.body.style.margin = "0";
			document.body.style.overflow = "hidden";
			const root = document.getElementById("root");
			root?.style.setProperty("height", "100%");
			root?.style.setProperty("min-height", "0");
			root?.style.setProperty("overflow", "hidden");
		}
	}, [windowType]);

	useEffect(() => {
		// Load custom fonts on app initialization
		loadAllCustomFonts().catch((error) => {
			console.error("Failed to load custom fonts:", error);
		});
		registerTextFontFaces();
	}, []);

	const content = (() => {
		switch (windowType) {
			case "hud-overlay":
				return (
					<LaunchWindow
						isCompactHud={new URLSearchParams(window.location.search).get("hudWayland") === "1"}
					/>
				);
			case "camera-preview":
				return <FloatingCameraPreview />;
			case "source-selector":
				return <SourceSelector />;
			case "countdown-overlay":
				return <CountdownOverlay />;
			case "hotkey-notification":
				return <HotkeyNotificationOverlay />;
			case "shortcuts":
				return (
					<Suspense fallback={null}>
						<ShortcutsWindow />
					</Suspense>
				);
			case "permissions":
				return <PermissionsWindow />;
			case "cli-export":
				return (
					<Suspense fallback={null}>
						<CliExportRunner />
					</Suspense>
				);
			case "cli-record":
				return (
					<Suspense fallback={null}>
						<CliRecordRunner />
					</Suspense>
				);
			case "cli-sources":
				return (
					<Suspense fallback={null}>
						<CliSourcesRunner />
					</Suspense>
				);
			case "cli-captions":
				return (
					<Suspense fallback={null}>
						<CliCaptionsRunner />
					</Suspense>
				);
			case "editor":
				return (
					<ShortcutsProvider>
						<EditorDialogsProvider>
							<Suspense
								fallback={
									<div className="flex flex-col items-center justify-center gap-3 h-screen bg-[var(--bg)]">
										<svg
											className="animate-spin text-[var(--brand)]"
											xmlns="http://www.w3.org/2000/svg"
											fill="none"
											viewBox="0 0 24 24"
											width={28}
											height={28}
										>
											<circle
												className="opacity-25"
												cx="12"
												cy="12"
												r="10"
												stroke="currentColor"
												strokeWidth="4"
											/>
											<path
												className="opacity-75"
												fill="currentColor"
												d="M4 12a8 8 0 018-8V0C5.373 0 0 5.373 0 12h4z"
											/>
										</svg>
										<span className="text-[var(--muted)] text-sm">{tEditor("loadingEditor")}</span>
									</div>
								}
							>
								<VideoEditorEntry />
								<ShortcutsConfigDialog />
								<ProviderSettingsDialog />
							</Suspense>
						</EditorDialogsProvider>
					</ShortcutsProvider>
				);
			default:
				return (
					<div>
						<div className="w-full h-full bg-background text-foreground">
							<h1>Openscreen</h1>
						</div>
					</div>
				);
		}
	})();

	return (
		<TooltipProvider>
			{showNotes ? <NotesWindow /> : content}
			{/* The HUD mounts its own, placed clear of the bar (LaunchWindow); transient overlays render none. */}
			{windowType !== "hud-overlay" &&
				windowType !== "hotkey-notification" &&
				windowType !== "countdown-overlay" && <Toaster />}
		</TooltipProvider>
	);
}
