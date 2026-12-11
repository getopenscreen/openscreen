// @vitest-environment jsdom
import "@testing-library/jest-dom";
import { act, cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
	AiEditionChatEvent,
	AiEditionChatMessage,
	AiEditionChatResult,
	AiEditionChatSession,
	AiEditionChatSessionSummary,
} from "@/native/contracts";

const mocks = vi.hoisted(() => ({
	list: vi.fn(),
	select: vi.fn(),
	run: vi.fn(),
	cancel: vi.fn(),
	create: vi.fn(),
	compact: vi.fn(),
	rewind: vi.fn(),
	applyRewindDocument: vi.fn(),
}));
vi.mock("@/lib/ai-edition/store/agentDocumentApply", async (original) => ({
	...(await original<typeof import("@/lib/ai-edition/store/agentDocumentApply")>()),
	applyAgentDocumentIfCurrent: mocks.applyRewindDocument,
}));
vi.mock("@/native/client", () => ({
	nativeBridgeClient: {
		aiEdition: {
			llmGetSnapshot: () =>
				Promise.resolve({
					config: { provider: "openai", model: "gpt-4o" },
					connectedProviders: ["openai"],
				}),
			chatListSessions: (...args: unknown[]) => mocks.list(...args),
			chatSelectSession: (...args: unknown[]) => mocks.select(...args),
			chatCancel: (...args: unknown[]) => mocks.cancel(...args),
			chatRun: (...args: unknown[]) => mocks.run(...args),
			chatCreateSession: (...args: unknown[]) => mocks.create(...args),
			chatBudget: () => Promise.resolve(null),
			chatCompact: (...args: unknown[]) => mocks.compact(...args),
			chatRewind: (...args: unknown[]) => mocks.rewind(...args),
		},
	},
}));
vi.mock("./Modals", () => ({
	ChatHistoryModal: ({
		onSelect,
		sessions,
	}: {
		onSelect: (id: string) => void;
		sessions: AiEditionChatSessionSummary[];
	}) => (
		<>
			<button type="button" onClick={() => onSelect("A")}>
				Select A
			</button>
			<button type="button" onClick={() => onSelect("B")}>
				Select B
			</button>
			{sessions.map(({ id, messageCount }) => (
				<output key={id} aria-label={`${id} history count`}>
					{messageCount}
				</output>
			))}
		</>
	),
}));
vi.mock("@/contexts/I18nContext", async (original) => {
	const actual = await original<typeof import("@/contexts/I18nContext")>();
	return {
		...actual,
		useI18n: () => ({ locale: "en" }),
		useScopedT: () => (key: string, vars?: Record<string, string | number>) =>
			key.startsWith("chat.usage") ? `${key} ${JSON.stringify(vars ?? {})}` : key,
	};
});
const usage = {
	inputTokens: 500,
	outputTokens: 160,
	totalTokens: 660,
	modelCallCount: 3,
	countedCallCount: 3,
	status: "complete" as const,
};
const message = (id: string, content: string): AiEditionChatMessage => ({
	id,
	role: "assistant",
	content,
	createdAt: "now",
	usage,
});
const summary = (id: string): AiEditionChatSessionSummary => ({
	id,
	projectId: "P",
	title: id,
	messageCount: 1,
	createdAt: "now",
});
const session = (
	id: string,
	messages: AiEditionChatMessage[] = [message(id, `History ${id}`)],
): AiEditionChatSession => ({ ...summary(id), projectId: "P", messages });
function deferred<T>() {
	let resolve!: (value: T) => void;
	const promise = new Promise<T>((done) => {
		resolve = done;
	});
	return { promise, resolve };
}
function emitEvent(
	event:
		| { kind: "thinking"; sessionId: string; delta: string }
		| { kind: "usage"; sessionId: string; usage: typeof usage },
) {
	chatEvent({ projectId: "P", runId: mocks.run.mock.calls.at(-1)![4] as string, ...event });
}
let chatEvent: (event: AiEditionChatEvent) => void;
let store: typeof import("@/lib/ai-edition/store/projectStore").useProjectStore;
beforeEach(async () => {
	vi.clearAllMocks();
	mocks.cancel.mockResolvedValue({ accepted: true });
	mocks.list.mockResolvedValue([summary("A"), summary("B")]);
	mocks.select.mockImplementation((_pid: string, id: string) => Promise.resolve(session(id)));
	mocks.create.mockResolvedValue(summary("A"));
	Element.prototype.scrollTo = () => {
		/* jsdom does not scroll */
	};
	(window as unknown as { electronAPI: unknown }).electronAPI = {
		onAiEditionChatEvent: (listener: (event: AiEditionChatEvent) => void) => {
			chatEvent = listener;
			return () => {
				/* listener belongs to this test render */
			};
		},
	};
	store = (await import("@/lib/ai-edition/store/projectStore")).useProjectStore;
	store.setState({ projectId: "P", document: null });
	const { useChatPromptBus } = await import("@/lib/ai-edition/store/useChatPromptBus");
	useChatPromptBus.getState().consume();
});
afterEach(cleanup);
async function panel() {
	const { ChatStripPanel } = await import("./LeftPanel");
	const { EditorDialogsProvider } = await import("@/contexts/EditorDialogsContext");
	const { TooltipProvider } = await import("@/components/ui/tooltip");
	return render(
		<TooltipProvider>
			<EditorDialogsProvider>
				<ChatStripPanel />
			</EditorDialogsProvider>
		</TooltipProvider>,
	);
}
async function rewindPanel() {
	const user: AiEditionChatMessage = {
		...message("user", "Rewind this request"),
		role: "user",
		checkpointId: "user",
	};
	mocks.list.mockResolvedValue([{ ...summary("A"), messageCount: 2 }, summary("B")]);
	mocks.select.mockImplementation((_pid: string, id: string) =>
		Promise.resolve(id === "A" ? session(id, [user, message("reply", "Answer A")]) : session(id)),
	);
	const view = await panel();
	await view.findByText("Answer A");
	return view;
}
async function confirmRewind(view: ReturnType<typeof render>) {
	fireEvent.click(view.getByRole("button", { name: "chat.rewindToMessage" }));
	const confirm = await view.findByRole("button", { name: "chat.rewindConfirm" });
	await act(async () => {
		fireEvent.click(confirm);
	});
}
async function send(view: ReturnType<typeof render>) {
	await waitFor(() => expect(view.getByRole("textbox")).toBeEnabled());
	fireEvent.change(view.getByRole("textbox"), { target: { value: "My prompt" } });
	fireEvent.keyDown(view.getByRole("textbox"), { key: "Enter" });
	await waitFor(() => expect(mocks.run).toHaveBeenCalled());
}
const usageNode = (view: ReturnType<typeof render>) => view.queryAllByText(/chat.usageComplete/);
describe("chat usage and asynchronous identity", () => {
	it("keeps one Thinking label while reasoning streams, alongside live usage", async () => {
		const pending = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(pending.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		expect(view.getAllByText("chat.thinking")).toHaveLength(1);
		act(() => {
			emitEvent({ kind: "thinking", sessionId: "A", delta: "Inspecting the project" });
			emitEvent({ kind: "usage", sessionId: "A", usage });
		});
		expect(view.getAllByText("chat.thinking")).toHaveLength(1);
		expect(view.getByText(/≥660/)).toBeInTheDocument();
		const thinking = view.getByRole("button", { name: /chat.thinking/ });
		fireEvent.click(thinking);
		expect(thinking).toHaveAttribute("aria-expanded", "true");
		await act(async () =>
			pending.resolve({ success: true, assistantMessage: message("answer", "Done") }),
		);
	});
	it("updates live usage beside the activity indicator and replaces it with the completed summary", async () => {
		const pending = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(pending.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		act(() => emitEvent({ kind: "usage", sessionId: "B", usage }));
		expect(view.queryByText(/≥660/)).toBeNull();
		act(() => emitEvent({ kind: "usage", sessionId: "A", usage }));
		expect(view.getByText(/≥660/).parentElement?.textContent).toContain("chat.thinking");
		act(() => emitEvent({ kind: "usage", sessionId: "A", usage: { ...usage, totalTokens: 900 } }));
		expect(view.getByText(/≥900/)).toBeInTheDocument();
		await act(async () =>
			pending.resolve({
				success: true,
				assistantMessage: { ...message("answer", "Done"), durationMs: 45000 },
			}),
		);
		await view.findByText("Done");
		expect(view.queryByText(/≥900/)).toBeNull();
		expect(view.getByText(/45s/)).toBeInTheDocument();
	});
	it("clears running usage when switching cancels a turn and does not revive late usage", async () => {
		const pending = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(pending.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		act(() => emitEvent({ kind: "usage", sessionId: "A", usage }));
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		expect(view.queryByText(/≥660/)).toBeNull();
		act(() => emitEvent({ kind: "usage", sessionId: "A", usage: { ...usage, totalTokens: 900 } }));
		expect(view.queryByText(/≥900/)).toBeNull();
		fireEvent.click(view.getByText("Select A"));
		await view.findByText("History A");
		expect(view.queryByText(/≥900/)).toBeNull();
		expect(mocks.cancel).toHaveBeenCalledWith("P", "A", expect.any(String));
		await act(async () =>
			pending.resolve({ success: true, assistantMessage: message("answer", "Done") }),
		);
	});

	it("loads persisted usage", async () => {
		const view = await panel();
		await view.findByText("History A");
		expect(usageNode(view)).toHaveLength(1);
	});
	it.each([
		false,
		true,
	])("keeps the current session when selected again (pending=%s)", async (pendingTurn) => {
		const running = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(running.promise);
		const view = await panel();
		await view.findByText("History A");
		if (pendingTurn) await send(view);
		fireEvent.click(view.getByText("Select A"));
		expect(view.getByText("History A")).toBeInTheDocument();
		if (pendingTurn) {
			expect(view.getByText("My prompt")).toBeInTheDocument();
			await act(async () =>
				running.resolve({ success: true, assistantMessage: message("native-answer", "Answer A") }),
			);
			await view.findByText("Answer A");
			expect(usageNode(view)).toHaveLength(2);
		} else expect(usageNode(view)).toHaveLength(1);
	});
	it("does not let pending new-chat creation erase a subsequently sent turn", async () => {
		const creating = deferred<AiEditionChatSessionSummary>();
		const running = deferred<AiEditionChatResult>();
		mocks.create.mockReturnValue(creating.promise);
		mocks.run.mockReturnValue(running.promise);
		const view = await panel();
		await view.findByText("History A");
		fireEvent.click(view.getByRole("button", { name: "chat.newConversation" }));
		await waitFor(() => expect(mocks.create).toHaveBeenCalled());
		await send(view);
		await act(async () => creating.resolve(summary("B")));
		expect(view.getByText("History A")).toBeInTheDocument();
		expect(view.getByText("My prompt")).toBeInTheDocument();
		await act(async () =>
			running.resolve({ success: true, assistantMessage: message("native-answer", "Answer A") }),
		);
		await view.findByText("Answer A");
		expect(usageNode(view)).toHaveLength(2);
	});

	it.each([
		true,
		false,
	])("does not put a switched session's completed turn in the current session (success=%s)", async (success) => {
		const pending = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(pending.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		await act(async () =>
			pending.resolve(
				success
					? { success: true, assistantMessage: message("native-answer", "Answer A") }
					: {
							success: false,
							error: "failed",
							userMessage: { ...message("native-user", "My prompt"), role: "user" },
						},
			),
		);
		expect(view.queryByText("Answer A")).toBeNull();
		expect(view.queryByText("My prompt")).toBeNull();
		mocks.select.mockImplementation((_pid: string, id: string) =>
			Promise.resolve(session(id, [message("persisted", "Persisted A")])),
		);
		fireEvent.click(view.getByText("Select A"));
		await view.findByText("Persisted A");
		expect(usageNode(view)).toHaveLength(1);
	});
	it.each([
		[true, false],
		[true, true],
		[false, false],
		[false, true],
	])("reloads a returned session when its turn completes (success=%s, old load late=%s)", async (success, oldLoadLate) => {
		const running = deferred<AiEditionChatResult>();
		const returnLoading = deferred<AiEditionChatSession>();
		const persistedUser: AiEditionChatMessage = {
			...message("native-user", "My prompt"),
			role: "user",
			checkpointId: "native-user",
			usage: success ? undefined : usage,
		};
		let completed = false;
		let aLoads = 0;
		mocks.select.mockImplementation((_pid: string, id: string) => {
			if (id === "B") return Promise.resolve(session("B"));
			aLoads += 1;
			if (completed)
				return Promise.resolve(
					session(
						"A",
						success ? [persistedUser, message("native-answer", "Answer A")] : [persistedUser],
					),
				);
			if (aLoads > 1) return returnLoading.promise;
			return Promise.resolve(session("A"));
		});
		mocks.run.mockReturnValue(running.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		fireEvent.click(view.getByText("Select A"));
		await waitFor(() => expect(aLoads).toBe(2));
		if (!oldLoadLate) await act(async () => returnLoading.resolve(session("A", [persistedUser])));
		await act(async () => {
			completed = true;
			running.resolve(
				success
					? { success: true, assistantMessage: message("native-answer", "Answer A") }
					: { success: false, userMessage: persistedUser },
			);
		});
		await waitFor(() => expect(aLoads).toBe(3));
		if (oldLoadLate) await act(async () => returnLoading.resolve(session("A", [persistedUser])));
		expect(view.getAllByText("My prompt")).toHaveLength(1);
		expect(usageNode(view)).toHaveLength(1);
		if (success) expect(view.getAllByText("Answer A")).toHaveLength(1);
		else {
			expect(view.queryByText("Answer A")).toBeNull();
			mocks.rewind.mockResolvedValue({ success: true, messages: [], prompt: "My prompt" });
			fireEvent.click(view.getByRole("button", { name: "chat.rewindToMessage" }));
			fireEvent.click(await view.findByRole("button", { name: "chat.rewindConfirm" }));
			await waitFor(() => expect(mocks.rewind).toHaveBeenCalledWith("P", "A", "native-user"));
		}
	});
	it("updates only the rewound conversation's history count", async () => {
		mocks.rewind.mockResolvedValue({ success: true, messages: [], prompt: "Rewind this request" });
		const view = await rewindPanel();
		expect(view.getByLabelText("A history count")).toHaveTextContent(/^2$/);
		await confirmRewind(view);
		await waitFor(() => expect(view.getByRole("textbox")).toHaveValue("Rewind this request"));

		expect(view.getByLabelText("A history count")).toHaveTextContent(/^0$/);
		expect(view.getByLabelText("B history count")).toHaveTextContent(/^1$/);
	});
	it("updates history after switching away while the rewind is pending", async () => {
		const rewind = deferred<{ success: true; messages: AiEditionChatMessage[]; prompt: string }>();
		mocks.rewind.mockReturnValue(rewind.promise);
		const view = await rewindPanel();
		await confirmRewind(view);
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		await act(async () => rewind.resolve({ success: true, messages: [], prompt: "Restored A" }));

		expect(view.getByLabelText("A history count")).toHaveTextContent(/^0$/);
		expect(view.getByLabelText("B history count")).toHaveTextContent(/^1$/);
		expect(view.getByText("History B")).toBeInTheDocument();
		expect(view.getByRole("textbox")).not.toHaveValue("Restored A");
	});
	it("keeps the active project's history when a rewind finishes in another project", async () => {
		const rewind = deferred<{ success: true; messages: AiEditionChatMessage[]; prompt: string }>();
		mocks.rewind.mockReturnValue(rewind.promise);
		const view = await rewindPanel();
		await confirmRewind(view);

		mocks.list.mockResolvedValue([{ ...summary("A"), projectId: "Q", messageCount: 3 }]);
		await act(async () => store.setState({ projectId: "Q" }));
		await waitFor(() => expect(view.getByLabelText("A history count")).toHaveTextContent(/^3$/));
		await act(async () => rewind.resolve({ success: true, messages: [], prompt: "Restored A" }));

		expect(view.getByLabelText("A history count")).toHaveTextContent(/^3$/);
		expect(view.getByRole("textbox")).not.toHaveValue("Restored A");
	});
	it("keeps new turns from starting until the rewind document has saved", async () => {
		const save = deferred<"applied">();
		mocks.applyRewindDocument.mockReturnValue(save.promise);
		mocks.rewind.mockResolvedValue({
			success: true,
			messages: [],
			prompt: "Restored A",
			document: {},
		});
		mocks.run.mockResolvedValue({
			success: true,
			assistantMessage: message("next", "Next answer"),
		});
		const view = await rewindPanel();
		await confirmRewind(view);
		await waitFor(() => expect(mocks.applyRewindDocument).toHaveBeenCalled());
		fireEvent.change(view.getByRole("textbox"), { target: { value: "Next turn" } });
		fireEvent.keyDown(view.getByRole("textbox"), { key: "Enter" });
		expect(mocks.run).not.toHaveBeenCalled();

		await act(async () => save.resolve("applied"));
		await waitFor(() => expect(view.getByRole("textbox")).toHaveValue("Restored A"));
		await send(view);
		await view.findByText("Next answer");
	});
	it("holds queued auto-enhance prompts until rewind finishes", async () => {
		const { useChatPromptBus } = await import("@/lib/ai-edition/store/useChatPromptBus");
		const save = deferred<"applied">();
		mocks.applyRewindDocument.mockReturnValue(save.promise);
		mocks.rewind.mockResolvedValue({
			success: true,
			messages: [],
			prompt: "Restored A",
			document: {},
		});
		mocks.run.mockResolvedValue({
			success: true,
			assistantMessage: message("auto", "Auto answer"),
		});
		const view = await rewindPanel();
		await confirmRewind(view);
		await waitFor(() => expect(mocks.applyRewindDocument).toHaveBeenCalled());

		act(() => useChatPromptBus.getState().submit("Auto enhance turn", "P"));
		expect(useChatPromptBus.getState().pending).toBe("Auto enhance turn");
		expect(useChatPromptBus.getState().pendingProjectId).toBe("P");
		expect(mocks.run).not.toHaveBeenCalled();

		await act(async () => save.resolve("applied"));
		await waitFor(() => expect(useChatPromptBus.getState().pending).toBeNull());
		expect(useChatPromptBus.getState().pendingProjectId).toBeNull();
		await view.findByText("Auto answer");
	});
	it("drops queued auto-enhance prompts when switching projects during rewind", async () => {
		const { useChatPromptBus } = await import("@/lib/ai-edition/store/useChatPromptBus");
		const save = deferred<"applied">();
		mocks.applyRewindDocument.mockReturnValue(save.promise);
		mocks.rewind.mockResolvedValue({
			success: true,
			messages: [],
			prompt: "Restored A",
			document: {},
		});
		const view = await rewindPanel();
		await confirmRewind(view);
		await waitFor(() => expect(mocks.applyRewindDocument).toHaveBeenCalled());

		act(() => useChatPromptBus.getState().submit("Auto enhance turn", "P"));
		expect(useChatPromptBus.getState().pending).toBe("Auto enhance turn");
		expect(useChatPromptBus.getState().pendingProjectId).toBe("P");

		mocks.list.mockImplementation((pid: string) =>
			Promise.resolve([
				pid === "Q" ? { ...summary("B"), projectId: "Q", messageCount: 1 } : summary("A"),
			]),
		);
		mocks.select.mockImplementation((_pid: string, id: string) =>
			Promise.resolve(session(id, id === "B" ? [message("b1", "History B")] : [])),
		);
		await act(async () => store.setState({ projectId: "Q" }));
		await view.findByText("History B");
		expect(useChatPromptBus.getState().pending).toBeNull();
		expect(useChatPromptBus.getState().pendingProjectId).toBeNull();

		await act(async () => save.resolve("applied"));
		expect(mocks.run).not.toHaveBeenCalled();
	});
	it("does not start a model turn after first-session creation finishes in a different project", async () => {
		const creating = deferred<AiEditionChatSessionSummary>();
		let created = false;
		mocks.list.mockImplementation((pid: string) =>
			Promise.resolve(pid === "Q" ? [summary("B")] : created ? [summary("A")] : []),
		);
		mocks.select.mockImplementation((_pid: string, id: string) =>
			Promise.resolve(session(id, id === "A" ? [] : [message("B", "History B")])),
		);
		mocks.create.mockReturnValue(creating.promise);
		const view = await panel();
		await waitFor(() => expect(mocks.list).toHaveBeenCalledWith("P"));
		fireEvent.change(view.getByRole("textbox"), { target: { value: "My prompt" } });
		fireEvent.keyDown(view.getByRole("textbox"), { key: "Enter" });
		await waitFor(() => expect(mocks.create).toHaveBeenCalled());
		await act(async () => store.setState({ projectId: "Q" }));
		await view.findByText("History B");
		await act(async () => {
			created = true;
			creating.resolve(summary("A"));
		});
		expect(mocks.run).not.toHaveBeenCalled();
		await act(async () => store.setState({ projectId: "P" }));
		await waitFor(() => expect(mocks.select).toHaveBeenCalledWith("P", "A"));
		expect(view.queryByText("My prompt")).toBeNull();
		expect(usageNode(view)).toHaveLength(0);
	});

	it("reloads the original project after leaving and returning before completion", async () => {
		const running = deferred<AiEditionChatResult>();
		let completed = false;
		mocks.list.mockImplementation((pid: string) =>
			Promise.resolve([
				pid === "Q" ? { ...summary("B"), projectId: "Q", messageCount: 1 } : summary("A"),
			]),
		);
		mocks.select.mockImplementation((_pid: string, id: string) =>
			Promise.resolve(
				session(
					id,
					completed && id === "A"
						? [message("native-answer", "Answer A")]
						: [message(id, `History ${id}`)],
				),
			),
		);
		mocks.run.mockReturnValue(running.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		await act(async () => store.setState({ projectId: "Q" }));
		await view.findByText("History B");
		await act(async () => store.setState({ projectId: "P" }));
		await view.findByText("History A");
		await act(async () => {
			completed = true;
			running.resolve({ success: true, assistantMessage: message("native-answer", "Answer A") });
		});
		await view.findByText("Answer A");
		expect(usageNode(view)).toHaveLength(1);
	});

	it("ignores a reversed session load", async () => {
		const late = deferred<AiEditionChatSession>();
		mocks.select.mockImplementation((_pid: string, id: string) =>
			id === "A" ? late.promise : Promise.resolve(session(id)),
		);
		const view = await panel();
		await waitFor(() => expect(mocks.select).toHaveBeenCalled());
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		await act(async () => late.resolve(session("A")));
		expect(view.queryByText("History A")).toBeNull();
	});
	it("keeps the optimistic message and reply when initial loading finishes late", async () => {
		const late = deferred<AiEditionChatSession>();
		mocks.list.mockResolvedValue([]);
		mocks.create.mockImplementation(async () => {
			mocks.list.mockResolvedValue([summary("A")]);
			return summary("A");
		});
		mocks.select.mockReturnValue(late.promise);
		mocks.run.mockResolvedValue({
			success: true,
			assistantMessage: message("native-answer", "Answer A"),
		});
		const view = await panel();
		await waitFor(() => expect(mocks.list).toHaveBeenCalled());
		await send(view);
		await view.findByText("Answer A");
		await act(async () => late.resolve(session("A", [])));
		expect(view.getByText("My prompt")).toBeInTheDocument();
		expect(view.getByText("Answer A")).toBeInTheDocument();
	});
	it("keeps a failed user when an existing session's initial empty load arrives late", async () => {
		const loading = deferred<AiEditionChatSession>();
		const running = deferred<AiEditionChatResult>();
		mocks.select.mockReturnValue(loading.promise);
		mocks.run.mockReturnValue(running.promise);
		const view = await panel();
		await waitFor(() => expect(mocks.select).toHaveBeenCalled());
		await send(view);
		await act(async () => loading.resolve(session("A", [])));
		expect(view.getByText("My prompt")).toBeInTheDocument();
		await act(async () =>
			running.resolve({
				success: false,
				userMessage: { ...message("native-user", "My prompt"), role: "user" },
			}),
		);
		expect(usageNode(view)).toHaveLength(1);
	});
	it("attaches failure usage to the optimistic user without an assistant", async () => {
		mocks.run.mockResolvedValue({
			success: false,
			userMessage: { ...message("native-user", "My prompt"), role: "user" },
		});
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		await waitFor(() => expect(usageNode(view)).toHaveLength(2));
		expect(view.getAllByText("My prompt")).toHaveLength(1);
	});
	it.each([
		"compact",
		"rewind",
	] as const)("retains usage after %s and ignores a late result after switching", async (operation) => {
		mocks.select.mockImplementation((_pid: string, id: string) =>
			Promise.resolve(
				session(id, [{ ...message(id, `History ${id}`), role: "user", checkpointId: id }]),
			),
		);
		const response = {
			success: true,
			prompt: "restored",
			messages: [message("restored", "Restored")],
			session: session("A", [message("restored", "Restored")]),
		};
		mocks[operation].mockResolvedValue(response);
		const view = await panel();
		await view.findByText("History A");
		const trigger = async () => {
			if (operation === "compact")
				fireEvent.click(view.getByRole("button", { name: "chat.compactContext" }));
			else {
				fireEvent.click(view.getByRole("button", { name: "chat.rewindToMessage" }));
				fireEvent.click(await view.findByRole("button", { name: "chat.rewindConfirm" }));
			}
		};
		await trigger();
		await view.findByText("Restored");
		expect(usageNode(view)).toHaveLength(1);
		fireEvent.click(view.getByText("Select B"));
		await view.findByText("History B");
		const late = deferred<typeof response>();
		mocks[operation].mockReturnValue(late.promise);
		await trigger();
		fireEvent.click(view.getByText("Select A"));
		await view.findByText("History A");
		await act(async () => late.resolve(response));
		expect(view.queryByText("Restored")).toBeNull();
	});
	it("ignores stale project lists and run results", async () => {
		const lateList = deferred<AiEditionChatSessionSummary[]>();
		const lateRun = deferred<AiEditionChatResult>();
		mocks.run.mockReturnValue(lateRun.promise);
		const view = await panel();
		await view.findByText("History A");
		await send(view);
		mocks.list.mockImplementation((pid: string) =>
			pid === "Q" ? lateList.promise : Promise.resolve([summary("B")]),
		);
		await act(async () => store.setState({ projectId: "Q" }));
		await act(async () => store.setState({ projectId: "R" }));
		await view.findByText("History B");
		await act(async () => {
			lateList.resolve([summary("A")]);
			lateRun.resolve({ success: true, assistantMessage: message("answer", "Answer A") });
		});
		expect(view.queryByText("Answer A")).toBeNull();
		expect(view.queryByText("History A")).toBeNull();
		expect(view.getByText("History B")).toBeInTheDocument();
	});
});
