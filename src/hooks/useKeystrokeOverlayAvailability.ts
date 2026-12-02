import { useEffect, useState } from "react";

export type KeystrokeOverlayAvailability = {
	available: boolean;
	reason:
		| "env-disabled"
		| "macos-display"
		| "windows-click-through"
		| "unsupported-platform"
		| null;
};

/**
 * Whether keystroke badges can be shown without ending up in the saved video.
 *
 * The answer comes from the main process pre-flight check that also gates the
 * overlay and its keyboard hook. Defaults to unavailable until it arrives:
 * offering a toggle that leaks passwords is worse than a late-enabled one.
 */
export function useKeystrokeOverlayAvailability(): KeystrokeOverlayAvailability {
	const [availability, setAvailability] = useState<KeystrokeOverlayAvailability>({
		available: false,
		reason: null,
	});

	useEffect(() => {
		let cancelled = false;
		void window.electronAPI
			?.getKeystrokeOverlayAvailability?.()
			.then((answer) => {
				if (!cancelled && answer) setAvailability(answer);
			})
			.catch((error) => {
				console.warn("[rec-stage] failed to read keystroke overlay availability:", error);
			});
		return () => {
			cancelled = true;
		};
	}, []);

	return availability;
}
