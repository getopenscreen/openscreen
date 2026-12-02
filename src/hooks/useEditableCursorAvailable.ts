import { useEffect, useState } from "react";
import {
	type EditableCursorAvailability,
	editableCursorAvailability,
} from "@/lib/editableCursorAvailability";
import { getPlatform } from "@/utils/platformUtils";

/** Show the cursor capability without making recording wait for the probe. */
export function useEditableCursorAvailability(): EditableCursorAvailability {
	const [availability, setAvailability] = useState<EditableCursorAvailability>("hidden");

	useEffect(() => {
		let cancelled = false;
		let hasRecordingResult = false;
		const platform = getPlatform();
		const api = window.electronAPI;
		const unsubscribe =
			platform === "linux"
				? api?.onLinuxEditableCursorSupportChanged?.((supported) => {
						hasRecordingResult = true;
						setAvailability(supported ? "supported" : "unsupported");
					})
				: undefined;
		const update = (result: EditableCursorAvailability) => {
			// An older hint or probe answer must not replace what the recorder just learned.
			if (!cancelled && !hasRecordingResult) setAvailability(result);
		};
		void editableCursorAvailability(platform, api, update).then(update);
		return () => {
			cancelled = true;
			unsubscribe?.();
		};
	}, []);

	return availability;
}
