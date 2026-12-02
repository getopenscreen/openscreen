import { useEffect, useState } from "react";
import {
	type EditableCursorAvailability,
	editableCursorAvailability,
} from "@/lib/editableCursorAvailability";
import { getPlatform } from "@/utils/platformUtils";

/** Show a known default without waiting for the optional live cursor probe. */
export function useEditableCursorAvailability(): EditableCursorAvailability {
	const [availability, setAvailability] = useState<EditableCursorAvailability>("hidden");

	useEffect(() => {
		let cancelled = false;
		const update = (result: EditableCursorAvailability) => {
			if (!cancelled) setAvailability(result);
		};
		void editableCursorAvailability(getPlatform(), window.electronAPI, update).then(update);
		return () => {
			cancelled = true;
		};
	}, []);

	return availability;
}
