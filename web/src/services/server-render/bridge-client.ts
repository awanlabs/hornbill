import type { Schemas } from "@hornbill/sdk";
import type { RenderParams } from "./params";

/** What the render worker hands the page. */
export interface RenderJob {
	exportId: string;
	projectId: string;
	/** The export's document snapshot (validated by the server when saved). */
	document: Schemas["ProjectDocument"];
	preset: {
		width: number;
		height: number;
		fpsNumerator: number;
		fpsDenominator: number;
		videoBitrateKbps: number;
	};
}

export class BridgeError extends Error {
	readonly status: number;

	constructor({ message, status }: { message: string; status: number }) {
		super(message);
		this.name = "BridgeError";
		this.status = status;
	}
}

function isRenderJob(value: unknown): value is RenderJob {
	if (typeof value !== "object" || value === null) return false;
	return (
		"exportId" in value &&
		"projectId" in value &&
		"preset" in value &&
		"document" in value &&
		typeof value.document === "object" &&
		value.document !== null
	);
}

/** Talks to the render worker's local bridge (see the worker's `chrome/bridge.rs`). */
export function createBridgeClient({
	params,
	fetchImpl = ({ url, init }) => globalThis.fetch(url, init),
}: {
	params: Pick<RenderParams, "worker" | "secret">;
	fetchImpl?: (args: { url: string; init: RequestInit }) => Promise<Response>;
}) {
	const send = async ({
		method,
		path,
		body,
		contentType,
	}: {
		method: "GET" | "POST";
		path: string;
		body?: BodyInit;
		contentType?: string;
	}): Promise<Response> => {
		const headers: Record<string, string> = { "x-bridge-secret": params.secret };
		if (contentType) headers["content-type"] = contentType;
		const response = await fetchImpl({
			url: `${params.worker}${path}`,
			init: { method, headers, body },
		});
		if (!response.ok) {
			// 410: the worker stopped (cancelled or failed); the page should stop too.
			throw new BridgeError({
				message: `render worker answered ${response.status} to ${method} ${path}`,
				status: response.status,
			});
		}
		return response;
	};

	return {
		async job(): Promise<RenderJob> {
			const value: unknown = await (await send({ method: "GET", path: "/job" })).json();
			if (!isRenderJob(value)) throw new Error("render worker sent an invalid job");
			return value;
		},
		async start({ frameCount }: { frameCount: number }): Promise<void> {
			await send({
				method: "POST",
				path: "/start",
				body: JSON.stringify({ frameCount }),
				contentType: "application/json",
			});
		},
		async audio({ wav }: { wav: ArrayBuffer }): Promise<void> {
			await send({ method: "POST", path: "/audio", body: wav, contentType: "audio/wav" });
		},
		async frame({ rgba }: { rgba: Uint8ClampedArray<ArrayBuffer> }): Promise<void> {
			await send({
				method: "POST",
				path: "/frame",
				body: rgba,
				contentType: "application/octet-stream",
			});
		},
		async done(): Promise<void> {
			await send({ method: "POST", path: "/done" });
		},
		async error({ message, retryable }: { message: string; retryable: boolean }): Promise<void> {
			await send({
				method: "POST",
				path: "/error",
				body: JSON.stringify({ message, retryable }),
				contentType: "application/json",
			});
		},
	};
}

export type BridgeClient = ReturnType<typeof createBridgeClient>;
