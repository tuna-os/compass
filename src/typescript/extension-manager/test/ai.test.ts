// `AI.ask` against a fake engine client: the streamed pieces reach the
// `data` listeners in order before the promise resolves, other requests'
// pieces do not, and an abort cancels on the engine's side.

import * as assert from "node:assert/strict";
import { describe, it } from "node:test";
import { type AskClient, askWith } from "../../api/src/api/lib/ai-ask";

type Handler = (requestId: string, chunk: string) => void;

function fakeClient(pieces: string[], options: { hang?: boolean } = {}) {
	const handlers = new Set<Handler>();
	const sent: unknown[] = [];
	const cancelled: string[] = [];
	const client: AskClient = {
		AI: {
			ask: (request) => {
				sent.push(request);
				if (options.hang) return new Promise<string>(() => {});
				// The engine's events come back over the pipe, after the call.
				return new Promise<string>((resolve) =>
					setImmediate(() => {
						for (const handler of handlers) handler("someone-else", "NOISE");
						for (const piece of pieces)
							for (const handler of handlers) handler(request.requestId, piece);
						resolve(pieces.join(""));
					}),
				);
			},
			cancel: async (requestId) => {
				cancelled.push(requestId);
			},
			askData: (handler) => {
				handlers.add(handler);
				return { unsubscribe: () => handlers.delete(handler) };
			},
		},
	};
	return { client, sent, cancelled, handlers };
}

describe("AI.ask", () => {
	it("streams each piece to data listeners, then resolves with the whole answer", async () => {
		const fake = fakeClient(["Hel", "lo"]);
		const stream = askWith(fake.client, "Say hi", {
			creativity: "low",
			model: "qwen3:8b",
		});
		const seen: string[] = [];
		stream.on("data", (chunk) => seen.push(chunk));
		assert.equal(await stream, "Hello");
		assert.deepEqual(seen, ["Hel", "lo"]);
		assert.equal(fake.handlers.size, 0, "the subscription is released");
		const [request] = fake.sent as Array<Record<string, unknown>>;
		assert.equal(request.prompt, "Say hi");
		assert.equal(request.creativity, "low");
		assert.equal(request.model, "qwen3:8b");
	});

	it("rejects with the engine's sentence when AI is off", async () => {
		const client: AskClient = {
			AI: {
				ask: () =>
					Promise.reject("AI is turned off. Turn it on in Compass's settings."),
				cancel: async () => {},
				askData: () => ({ unsubscribe: () => {} }),
			},
		};
		await assert.rejects(askWith(client, "hi"), /AI is turned off/);
	});

	it("cancels on the engine's side when aborted", async () => {
		const fake = fakeClient([], { hang: true });
		const controller = new AbortController();
		const stream = askWith(fake.client, "hi", { signal: controller.signal });
		controller.abort();
		await assert.rejects(stream, { name: "AbortError" });
		assert.equal(fake.cancelled.length, 1);
	});
});
