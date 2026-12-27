import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const exec = promisify(execFile);
const capture =
	process.env.CAPTURE_SCRIPT ??
	fileURLToPath(
		new URL("../plugin/skills/openscreen-capture/scripts/capture.mjs", import.meta.url),
	);

for (const mode of [
	"ordinary",
	"navigation",
	"reject",
	"unanswered",
	"navigation-click",
	"history-start",
	"history-click",
	"initial-open",
	"replacement-open",
	"detach",
	"detach-timeout",
	"stop",
	"persistent",
]) {
	test(mode, { timeout: 35000 }, async (t) => {
		const dir = await mkdtemp(join(process.env.RUSUBAN_WORK ?? process.cwd(), "capture-test-"));
		t.after(() => rm(dir, { recursive: true, force: true }));
		const server = createServer((request, response) => {
			const second = request.url === "/b";
			const delayedDestinationPaint = second && mode === "stop";
			const updatesUrl = second ? mode === "history-click" : mode === "history-start";
			setTimeout(
				() => {
					response.setHeader("Content-Type", "text/html");
					response.end(
						`<body style="background:${second && !delayedDestinationPaint ? "blue" : "red"}">
						<script>
							onmousedown = () => document.body.style.background = "#00ff00";
							${delayedDestinationPaint ? 'setTimeout(() => { document.body.style.background = "blue"; }, 350)' : ""}
							${updatesUrl ? 'let step = 0; setInterval(() => history.replaceState(null, "", "?step=" + ++step), 10);' : ""}
						</script>`,
					);
				},
				second ? (mode === "navigation-click" ? 30 : 800) : 0,
			);
		});
		await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
		t.after(() => new Promise((resolve) => server.close(resolve)));
		const storyboard = join(dir, "storyboard.mjs");
		await writeFile(
			storyboard,
			`
import { execFileSync } from "node:child_process";

export const url = "http://127.0.0.1:${server.address().port}/a";
export const viewport = { width: 160, height: 90 };
const mode = ${JSON.stringify(mode)};
let navigate = false;
let injected = false;
let openFailed = false;
let waitingForDestination = false;
let signalInjection;
const injection = new Promise((resolve) => { signalInjection = resolve; });
let signalDestinationScreenshot;
const destinationScreenshot = new Promise((resolve) => { signalDestinationScreenshot = resolve; });
export function prepare(page) {
	if (mode === "ordinary" || mode === "navigation" || mode.startsWith("history-")) return;
	const context = page.context();
	const open = context.newCDPSession.bind(context);
	context.newCDPSession = async (...args) => {
		if (!openFailed && (mode === "initial-open" || (mode === "replacement-open" && injected))) {
			openFailed = true;
			throw new Error("Injected session creation failure");
		}
		const session = await open(...args);
		const detach = session.detach.bind(session);
		session.detach = async () => {
			if (mode === "detach") throw new Error("Injected detach failure");
			if (mode === "detach-timeout") return new Promise(() => {});
			await detach();
		};
		const send = session.send.bind(session);
		let interrupted = false;
		session.send = async (method, params) => {
			if (method === "Page.captureScreenshot" && navigate && (!injected || interrupted || mode === "persistent" || mode === "stop")) {
				injected = true;
				interrupted = true;
				signalInjection();
				if (mode !== "unanswered" && mode !== "navigation-click" && mode !== "stop") {
					throw new Error("Protocol error (Page.captureScreenshot): Not attached to an active page");
				}
				return new Promise(() => {});
			}
			const response = await send(method, params);
			if (waitingForDestination && method === "Page.captureScreenshot") {
				const pixel = execFileSync(process.env.FFMPEG ?? "ffmpeg", [
					"-v", "error", "-f", "image2pipe", "-i", "pipe:0",
					"-vf", "scale=1:1,format=rgb24", "-frames:v", "1", "-f", "rawvideo", "-",
				], { input: Buffer.from(response.data, "base64") });
				if (pixel[2] > 200 && pixel[0] < 30) {
					waitingForDestination = false;
					signalDestinationScreenshot();
				}
			}
			return response;
		};
		return session;
	};
}
export async function run(s) {
	if (mode === "ordinary" || mode === "history-start") return;
	navigate = mode !== "stop";
	if (mode === "navigation-click") await injection;
	await s.page.goto(new URL("/b", url).href, { waitUntil: "domcontentloaded" });
	if (mode === "unanswered") await s.wait(700);
	if (mode === "navigation-click" || mode === "history-click") await s.click();
	if (mode === "stop") {
		// DOMContentLoaded can precede the first screenshot of the destination.
		// Stall only after a blue frame, then let the storyboard stop with a request pending.
		waitingForDestination = true;
		await destinationScreenshot;
		navigate = true;
		await injection;
	}
}
`,
		);
		const video = join(dir, "take.mp4");
		const run = exec(process.execPath, [capture, storyboard, video], {
			env: { ...process.env, TEMP: dir, TMP: dir, TMPDIR: dir },
			timeout: 20000,
		});
		if (mode === "persistent") {
			await assert.rejects(run, (error) => {
				assert.equal(error.code, 1);
				assert.equal(error.stderr.match(/Retrying screenshot/g)?.length, 2);
				assert.match(error.stderr, /Not attached to an active page/);
				return true;
			});
			return;
		}
		const { stderr, stdout } = await run;
		if (mode === "reject") assert.match(stderr, /Retrying screenshot after:.*Not attached/);
		if (mode === "unanswered" || mode === "navigation-click")
			assert.match(stderr, /Retrying screenshot after:.*timed out/);
		if (mode.endsWith("-open"))
			assert.match(stderr, /Retrying screenshot after:.*session creation failure/);
		if (mode === "detach")
			assert.match(stderr, /Screenshot session cleanup:.*Injected detach failure/);
		if (mode === "detach-timeout") assert.match(stderr, /Screenshot session cleanup:.*timed out/);
		const { clicksAtSec, seconds } = JSON.parse(stdout);
		const clicks = mode === "navigation-click" || mode === "history-click";
		assert.equal(clicksAtSec.length, clicks ? 1 : 0);
		assert.ok(seconds >= 0.8 || mode === "stop");
		const pointer = JSON.parse(await readFile(`${video}.pointer.json`, "utf8"));
		assert.ok(pointer.events.length > 0);
		const frames = execFileSync(process.env.FFMPEG ?? "ffmpeg", [
			"-v",
			"error",
			"-i",
			video,
			"-vf",
			"scale=1:1,format=rgb24",
			"-f",
			"rawvideo",
			"-",
		]);
		assert.ok(frames.length >= 6);
		assert.ok(frames[0] > 200 && frames[2] < 30, "first frame is red");
		const lastFrame = frames.subarray(-3);
		if (clicks) {
			let blue = -1;
			let green = -1;
			for (let i = 0; i < frames.length; i += 3) {
				if (blue === -1 && frames[i + 2] > 200) blue = i / 3;
				if (green === -1 && frames[i + 1] > 200) green = i / 3;
			}
			assert.ok(blue >= 0 && green > blue, "destination is visible before the click response");
			const click = pointer.events.find((event) => event.click);
			assert.ok(Math.abs((green * 1000) / 30 - click.at) < 200, "click matches its response");
			return;
		}
		if (mode === "ordinary" || mode === "history-start") {
			assert.ok(lastFrame[0] > 200 && lastFrame[2] < 30, "last frame is red");
		} else {
			assert.ok(
				lastFrame[2] > 200 && lastFrame[0] < 30,
				`last frame is blue (RGB ${[...lastFrame]})`,
			);
		}
	});
}
