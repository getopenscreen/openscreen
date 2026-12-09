import fs from "node:fs/promises";
import path from "node:path";
import type { EditorProjectData } from "../../src/components/video-editor/projectPersistence";
import { migrateProjectDataToAxcutDocument } from "../../src/lib/ai-edition/document/migrate";
import {
	type AxcutDocument,
	isAxcutDocumentFile,
	parseDocumentFile,
} from "../../src/lib/ai-edition/schema";
import { relinkProjectMedia } from "../media/projectMediaRelinker";

const videoExtensions = new Set([
	".webm",
	".mp4",
	".mov",
	".avi",
	".mkv",
	".m4v",
	".wmv",
	".flv",
	".ts",
]);
const audioExtensions = new Set([
	".mp3",
	".wav",
	".m4a",
	".aac",
	".flac",
	".ogg",
	".oga",
	".opus",
	".webm",
]);
const imageExtensions = new Set([".png", ".jpg", ".jpeg", ".webp"]);

/** Read a source project without touching its file or the editor's current-project context. */
export async function readEditableProjectForImport(
	filePath: string,
	registryDir: string,
	allowedPath: (filePath: string) => boolean,
): Promise<AxcutDocument> {
	if (path.extname(filePath).toLowerCase() !== ".openscreen") {
		throw new Error("Choose an .openscreen project file");
	}
	const raw = JSON.parse(await fs.readFile(filePath, "utf8"));
	let document: AxcutDocument;
	try {
		const relinked = await relinkProjectMedia(raw, registryDir);
		document = isAxcutDocumentFile(relinked)
			? parseDocumentFile(relinked)
			: migrateProjectDataToAxcutDocument(relinked as EditorProjectData);
	} catch {
		throw new Error("This project format is incompatible with this version of OpenScreen");
	}
	const projectDir = path.dirname(path.resolve(filePath));
	const resolveMedia = async (mediaPath: string, extensions: Set<string>): Promise<string> => {
		const candidates = [
			path.isAbsolute(mediaPath) ? mediaPath : path.resolve(projectDir, mediaPath),
			path.join(projectDir, path.basename(mediaPath)),
		];
		for (const candidate of candidates) {
			if (!allowedPath(candidate) || !extensions.has(path.extname(candidate).toLowerCase()))
				continue;
			if ((await fs.stat(candidate).catch(() => null))?.isFile()) return candidate;
		}
		throw new Error(`Missing or unsupported media: ${path.basename(mediaPath)}`);
	};
	const assets = await Promise.all(
		document.assets.map(async (asset) => ({
			...asset,
			originalPath: await resolveMedia(
				asset.originalPath,
				asset.kind === "audio" ? audioExtensions : videoExtensions,
			),
			...(asset.cameraTrack
				? {
						cameraTrack: {
							...asset.cameraTrack,
							sourcePath: await resolveMedia(asset.cameraTrack.sourcePath, videoExtensions),
						},
					}
				: {}),
		})),
	);
	const shaderEffects = await Promise.all(
		(document.shaderEffects ?? []).map(async (effect) => ({
			...effect,
			...(effect.image
				? {
						image: {
							...effect.image,
							path: await resolveMedia(effect.image.path, imageExtensions),
						},
					}
				: {}),
		})),
	);
	return { ...document, assets, shaderEffects };
}
