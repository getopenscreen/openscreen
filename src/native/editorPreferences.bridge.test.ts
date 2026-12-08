import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { nativeBridgeClient } from "./client";
import {
	NATIVE_BRIDGE_VERSION,
	type NativeBridgeRequest,
	type NativeBridgeResponse,
} from "./contracts";

const invokes: NativeBridgeRequest[] = [];
const success = (data: unknown): NativeBridgeResponse<unknown> => ({
	ok: true,
	data,
	meta: { version: NATIVE_BRIDGE_VERSION, requestId: "", timestampMs: 0 },
});
const failure = (message: string): NativeBridgeResponse<unknown> => ({
	ok: false,
	error: { code: "INVALID_REQUEST", message, retryable: false },
	meta: { version: NATIVE_BRIDGE_VERSION, requestId: "", timestampMs: 0 },
});
let reply: (request: NativeBridgeRequest) => NativeBridgeResponse<unknown> = () =>
	success({ wheelMode: "zoom" });

beforeAll(() => {
	vi.stubGlobal("window", {
		electronAPI: {
			invokeNativeBridge: (request: NativeBridgeRequest) => {
				invokes.push(request);
				return Promise.resolve(reply(request));
			},
		},
	});
});

afterAll(() => {
	vi.unstubAllGlobals();
});

afterEach(() => {
	invokes.length = 0;
	reply = () => success({ wheelMode: "zoom" });
});

describe("editor preferences bridge actions", () => {
	it("gets the wheel mode through the editorPreferences domain", async () => {
		reply = () => success({ wheelMode: "scroll" });

		await expect(nativeBridgeClient.editorPreferences.get()).resolves.toEqual({
			wheelMode: "scroll",
		});
		expect(invokes[0]).toMatchObject({ domain: "editorPreferences", action: "get" });
	});

	it("sets the wheel mode by patch and answers with the stored preferences", async () => {
		await expect(
			nativeBridgeClient.editorPreferences.set({ wheelMode: "scroll" }),
		).resolves.toEqual({ wheelMode: "zoom" });
		expect(invokes[0]).toMatchObject({
			domain: "editorPreferences",
			action: "set",
			payload: { patch: { wheelMode: "scroll" } },
		});
	});

	it("raises the bridge's own error when the main side refuses the patch", async () => {
		reply = () => failure('wheelMode must be "zoom" or "scroll"');

		await expect(
			nativeBridgeClient.editorPreferences.set({ wheelMode: "diagonal" as never }),
		).rejects.toThrow("wheelMode must be");
	});
});
