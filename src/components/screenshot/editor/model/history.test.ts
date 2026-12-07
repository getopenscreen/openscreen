import { describe, expect, it } from "vitest";
import { commit, createHistory, type History, redo, undo } from "./history";

interface Doc {
	label: string;
	/** Identifies the bitmap the document shows. */
	bitmap: number;
}

/** Memory a set of documents holds when every distinct bitmap costs 100 bytes. */
function bitmapBytes(states: readonly Doc[]): number {
	return new Set(states.map((state) => state.bitmap)).size * 100;
}

const doc = (label: string, bitmap: number): Doc => ({ label, bitmap });

/** A history that has committed each labelled document in turn. */
function historyOf(...labels: string[]): History<Doc> {
	let history = createHistory(doc(labels[0], 0));
	for (const [index, label] of labels.slice(1).entries()) {
		history = commit(history, doc(label, index + 1));
	}
	return history;
}

const undone = (history: History<Doc>) => history.past.map((state) => state.label);

describe("editor history", () => {
	it("starts with nothing to undo or redo", () => {
		const history = createHistory(doc("a", 0));

		expect(history.past).toEqual([]);
		expect(history.present).toEqual(doc("a", 0));
		expect(history.future).toEqual([]);
		expect(undo(history)).toBe(history);
		expect(redo(history)).toBe(history);
	});

	it("walks back and forward through the committed states", () => {
		let history = historyOf("a", "b", "c");

		history = undo(history);
		expect(history.present.label).toBe("b");
		history = undo(history);
		expect(history.present.label).toBe("a");
		expect(undo(history)).toBe(history);
		history = redo(history);
		expect(history.present.label).toBe("b");
		history = redo(redo(history));
		expect(history.present.label).toBe("c");
		expect(redo(history)).toBe(history);
	});

	it("drops the redo branch when a new state is committed", () => {
		const history = commit(undo(historyOf("a", "b", "c")), doc("d", 9));

		expect(history.present.label).toBe("d");
		expect(history.future).toEqual([]);
		expect(undone(history)).toEqual(["a", "b"]);
	});

	it("returns the same history when handed the state it already holds", () => {
		const history = historyOf("a", "b");

		expect(commit(history, history.present)).toBe(history);
	});

	it("leaves the history it was given intact", () => {
		const committed = historyOf("a", "b");
		const reverted = undo(committed);

		commit(committed, doc("c", 2));

		expect(committed.present.label).toBe("b");
		expect(undone(committed)).toEqual(["a"]);
		expect(reverted.present.label).toBe("a");
		expect(reverted.future.map((state) => state.label)).toEqual(["b"]);
	});

	it("merges states committed under the same key into one undo step", () => {
		let history = commit(historyOf("a"), doc("b", 1), "brightness-1");
		history = commit(history, doc("c", 1), "brightness-1");
		history = commit(history, doc("d", 1), "brightness-1");

		expect(history.present.label).toBe("d");
		expect(undone(history)).toEqual(["a"]);
		expect(undo(history).present.label).toBe("a");
	});

	it("starts a new step for another key, for no key, and after an undo or a redo", () => {
		let history = commit(historyOf("a"), doc("b", 1), "brightness-1");
		history = commit(history, doc("c", 1), "contrast-1");
		history = commit(history, doc("d", 1), "contrast-1");
		history = commit(history, doc("e", 1));
		// "c" and "d" merged into one step, so "c" never became a state to undo to.
		expect(undone(history)).toEqual(["a", "b", "d"]);

		// The undo cleared the key, so "g" starts a step instead of replacing "e".
		history = undo(commit(history, doc("f", 1), "brightness-1"));
		history = commit(history, doc("g", 1), "brightness-1");
		expect(undone(history)).toEqual(["a", "b", "d", "e"]);

		history = redo(undo(history));
		history = commit(history, doc("h", 1), "brightness-1");
		expect(undone(history)).toEqual(["a", "b", "d", "e", "g"]);
	});
});

describe("history limits", () => {
	it("keeps at most maxSteps undo steps, dropping the oldest first", () => {
		let history = createHistory(doc("a", 0), { maxSteps: 3 });
		for (const name of ["b", "c", "d", "e", "f"]) history = commit(history, doc(name, 0));

		expect(undone(history)).toEqual(["c", "d", "e"]);
		history = undo(undo(undo(history)));
		expect(history.present.label).toBe("c");
		expect(undo(history)).toBe(history);
	});

	it("counts a bitmap shared by several states once", () => {
		let history = createHistory(doc("a", 1), { maxBytes: 250, bytesOf: bitmapBytes });
		history = commit(history, doc("b", 1));
		history = commit(history, doc("c", 1));
		history = commit(history, doc("d", 2));

		expect(undone(history)).toEqual(["a", "b", "c"]);
	});

	it("drops the oldest states once the kept states exceed maxBytes", () => {
		let history = createHistory(doc("a", 1), { maxBytes: 250, bytesOf: bitmapBytes });
		history = commit(history, doc("b", 2));
		history = commit(history, doc("c", 3));

		expect(undone(history)).toEqual(["b"]);
		history = commit(history, doc("d", 4));
		expect(undone(history)).toEqual(["c"]);
		expect(undo(history).present.label).toBe("c");
	});

	it("stops at the first state over budget instead of skipping it for a cheaper older one", () => {
		const limits = { maxBytes: 150, bytesOf: bitmapBytes };
		// "a" is on a bitmap the present does not use; "b" shares the present's.
		let history = commit(createHistory(doc("b", 3), limits), doc("a", 2));
		expect(undone(history)).toEqual([]);

		history = commit(history, doc("c", 3));
		expect(undone(history)).toEqual([]);
	});

	it("never drops the present state, even when it alone exceeds maxBytes", () => {
		const history = createHistory(doc("a", 1), { maxBytes: 50, bytesOf: bitmapBytes });
		const next = commit(history, doc("b", 2));

		expect(next.present).toEqual(doc("b", 2));
		expect(next.past).toEqual([]);
	});

	it("re-checks the memory limit when a merged state replaces the present", () => {
		// "a" and "b" share one bitmap: 100 bytes, within the limit.
		let history = createHistory(doc("a", 1), { maxBytes: 150, bytesOf: bitmapBytes });
		history = commit(history, doc("b", 1), "paint-1");
		expect(undone(history)).toEqual(["a"]);

		// The merged state is on a bitmap of its own: "a" and "c" need 200 bytes.
		history = commit(history, doc("c", 2), "paint-1");
		expect(undone(history)).toEqual([]);
	});

	it("bounds a history without a byte measure by steps alone", () => {
		let history = createHistory(doc("a", 0));
		for (let index = 1; index <= 105; index++) history = commit(history, doc(`${index}`, 0));

		expect(history.past).toHaveLength(100);
		expect(history.limits).toEqual({
			maxSteps: 100,
			maxBytes: 256 * 1024 * 1024,
			bytesOf: undefined,
		});
	});
});
