import { toastText } from "@/i18n/toastText";
import { nativeBridgeClient } from "@/native/client";
import { useProjectStore } from "./store/projectStore";

/** The name every auto-created project gets, matching the New project dialog's default. */
export function defaultProjectTitle(): string {
	return toastText("editor", "newProjectDialog.defaultTitle");
}

export type ImportMediaOutcome =
	| { status: "canceled" }
	| { status: "picker-failed"; message: string }
	| { status: "imported"; label: string; projectId: string; createdProject: boolean }
	| { status: "failed"; error: unknown; createdProject: boolean; cleanedUp: boolean };

function basename(path: string): string {
	return path.split(/[\\/]/).pop() || path;
}

/**
 * Pick a video or image and add it to the open project, creating one first when
 * there is none. The picker opens before any project is created, so cancelling
 * leaves nothing behind. If the asset cannot be added to a project this call
 * created and that project is still empty, it is deleted again.
 */
export async function importMediaWithProject(): Promise<ImportMediaOutcome> {
	const picker = await window.electronAPI?.openVideoFilePicker();
	if (!picker || picker.canceled) return { status: "canceled" };
	if (!picker.success) {
		return picker.message
			? { status: "picker-failed", message: picker.message }
			: { status: "canceled" };
	}
	if (!picker.path) return { status: "canceled" };

	const store = useProjectStore.getState();
	let projectId = store.projectId;
	let createdProject = false;
	try {
		if (!projectId) {
			const doc = await store.createProject(defaultProjectTitle());
			projectId = doc.project.id;
			createdProject = true;
		}
		const label = picker.name || basename(picker.path);
		const asset = await store.addAsset(picker.path, label);
		if (!asset) throw new Error("No project loaded");
		return { status: "imported", label, projectId, createdProject };
	} catch (error) {
		const cleanedUp = createdProject && projectId ? await removeEmptyProject(projectId) : false;
		return { status: "failed", error, createdProject, cleanedUp };
	}
}

async function removeEmptyProject(projectId: string): Promise<boolean> {
	const state = useProjectStore.getState();
	if (state.projectId !== projectId || (state.document?.assets.length ?? 0) > 0) return false;
	try {
		const result = await nativeBridgeClient.aiEdition.delete(projectId, "keep");
		if (!result.success) return false;
		if (useProjectStore.getState().projectId === projectId) useProjectStore.getState().clear();
		return true;
	} catch {
		return false;
	}
}
