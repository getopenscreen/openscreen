import fs from "node:fs/promises";
import path from "node:path";
import type { EditorProjectData } from "../../src/components/video-editor/projectPersistence";
import { migrateProjectDataToAxcutDocument } from "../../src/lib/ai-edition/document/migrate";
import {
	applyProbedDuration,
	clipAwaitsProbedDuration,
} from "../../src/lib/ai-edition/document/timeline";
import {
	type AxcutDocument,
	documentSchema,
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

interface ImportMediaOptions {
	locateMedia?: (declaredPath: string, kind: "video" | "audio" | "image") => Promise<string | null>;
	probeVideoDuration?: (filePath: string) => Promise<number | null>;
}

/** Read a source project without touching its file or the editor's current-project context. */
export async function readEditableProjectForImport(
	filePath: string,
	registryDir: string,
	allowedPath: (filePath: string) => boolean,
	options: ImportMediaOptions = {},
): Promise<AxcutDocument> {
	if (path.extname(filePath).toLowerCase() !== ".openscreen") {
		throw new Error("Choose an .openscreen project file");
	}
	const raw = JSON.parse(await fs.readFile(filePath, "utf8"));
	let document: AxcutDocument;
	try {
		const relinked = await relinkProjectMedia(raw, registryDir, allowedPath);
		document = isAxcutDocumentFile(relinked)
			? parseDocumentFile(relinked)
			: migrateProjectDataToAxcutDocument(relinked as EditorProjectData);
	} catch {
		throw new Error("This project format is incompatible with this version of OpenScreen");
	}
	const projectDir = path.dirname(path.resolve(filePath));
	const resolveMedia = async (
		mediaPath: string,
		extensions: Set<string>,
		kind: "video" | "audio" | "image",
	): Promise<string> => {
		const declared = path.isAbsolute(mediaPath) ? mediaPath : path.resolve(projectDir, mediaPath);
		const valid = async (candidate: string) => {
			if (!allowedPath(candidate) || !extensions.has(path.extname(candidate).toLowerCase())) {
				return false;
			}
			const realPath = await fs.realpath(candidate).catch(() => null);
			return Boolean(
				realPath && allowedPath(realPath) && (await fs.stat(candidate).catch(() => null))?.isFile(),
			);
		};
		if (await valid(declared)) return declared;
		// A same-named file beside the project is not proof it is the recording
		// the document refers to. Registry relinking above verifies its fingerprint;
		// otherwise only an explicit selection may replace the declared path.
		const selected = await options.locateMedia?.(mediaPath, kind);
		if (selected && (await valid(selected))) return selected;
		throw new Error(`Missing or unapproved media: ${path.basename(mediaPath)}`);
	};
	const assets: AxcutDocument["assets"] = [];
	for (const asset of document.assets) {
		assets.push({
			...asset,
			originalPath: await resolveMedia(
				asset.originalPath,
				asset.kind === "audio" ? audioExtensions : videoExtensions,
				asset.kind === "audio" ? "audio" : "video",
			),
			...(asset.cameraTrack
				? {
						cameraTrack: {
							...asset.cameraTrack,
							sourcePath: await resolveMedia(
								asset.cameraTrack.sourcePath,
								videoExtensions,
								"video",
							),
						},
					}
				: {}),
		});
	}
	const shaderEffects: NonNullable<AxcutDocument["shaderEffects"]> = [];
	for (const effect of document.shaderEffects ?? []) {
		shaderEffects.push({
			...effect,
			...(effect.image
				? {
						image: {
							...effect.image,
							path: await resolveMedia(effect.image.path, imageExtensions, "image"),
						},
					}
				: {}),
		});
	}
	let resolved = documentSchema.parse({ ...document, assets, shaderEffects });
	for (const asset of assets) {
		if (
			asset.kind === "audio" ||
			!resolved.timeline.clips.some((clip) =>
				clipAwaitsProbedDuration(clip, asset.id, asset.durationSec),
			)
		)
			continue;
		const duration =
			asset.durationSec && asset.durationSec > 0
				? asset.durationSec
				: await options.probeVideoDuration?.(asset.originalPath);
		if (!duration || !Number.isFinite(duration) || duration <= 0) {
			throw new Error(`Could not determine video duration: ${path.basename(asset.originalPath)}`);
		}
		resolved = documentSchema.parse(applyProbedDuration(resolved, asset.id, duration));
	}
	return resolved;
}
