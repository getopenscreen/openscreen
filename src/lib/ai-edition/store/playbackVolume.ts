import { create } from "zustand";
import { persist } from "zustand/middleware";

export const PLAYBACK_VOLUME_LIMIT_DB = 12;

/** Listening level on this machine, independent of the project's export level. */
export const usePlaybackVolume = create<{
	gainDb: number;
	setGainDb: (gainDb: number) => void;
}>()(
	persist(
		(set) => ({
			gainDb: 0,
			setGainDb: (gainDb) =>
				set({
					gainDb: Math.max(-PLAYBACK_VOLUME_LIMIT_DB, Math.min(PLAYBACK_VOLUME_LIMIT_DB, gainDb)),
				}),
		}),
		{ name: "openscreen-playback-volume" },
	),
);
