/** Distance travelled since the editor reached the top of the viewport.
 * The last frame coincides with the point where the stage stops sticking. */
export function editorScroll(top: number, height: number, stageHeight: number) {
	const span = Math.max(1, height - stageHeight);
	return { span, offset: Math.min(span, Math.max(0, -top)) };
}

/** A short, refresh-rate-independent catch-up for wheel and trackpad increments. */
export function followScroll(current: number, target: number, elapsed: number): number {
	if (Math.abs(target - current) < 0.5) return target;
	return current + (target - current) * (1 - Math.exp(-Math.min(elapsed, 64) / 36));
}
