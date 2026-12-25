// Per-project mutex for operations that must not interleave: adding an asset and
// deleting an auto-created empty project after a failed import.
const tails = new Map<string, Promise<void>>();

export async function withProjectLock<T>(projectId: string, task: () => Promise<T>): Promise<T> {
	const previous = tails.get(projectId) ?? Promise.resolve();
	let release!: () => void;
	const current = new Promise<void>((resolve) => {
		release = resolve;
	});
	const tail = previous.then(() => current);
	tails.set(projectId, tail);
	await previous;
	try {
		return await task();
	} finally {
		release();
		if (tails.get(projectId) === tail) tails.delete(projectId);
	}
}
