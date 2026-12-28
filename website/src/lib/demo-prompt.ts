// The same request works from the homepage and the guides, in any capable coding agent.
export const DEMO_PROMPT = `Make a short product demo of the feature we just built. Use our conversation and project to find the app and the key benefit. If unclear, ask which window or URL to show. Use my language.

Check for OpenScreen and its MCP tools. If needed, ask before installing or updating from https://github.com/getopenscreen/openscreen/releases/latest for this OS and CPU. If that release lacks openscreen-mcp, check the same repository's releases for a compatible build and ask me before using it. Verify the package checksum.

Open the desktop app. Reuse a working connection or, with my approval, run the bundled openscreen-mcp --allow-edits via local stdio for this session. Check tools/list and call getSkill with name "openscreen-demo". Follow the installed schemas.

Plan three shots. Use demo data. Use listSources to identify a unique window, then startRecording on that window only with microphone, camera and systemAudio off. Operate the app yourself. Use the projectId returned by stopRecording, createCheckpoint, then addZoom and addAnnotation for short labels. Use exportVideo with a new absolute local MP4 path at 1080p. Review the exported file with getFrames, fix any issues and give me its path.

If blocked, ask for the specific permission or step you need. Offer narration or an avatar as optional extras. Ask before using my camera, microphone, voice or avatar, sending media to a service, spending money or publishing.`;

export async function copyDemoPrompt(clipboard: Pick<Clipboard, "writeText"> | undefined) {
	if (!clipboard) return false;
	try {
		await clipboard.writeText(DEMO_PROMPT);
		return true;
	} catch {
		// Browser policy or a denied permission. The caller offers a selectable copy.
		return false;
	}
}
