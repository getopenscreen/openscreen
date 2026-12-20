// What the right-click menus do with a file, shared by every surface that offers them: the
// media list, the timeline, the preview and the two dialogs. Each action reports a failure in a
// toast and stays quiet on success, except the copy, which says where it put the file.
//
// The paths here come from the open project and go to the main process, which checks them
// again (electron/revealPathGuard.ts). Nothing is built from a path but plain text: a path is
// never put into markup or into a URL.

import { Copy, Download, FolderOpen, type LucideIcon, Video } from "lucide-react";
import { createElement } from "react";
import { toast } from "sonner";
import type { ContextMenuEntryInput } from "@/components/ui/context-menu";
import { getPlatform } from "@/utils/platformUtils";

/** The editor's translator (`useScopedT("editor")`). */
export type Translate = (key: string) => string;

/** One icon size for every row of every menu, as in the app menu. */
export function menuIcon(Icon: LucideIcon) {
	return createElement(Icon, { size: 15, "aria-hidden": true });
}

/** The name of the file manager, in the label of the action that opens it. */
export function revealFolderLabelKey(platform: string = getPlatform()): string {
	if (platform === "win32") return "contextMenu.showInExplorer";
	if (platform === "darwin") return "contextMenu.revealInFinder";
	return "contextMenu.showInFolder";
}

/** What this window can do: the browser shim and a bare test window have no bridge. */
export function getFileActionSupport() {
	const api = typeof window === "undefined" ? undefined : window.electronAPI;
	return {
		reveal: typeof api?.revealInFolder === "function",
		revealProject: typeof api?.revealProjectInFolder === "function",
		projectPath: typeof api?.getProjectFilePath === "function",
		rawCopy: typeof api?.saveRawCopy === "function",
	};
}

export async function revealFileWithFeedback(filePath: string, t: Translate): Promise<void> {
	const reveal = window.electronAPI?.revealInFolder;
	if (!reveal) return;
	try {
		const result = await reveal(filePath);
		if (!result?.success) toast.error(t("contextMenu.revealFailed"));
	} catch {
		toast.error(t("contextMenu.revealFailed"));
	}
}

export async function revealProjectWithFeedback(projectId: string, t: Translate): Promise<void> {
	const reveal = window.electronAPI?.revealProjectInFolder;
	if (!reveal) return;
	try {
		const result = await reveal(projectId);
		if (!result?.success) toast.error(t("contextMenu.revealFailed"));
	} catch {
		toast.error(t("contextMenu.revealFailed"));
	}
}

export async function copyPathWithFeedback(filePath: string, t: Translate): Promise<void> {
	try {
		// Electron denies the renderer's own clipboard write (issue #738): it crosses to main.
		const bridge = window.electronAPI?.copyToClipboard;
		if (bridge) await bridge(filePath);
		else await navigator.clipboard.writeText(filePath);
		toast.success(t("contextMenu.pathCopied"));
	} catch {
		toast.error(t("contextMenu.copyFailed"));
	}
}

export async function copyProjectPathWithFeedback(projectId: string, t: Translate): Promise<void> {
	const lookup = window.electronAPI?.getProjectFilePath;
	if (!lookup) return;
	try {
		const result = await lookup(projectId);
		if (!result?.success || !result.path) {
			toast.error(t("contextMenu.copyFailed"));
			return;
		}
		await copyPathWithFeedback(result.path, t);
	} catch {
		toast.error(t("contextMenu.copyFailed"));
	}
}

export async function saveRawCopyWithFeedback(filePath: string, t: Translate): Promise<void> {
	const save = window.electronAPI?.saveRawCopy;
	if (!save) return;
	try {
		const result = await save(filePath);
		// Cancelling the save dialog is a choice, not a failure.
		if (result?.canceled) return;
		const saved = result?.path;
		if (!result?.success || !saved) {
			toast.error(t("contextMenu.rawCopyFailed"));
			return;
		}
		toast.success(t("contextMenu.rawCopySaved"), {
			action: {
				label: t(revealFolderLabelKey()),
				onClick: () => void revealFileWithFeedback(saved, t),
			},
		});
	} catch {
		toast.error(t("contextMenu.rawCopyFailed"));
	}
}

interface SourceFileEntriesOptions {
	/** The recording or imported file. Nothing is offered for a path that is not there. */
	filePath?: string | null;
	/** The camera track recorded beside it, when there is one. */
	webcamPath?: string | null;
	/** Whether "save a raw copy" applies: not to a file that is only a sound. */
	allowRawCopy?: boolean;
	/** What shows a file, when the surface has its own (a test double, a dialog's prop). */
	onReveal?: (filePath: string) => void;
	t: Translate;
}

/**
 * The file entries every surface shares: show it, show its webcam track, copy its path, save a
 * copy of it. An entry that cannot apply (no path, no bridge, no webcam) is left out, and the
 * menu hides separators it leaves behind.
 */
export function sourceFileEntries({
	filePath,
	webcamPath,
	allowRawCopy = true,
	onReveal,
	t,
}: SourceFileEntriesOptions): ContextMenuEntryInput[] {
	const support = getFileActionSupport();
	const canReveal = support.reveal || !!onReveal;
	const reveal = (target: string) =>
		onReveal ? onReveal(target) : revealFileWithFeedback(target, t);
	return [
		!!filePath &&
			canReveal && {
				id: "reveal-source",
				label: t(revealFolderLabelKey()),
				icon: menuIcon(FolderOpen),
				onSelect: () => reveal(filePath),
			},
		!!webcamPath &&
			webcamPath !== filePath &&
			canReveal && {
				id: "reveal-webcam",
				label: t("contextMenu.showWebcamInFolder"),
				icon: menuIcon(Video),
				onSelect: () => reveal(webcamPath),
			},
		!!filePath && {
			id: "copy-path",
			label: t("contextMenu.copyFilePath"),
			icon: menuIcon(Copy),
			onSelect: () => copyPathWithFeedback(filePath, t),
		},
		!!filePath &&
			allowRawCopy &&
			support.rawCopy && {
				id: "save-raw-copy",
				label: t("contextMenu.saveRawCopy"),
				icon: menuIcon(Download),
				onSelect: () => saveRawCopyWithFeedback(filePath, t),
			},
	];
}

/** The project file's entries: show it, copy its path. */
export function projectFileEntries(projectId: string | null | undefined, t: Translate) {
	const support = getFileActionSupport();
	return [
		!!projectId &&
			support.revealProject && {
				id: "reveal-project",
				label: t("contextMenu.showProjectInFolder"),
				icon: menuIcon(FolderOpen),
				onSelect: () => revealProjectWithFeedback(projectId, t),
			},
		!!projectId &&
			support.projectPath && {
				id: "copy-project-path",
				label: t("contextMenu.copyProjectPath"),
				icon: menuIcon(Copy),
				onSelect: () => copyProjectPathWithFeedback(projectId, t),
			},
	] satisfies ContextMenuEntryInput[];
}
