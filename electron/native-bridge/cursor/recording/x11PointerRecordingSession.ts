import { type ChildProcess, type SpawnOptions, spawn } from "node:child_process";
import type { Rectangle } from "electron";
import type { CursorRecordingData, CursorRecordingSample } from "../../../../src/native/contracts";
import { clamp } from "../../../../src/utils/math";
import type { CursorRecordingSession } from "./session";
import {
	consumeXevButtonEvents,
	consumeXInputXi2Events,
	hasXInputXi2Motion,
	interactionTypeForButton,
	parseLibinputButtonLine,
} from "./x11PointerParse";
import { readX11PointerPosition } from "./x11PointerPosition";

export interface X11PointerRecordingSessionOptions {
	getDisplayBounds: () => Rectangle | null;
	maxSamples: number;
	sampleIntervalMs: number;
	startTimeMs?: number;
	/** Test injection: a fresh pointer in Electron DIP. */
	getPoint?: () => { x: number; y: number } | null | Promise<{ x: number; y: number } | null>;
	/** Test injection: subscribe to left/middle/right button edges (and, optionally, motion). */
	watchButtons?: (handlers: {
		onPress: (button: number) => void;
		onRelease: (button: number) => void;
		onMotion: () => void;
	}) => () => void;
	/** Test injection: whether the injected watcher reports motion. */
	watcherReportsMotion?: boolean;
}

type SpawnFn = (command: string, args: readonly string[], options: SpawnOptions) => ChildProcess;

const LIBINPUT_MOTION = /\bPOINTER_MOTION/;

const CLICK_WATCHERS: { command: string; args: string[]; kind: "xi2" | "xev" | "libinput" }[] = [
	{ command: "xinput", args: ["test-xi2", "--root"], kind: "xi2" },
	{ command: "xev", args: ["-root", "-event", "button"], kind: "xev" },
	{ command: "libinput", args: ["debug-events"], kind: "libinput" },
];

/**
 * Position + click sampler for Linux X11 (including Xvfb) when the ScreenCast
 * portal has no METADATA cursor mode.
 *
 * Position is a fresh read-only XQueryPointer, converted from pixels to DIP. While the
 * click watcher also reports motion (xinput, libinput), the pointer is only queried
 * after it moved; with xev it is polled at `sampleIntervalMs`.
 * Electron can retain its last in-window pointer while another app is focused;
 * a nonzero cached point is not proof of freshness. Clicks come from the first tool that
 * actually starts: `xinput test-xi2 --root`, then `xev -root -event button`,
 * then `libinput debug-events`.
 */
export class X11PointerRecordingSession implements CursorRecordingSession {
	private samples: CursorRecordingSample[] = [];
	private interval: NodeJS.Timeout | null = null;
	private startTimeMs = 0;
	private stopClickWatcher: (() => void) | null = null;
	private running = false;
	private generation = 0;
	private pendingSamples = new Set<Promise<void>>();
	private movePending = false;
	private pointRetryAtMs = 0;
	private warnedAboutPoint = false;
	// While the click watcher also reports pointer motion, query the pointer only
	// after it moved: each query launches a process, and an idle pointer needs none.
	private watcherReportsMotion = false;
	private movedSinceLastQuery = true;
	private lastMoveQueryMs = 0;
	// When the pointer moved again after standing still; see insertIdleHolds.
	private motionResumedAtMs: number[] = [];

	constructor(
		private readonly options: X11PointerRecordingSessionOptions,
		private readonly spawnFn: SpawnFn = spawn,
	) {}

	async start(): Promise<void> {
		if (this.running) return;
		this.running = true;
		this.generation++;
		this.movePending = false;
		this.movedSinceLastQuery = true;
		this.watcherReportsMotion = false;
		this.lastMoveQueryMs = 0;
		this.motionResumedAtMs = [];
		this.samples = [];
		this.startTimeMs = this.options.startTimeMs ?? Date.now();
		this.captureSample("move");
		this.interval = setInterval(() => {
			this.captureSample("move");
		}, this.options.sampleIntervalMs);
		if (this.options.watchButtons) {
			this.watcherReportsMotion = this.options.watcherReportsMotion ?? false;
			this.stopClickWatcher = this.options.watchButtons({
				onPress: (button) => this.recordButton("press", button),
				onRelease: (button) => this.recordButton("release", button),
				onMotion: () => this.notePointerMotion(),
			});
		} else {
			this.stopClickWatcher = this.startExternalClickWatcher();
		}
	}

	async stop(): Promise<CursorRecordingData> {
		this.running = false;
		if (this.interval) {
			clearInterval(this.interval);
			this.interval = null;
		}
		this.stopClickWatcher?.();
		this.stopClickWatcher = null;
		const recorded = this.samples;
		const motionResumedAtMs = this.motionResumedAtMs;
		await Promise.allSettled([...this.pendingSamples]);
		const samples = this.insertIdleHolds(recorded, motionResumedAtMs);

		return {
			version: 2,
			provider: "none",
			samples,
			assets: [],
		};
	}

	updateCaptureBounds(_bounds: Rectangle): void {
		// Positions are re-read against getDisplayBounds() on every sample.
	}

	private recordButton(kind: "press" | "release", button: number) {
		const interactionType = interactionTypeForButton(kind, button);
		if (!interactionType) {
			return;
		}
		this.captureSample(interactionType);
	}

	/** The pointer moved, so the next tick queries it. */
	private notePointerMotion() {
		if (!this.running) return;
		if (this.watcherReportsMotion && !this.movedSinceLastQuery) {
			const timeMs = Math.max(0, Date.now() - this.startTimeMs);
			if (timeMs - this.lastMoveQueryMs > this.idleGapMs) this.motionResumedAtMs.push(timeMs);
		}
		this.movedSinceLastQuery = true;
	}

	/** A longer silence than this between samples means the pointer stood still. */
	private get idleGapMs() {
		return this.options.sampleIntervalMs * 2;
	}

	/**
	 * Time-ordered samples, with the last position repeated at each moment the pointer
	 * moved again, so the editor holds the cursor through the idle gap instead of easing
	 * it across. Runs once every query has settled: they can finish out of order, and a
	 * repeat taken any earlier could copy a position that was no longer the latest.
	 */
	private insertIdleHolds(recorded: CursorRecordingSample[], motionResumedAtMs: number[]) {
		const samples = recorded.sort((a, b) => a.timeMs - b.timeMs);
		const holds: CursorRecordingSample[] = [];
		let next = 0;
		for (const timeMs of motionResumedAtMs) {
			while (next < samples.length && samples[next].timeMs <= timeMs) next++;
			const last = samples[next - 1];
			if (last && timeMs - last.timeMs > this.idleGapMs) {
				holds.push({ ...last, timeMs, interactionType: "move" });
			}
		}
		return [...samples, ...holds]
			.sort((a, b) => a.timeMs - b.timeMs)
			.slice(-this.options.maxSamples);
	}

	private captureSample(interactionType: CursorRecordingSample["interactionType"]) {
		if (!this.running) return;
		const timeMs = Math.max(0, Date.now() - this.startTimeMs);
		if (interactionType === "move") {
			// Backing off spares a launch per tick; a click is rare and always worth a try.
			if (this.movePending || Date.now() < this.pointRetryAtMs) return;
			if (this.watcherReportsMotion && !this.movedSinceLastQuery) return;
			this.movedSinceLastQuery = false;
			this.lastMoveQueryMs = timeMs;
		}
		const generation = this.generation;
		const point = this.options.getPoint ? this.options.getPoint() : readX11PointerPosition();
		if (!(point instanceof Promise)) {
			this.appendSample(point, interactionType, timeMs);
			return;
		}
		if (interactionType === "move") this.movePending = true;
		const pending: Promise<void> = point
			.then((position) => {
				if (generation === this.generation) this.appendSample(position, interactionType, timeMs);
			})
			.catch((error: unknown) => {
				if (generation !== this.generation) return;
				this.pointRetryAtMs = Date.now() + 5_000;
				// The position is still unknown: retry after the back-off, moved or not.
				this.movedSinceLastQuery = true;
				if (!this.warnedAboutPoint) {
					this.warnedAboutPoint = true;
					console.warn("[cursor-x11] fresh pointer query unavailable; install xdotool", error);
				}
			})
			.finally(() => {
				this.pendingSamples.delete(pending);
				if (generation === this.generation && interactionType === "move") this.movePending = false;
			});
		this.pendingSamples.add(pending);
	}

	private appendSample(
		point: { x: number; y: number } | null,
		interactionType: CursorRecordingSample["interactionType"],
		timeMs: number,
	) {
		if (!point || !Number.isFinite(point.x) || !Number.isFinite(point.y)) return;
		const display = this.options.getDisplayBounds();
		// No authoritative capture geometry means no telemetry, not a guess at
		// whichever monitor currently contains the pointer.
		if (
			!display ||
			!Number.isFinite(display.x) ||
			!Number.isFinite(display.y) ||
			!Number.isFinite(display.width) ||
			!Number.isFinite(display.height) ||
			display.width <= 0 ||
			display.height <= 0
		)
			return;
		const visible =
			point.x >= display.x &&
			point.x < display.x + display.width &&
			point.y >= display.y &&
			point.y < display.y + display.height;
		// Clicks outside the recorded monitor must not become edge clicks.
		if (!visible && interactionType !== "move") return;
		const width = Math.max(1, display.width);
		const height = Math.max(1, display.height);
		this.samples.push({
			timeMs,
			cx: clamp((point.x - display.x) / width, 0, 1),
			cy: clamp((point.y - display.y) / height, 0, 1),
			visible,
			interactionType: interactionType ?? "move",
		});
		if (this.samples.length > this.options.maxSamples) {
			this.samples.shift();
		}
	}

	private startExternalClickWatcher(): () => void {
		let child: ChildProcess | null = null;
		let cancelled = false;
		let buffer = "";
		let kind: (typeof CLICK_WATCHERS)[number]["kind"] | null = null;

		const handleChunk = (chunk: string) => {
			const carriedLength = buffer.length;
			buffer += chunk;
			if (kind === "xi2") {
				if (hasXInputXi2Motion(buffer, carriedLength)) this.notePointerMotion();
				const parsed = consumeXInputXi2Events(buffer);
				buffer = parsed.rest;
				for (const event of parsed.events) {
					this.recordButton(event.kind, event.button);
				}
				return;
			}
			if (kind === "xev") {
				const parsed = consumeXevButtonEvents(buffer);
				buffer = parsed.rest;
				for (const event of parsed.events) {
					this.recordButton(event.kind, event.button);
				}
				return;
			}
			const lines = buffer.split(/\r?\n/);
			buffer = lines.pop() ?? "";
			for (const line of lines) {
				if (LIBINPUT_MOTION.test(line)) this.notePointerMotion();
				const event = parseLibinputButtonLine(line);
				if (event) {
					this.recordButton(event.kind, event.button);
				}
			}
		};

		const tryNext = (index: number) => {
			if (cancelled || index >= CLICK_WATCHERS.length) {
				if (!cancelled && index >= CLICK_WATCHERS.length) {
					console.warn(
						"[cursor-x11] no click watcher started (xinput, xev, and libinput all unavailable); " +
							"pointer motion is still recorded",
					);
				}
				return;
			}
			const spec = CLICK_WATCHERS[index];
			let spawned: ChildProcess;
			try {
				spawned = this.spawnFn(spec.command, spec.args, {
					stdio: ["ignore", "pipe", "pipe"],
				});
			} catch (error) {
				console.warn(`[cursor-x11] ${spec.command} could not start:`, error);
				tryNext(index + 1);
				return;
			}
			child = spawned;
			buffer = "";
			kind = spec.kind;
			if (spec.kind === "xev") {
				console.warn(
					"[cursor-x11] using xev -root; clicks inside a window that selects ButtonPressMask are not reported to the root and will be missed",
				);
			}
			let failed = false;
			// xev is started for buttons only; it reports no motion, so keep polling.
			spawned.once("spawn", () => {
				if (!cancelled && !failed && child === spawned) {
					this.watcherReportsMotion = spec.kind !== "xev";
				}
			});
			const failOver = (reason: unknown) => {
				if (cancelled || failed) {
					return;
				}
				failed = true;
				this.watcherReportsMotion = false;
				this.movedSinceLastQuery = true;
				console.warn(`[cursor-x11] ${spec.command} stopped:`, reason);
				child = null;
				tryNext(index + 1);
			};
			spawned.once("error", (error) => {
				failOver(error);
			});
			spawned.once("exit", (code, signal) => {
				failOver(`exited (code=${code ?? "null"}, signal=${signal ?? "null"})`);
			});
			spawned.stdout?.setEncoding("utf8");
			spawned.stdout?.on("data", (chunk: string) => {
				if (!cancelled && !failed && child === spawned) handleChunk(chunk);
			});
			spawned.stderr?.resume();
		};

		tryNext(0);

		return () => {
			cancelled = true;
			if (child && !child.killed) {
				child.kill("SIGTERM");
			}
			child = null;
		};
	}
}
