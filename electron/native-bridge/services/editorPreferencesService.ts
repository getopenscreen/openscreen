import type { EditorPreferences } from "../../../src/native/contracts";
import type { AppSettingsStore } from "../../app-settings";

/**
 * The image editor's persisted preferences, shared by every editor window:
 * what the mouse wheel does over the image, and later the other Cài đặt.
 */
export class EditorPreferencesService {
	constructor(private readonly settings: AppSettingsStore) {}

	get(): EditorPreferences {
		return this.settings.getEditorPreferences();
	}

	set(patch: Partial<EditorPreferences> | undefined): EditorPreferences {
		return this.settings.setEditorPreferences(patch ?? {});
	}
}
