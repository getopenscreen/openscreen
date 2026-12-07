/**
 * Undo and redo for one editor tab. A history is immutable: every function
 * returns a new history and leaves the one it was given intact, so React state
 * and the states still on the redo branch can share structure.
 */

/** How much a history may keep. The present state is never dropped for it. */
export interface HistoryLimits<S> {
	/** Undo steps kept at most; older ones are dropped first. */
	maxSteps: number;
	/** Memory the kept states may hold in total. */
	maxBytes: number;
	/** Memory needed to keep these states together; a bitmap several share counts once. */
	bytesOf?: (states: readonly S[]) => number;
}

export interface History<S> {
	/** States to undo to, oldest first. */
	past: S[];
	present: S;
	/** States to redo to, the most recent first. */
	future: S[];
	/** Key the present was last committed under. Undo, redo or another commit clear it. */
	coalesceKey: string | undefined;
	limits: HistoryLimits<S>;
}

export const DEFAULT_HISTORY_STEPS = 100;
export const DEFAULT_HISTORY_BYTES = 256 * 1024 * 1024;

export function createHistory<S>(present: S, limits: Partial<HistoryLimits<S>> = {}): History<S> {
	return {
		past: [],
		present,
		future: [],
		coalesceKey: undefined,
		limits: {
			maxSteps: limits.maxSteps ?? DEFAULT_HISTORY_STEPS,
			maxBytes: limits.maxBytes ?? DEFAULT_HISTORY_BYTES,
			bytesOf: limits.bytesOf,
		},
	};
}

/**
 * Records `next` as the present state and drops the redo branch. States
 * committed under the same `coalesceKey` as the present merge into one undo
 * step, which is what a slider dragged through many values needs; pass a fresh
 * key per gesture.
 */
export function commit<S>(history: History<S>, next: S, coalesceKey?: string): History<S> {
	if (next === history.present) return history;
	if (coalesceKey !== undefined && coalesceKey === history.coalesceKey) {
		return { ...history, past: retain(history.past, next, history.limits), present: next };
	}
	const past = retain([...history.past, history.present], next, history.limits);
	return { ...history, past, present: next, future: [], coalesceKey };
}

export function undo<S>(history: History<S>): History<S> {
	const previous = history.past[history.past.length - 1];
	if (previous === undefined) return history;
	return {
		...history,
		past: history.past.slice(0, -1),
		present: previous,
		future: [history.present, ...history.future],
		coalesceKey: undefined,
	};
}

export function redo<S>(history: History<S>): History<S> {
	const [next] = history.future;
	if (next === undefined) return history;
	return {
		...history,
		past: [...history.past, history.present],
		present: next,
		future: history.future.slice(1),
		coalesceKey: undefined,
	};
}

/**
 * The undo steps to keep in front of `present`: the newest ones, up to
 * `maxSteps`, stopping at the first that would push the kept states over
 * `maxBytes`. Stopping there rather than skipping it keeps the undo chain
 * contiguous. The present state is kept whatever it costs.
 */
function retain<S>(past: S[], present: S, limits: HistoryLimits<S>): S[] {
	const kept: S[] = [];
	for (let index = past.length - 1; index >= 0 && kept.length < limits.maxSteps; index--) {
		kept.push(past[index]);
		const bytes = limits.bytesOf?.([...kept, present]);
		if (bytes !== undefined && bytes > limits.maxBytes) {
			kept.pop();
			break;
		}
	}
	return kept.reverse();
}
