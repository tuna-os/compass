// `AI.ask`'s plumbing, kept out of the public `AI` namespace so a test can
// drive it with a fake client (extension-manager/test/ai.test.ts).

import { randomUUID } from "node:crypto";
import type { AI } from "../ai";

/** The slice of the engine client `AI.ask` uses; a test passes a fake. */
export type AskClient = {
	AI: {
		ask(request: {
			requestId: string;
			prompt: string;
			model?: string;
			creativity?: unknown;
		}): Promise<string>;
		cancel(requestId: string): Promise<void>;
		askData(handler: (requestId: string, chunk: string) => void): {
			unsubscribe: () => void;
		};
	};
};

/**
 * `AI.ask` over `client`: subscribes to the engine's `askData` events for a
 * fresh request id before asking, so no piece of the answer is missed, and
 * forwards each to the `data` listeners. The engine sends every piece before
 * the reply, on the same ordered pipe, so the promise resolves after the
 * last one. An abort signal cancels the request on the engine's side and
 * rejects with an `AbortError`.
 */
export function askWith(
	client: AskClient,
	prompt: string,
	options: AI.AskOptions = {},
): Promise<string> & {
	on(event: "data", listener: (chunk: string) => void): void;
} {
	const requestId = randomUUID();
	const listeners: Array<(chunk: string) => void> = [];
	const { signal } = options;
	const abortError = () => {
		const error = new Error("The AI request was aborted");
		error.name = "AbortError";
		return error;
	};

	const promise = new Promise<string>((resolve, reject) => {
		if (signal?.aborted) {
			reject(abortError());
			return;
		}
		const subscription = client.AI.askData((id, chunk) => {
			if (id !== requestId) return;
			for (const listener of listeners) listener(chunk);
		});
		const release = () => {
			subscription.unsubscribe();
			signal?.removeEventListener("abort", onAbort);
		};
		const onAbort = () => {
			release();
			void client.AI.cancel(requestId).catch(() => {});
			reject(abortError());
		};
		signal?.addEventListener("abort", onAbort, { once: true });
		client.AI.ask({
			requestId,
			prompt,
			model: typeof options.model === "string" ? options.model : undefined,
			creativity: options.creativity,
		}).then(
			(answer) => {
				release();
				resolve(answer);
			},
			(error: unknown) => {
				release();
				reject(error instanceof Error ? error : new Error(String(error)));
			},
		);
	});

	return Object.assign(promise, {
		on(event: "data", listener: (chunk: string) => void) {
			if (event === "data") listeners.push(listener);
		},
	});
}
