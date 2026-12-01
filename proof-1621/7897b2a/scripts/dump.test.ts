// Throwaway (#1621 proof, never committed): the clips, scene and params `openscreen export`
// hands to exportMulti for each project, built by this tree's own code.
import fs from "node:fs";
import path from "node:path";
import { test } from "vitest";
import { loadDocumentProject } from "@/cli/exportProject";
import {
	collectEffectiveClipDims,
	pickExtremeDims,
	resolveAspectRatioValue,
} from "@/lib/ai-edition/document/outputFormat";
import { getEditorSettings } from "@/lib/ai-edition/store/editorSettings";
import { calculateMp4ExportSettings } from "@/lib/exporter/mp4ExportSettings";
import { buildNativeClipList, buildSceneDescription } from "@/native/sceneDescription";

test("dump", async () => {
	const dir = process.env.PROOF_PROJECTS as string;
	const out = process.env.PROOF_OUT as string;
	fs.mkdirSync(out, { recursive: true });
	for (const f of fs.readdirSync(dir)) {
		const p = await loadDocumentProject(JSON.parse(fs.readFileSync(path.join(dir, f), "utf8")), () => {
			throw new Error("probe");
		});
		const doc = p.document;
		const s = pickExtremeDims(collectEffectiveClipDims(doc), "smallest") ?? p.sourceDims;
		const dims = calculateMp4ExportSettings({
			quality: p.editor.exportQuality,
			sourceWidth: s.width,
			sourceHeight: s.height,
			aspectRatioValue: resolveAspectRatioValue(doc, getEditorSettings(doc).aspectRatio),
			frameRate: undefined,
		});
		process.env.VITE_PUBLIC = path.resolve("public");
		const { resolveSceneAssetPaths } = await import(
			"../../electron/native-bridge/services/compositorViewService"
		);
		const scene = JSON.parse(resolveSceneAssetPaths(JSON.stringify(buildSceneDescription(doc))));
		fs.writeFileSync(
			path.join(out, f.replace(".openscreen", ".json")),
			JSON.stringify({
				clips: buildNativeClipList(doc),
				cursorPath: `${doc.assets[0].originalPath}.cursor.json`,
				scene: JSON.stringify(scene),
				params: { fps: 60, width: dims.width, height: dims.height, codec: "h264", bitrate: dims.bitrate },
			}),
		);
	}
}, 60000);
