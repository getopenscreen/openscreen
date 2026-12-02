import { useEffect, useState } from "react";
import {
	type EditableCursorAvailability,
	editableCursorAvailability,
} from "@/lib/editableCursorAvailability";
import { getPlatform } from "@/utils/platformUtils";

/** Hide the row until the native helper answers. */
export function useEditableCursorAvailability(): EditableCursorAvailability {
	const [availability, setAvailability] = useState<EditableCursorAvailability>("hidden");

	useEffect(() => {
		let cancelled = false;
		void editableCursorAvailability(getPlatform(), window.electronAPI).then((result) => {
			if (!cancelled) setAvailability(result);
		});
		return () => {
			cancelled = true;
		};
	}, []);

	return availability;
}
