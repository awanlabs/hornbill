/* eslint-disable @typescript-eslint/no-unsafe-type-assertion, hornbill/prefer-object-params -- partial API fakes, and the SDK client's positional signature. */
import { describe, expect, test } from "bun:test";
import type { HornbillClient, Schemas } from "@hornbill/sdk";
import {
	TranscriptionJobFailedError,
	TranscriptionRejectedError,
	TranscriptionUnavailableError,
	chooseTranscriptionTarget,
	createBrowserTranscriptionProvider,
	createServerTranscriptionProvider,
	normaliseTranscriptionSettings,
	serverDeviceLabel,
	toTranscriptionResult,
	transcribeWithFallback,
	type TranscribeArgs,
	type TranscriptionProvider,
} from "..";

type Transcription = Schemas["Transcription"];
type Health = Schemas["HealthResponse"];

function transcription(overrides: Partial<Transcription> = {}): Transcription {
	return {
		id: "t1",
		status: "queued",
		model: "whisper-small",
		audioSeconds: 2,
		wordTimestamps: true,
		createdAt: "2026-12-07T00:00:00Z",
		...overrides,
	} as Transcription;
}

function health({ available, device = "cuda" }: { available: boolean; device?: string }): Health {
	return {
		status: "ok",
		transcription: {
			workers: available ? 1 : 0,
			available,
			defaultBackend: "faster-whisper",
			backends: available
				? [{ name: "faster-whisper", available: true, device, wordTimestamps: true, experimental: false }]
				: [],
			models: ["whisper-small"],
		},
	} as unknown as Health;
}

const ARGS: TranscribeArgs = {
	audio: new Float32Array(32000),
	sampleRate: 16000,
	language: "en",
	modelId: "whisper-small",
};

/** A client whose GET returns the queued responses in order; records cancels. */
function fakeClient({ polls }: { polls: Array<Transcription | null> }) {
	const cancelled: string[] = [];
	const client = {
		GET: async () => {
			const next = polls.shift() ?? null;
			return { data: next ?? undefined, response: { status: next ? 200 : 404 } };
		},
		POST: async (_path: string, init: { params: { path: { id: string } } }) => {
			cancelled.push(init.params.path.id);
			return { data: undefined, response: { status: 200 } };
		},
	} as unknown as HornbillClient;
	return { client, cancelled };
}

function json({ status, body }: { status: number; body: unknown }): Response {
	return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
}

function server({
	upload,
	polls = [],
}: {
	upload: (url: string, init: RequestInit) => Promise<Response>;
	polls?: Array<Transcription | null>;
}) {
	const { client, cancelled } = fakeClient({ polls });
	const provider = createServerTranscriptionProvider({
		client,
		uploadUrl: "/hornbill-api/api/transcriptions",
		fetchImpl: ({ url, init }) => upload(url, init),
		sleep: async () => {},
	});
	return { provider, cancelled };
}

describe("server provider", () => {
	test("uploads a 16 kHz WAV with the options, then polls until ready", async () => {
		let url = "";
		let init: RequestInit = {};
		const { provider } = server({
			upload: async (u, i) => {
				url = u;
				init = i;
				return json({ status: 201, body: transcription() });
			},
			polls: [
				transcription({ status: "running", progress: 0.5 }),
				transcription({
					status: "ready",
					language: "ms",
					segments: [
						{ start: 0, end: 1, text: " Selamat pagi.", words: [] },
						{ start: 1, end: 2, text: " Apa khabar?", words: [] },
					],
				}),
			],
		});
		const progress: string[] = [];
		const result = await provider.transcribe({
			...ARGS,
			backend: "onnx",
			onProgress: (p) => progress.push(`${p.message ?? p.status}:${p.progress}`),
		});

		const query = new URL(url, "http://x").searchParams;
		expect(query.get("model")).toBe("whisper-small");
		expect(query.get("language")).toBe("en");
		expect(query.get("backend")).toBe("onnx");
		expect(init.method).toBe("POST");
		expect((init.headers as Record<string, string>)["content-type"]).toBe("audio/wav");
		const wav = new DataView(init.body as ArrayBuffer);
		expect(wav.getUint32(24, true)).toBe(16000);
		expect(wav.getUint16(22, true)).toBe(1);
		expect(wav.getUint32(40, true)).toBe(32000 * 2);

		expect(result.language).toBe("ms");
		expect(result.segments.map((s) => s.text)).toEqual([" Selamat pagi.", " Apa khabar?"]);
		expect(progress).toContain("Transcribing on the server...:50");
	});

	test("auto language and the default backend are left out", async () => {
		let url = "";
		const { provider } = server({
			upload: async (u) => {
				url = u;
				return json({ status: 201, body: transcription({ status: "ready", segments: [] }) });
			},
		});
		await provider.transcribe({ ...ARGS, language: "auto" });
		const query = new URL(url, "http://x").searchParams;
		expect(query.has("language")).toBe(false);
		expect(query.has("backend")).toBe(false);
	});

	test("an unreachable server or a 5xx is 'unavailable' (fallback allowed)", async () => {
		const down = server({
			upload: async () => {
				throw new TypeError("fetch failed");
			},
		});
		await expect(down.provider.transcribe(ARGS)).rejects.toBeInstanceOf(TranscriptionUnavailableError);
		const broken = server({ upload: async () => json({ status: 503, body: { detail: "no db" } }) });
		await expect(broken.provider.transcribe(ARGS)).rejects.toBeInstanceOf(TranscriptionUnavailableError);
	});

	test("a 4xx is 'rejected' with the server's detail", async () => {
		const { provider } = server({
			upload: async () => json({ status: 422, body: { detail: "the audio must be 16 kHz" } }),
		});
		const error = await provider.transcribe(ARGS).catch((e: unknown) => e);
		expect(error).toBeInstanceOf(TranscriptionRejectedError);
		expect((error as TranscriptionRejectedError).status).toBe(422);
		expect((error as Error).message).toBe("the audio must be 16 kHz");
	});

	test("a failed job is 'job failed' with the worker's error", async () => {
		const { provider } = server({
			upload: async () => json({ status: 201, body: transcription() }),
			polls: [transcription({ status: "failed", error: "CUDA out of memory" })],
		});
		const error = await provider.transcribe(ARGS).catch((e: unknown) => e);
		expect(error).toBeInstanceOf(TranscriptionJobFailedError);
		expect((error as Error).message).toBe("CUDA out of memory");
	});

	test("aborting cancels the server job", async () => {
		const controller = new AbortController();
		const { client, cancelled } = fakeClient({ polls: [transcription({ status: "running" })] });
		const provider = createServerTranscriptionProvider({
			client,
			uploadUrl: "/u",
			fetchImpl: async () => json({ status: 201, body: transcription() }),
			sleep: async () => controller.abort(),
		});
		const error = await provider.transcribe({ ...ARGS, signal: controller.signal }).catch((e: unknown) => e);
		expect((error as DOMException).name).toBe("AbortError");
		expect(cancelled).toEqual(["t1"]);
	});
});

describe("toTranscriptionResult", () => {
	test("falls back to the requested language when none was detected", () => {
		const result = toTranscriptionResult({
			transcription: transcription({ status: "ready", languageRequested: "en", segments: [] }),
		});
		expect(result).toEqual({ text: "", segments: [], language: "en" });
	});
});

describe("chooseTranscriptionTarget", () => {
	test("auto uses the server only when it says transcription is available", () => {
		expect(chooseTranscriptionTarget({ preference: "auto", serverMode: true, health: health({ available: true }) })).toEqual({
			target: "server",
		});
		expect(chooseTranscriptionTarget({ preference: "auto", serverMode: true, health: health({ available: false }) })).toEqual({
			target: "browser",
		});
		expect(chooseTranscriptionTarget({ preference: "auto", serverMode: true, health: null })).toEqual({ target: "browser" });
	});

	test("browser-only builds and the 'this device' choice never use the server", () => {
		const up = health({ available: true });
		expect(chooseTranscriptionTarget({ preference: "auto", serverMode: false, health: up }).target).toBe("browser");
		expect(chooseTranscriptionTarget({ preference: "browser", serverMode: true, health: up }).target).toBe("browser");
	});

	test("asking for the server while it's down explains the fallback", () => {
		const choice = chooseTranscriptionTarget({ preference: "server", serverMode: true, health: health({ available: false }) });
		expect(choice.target).toBe("browser");
		expect(choice.notice).toContain("isn't available");
	});

	test("a degraded server isn't used", () => {
		const degraded = { ...health({ available: true }), status: "degraded" } as Health;
		expect(chooseTranscriptionTarget({ preference: "auto", serverMode: true, health: degraded }).target).toBe("browser");
	});
});

describe("serverDeviceLabel", () => {
	test("GPU when any backend runs on CUDA, CPU otherwise, null when unavailable", () => {
		expect(serverDeviceLabel({ health: health({ available: true }) })).toBe("GPU");
		expect(serverDeviceLabel({ health: health({ available: true, device: "cpu" }) })).toBe("CPU");
		expect(serverDeviceLabel({ health: health({ available: false }) })).toBeNull();
	});
});

describe("transcribeWithFallback", () => {
	const ok = { text: "hi", segments: [], language: "en" };
	function provider({ target, run }: { target: "server" | "browser"; run: () => Promise<typeof ok> }): TranscriptionProvider {
		return { target, transcribe: run };
	}

	test("falls back to the browser when the server is unavailable", async () => {
		const reasons: string[] = [];
		const { ranOn } = await transcribeWithFallback({
			target: "server",
			providers: {
				server: provider({
					target: "server",
					run: async () => {
						throw new TranscriptionUnavailableError({ message: "Couldn't reach the Hornbill server" });
					},
				}),
				browser: provider({ target: "browser", run: async () => ok }),
			},
			args: ARGS,
			onFallback: ({ reason }) => reasons.push(reason),
		});
		expect(ranOn).toBe("browser");
		expect(reasons).toEqual(["Couldn't reach the Hornbill server"]);
	});

	test("never falls back on a refusal or a failed job", async () => {
		for (const error of [
			new TranscriptionRejectedError({ message: "bad", status: 422 }),
			new TranscriptionJobFailedError({ message: "oom" }),
		]) {
			let browserRan = false;
			const run = transcribeWithFallback({
				target: "server",
				providers: {
					server: provider({
						target: "server",
						run: async () => {
							throw error;
						},
					}),
					browser: provider({
						target: "browser",
						run: async () => {
							browserRan = true;
							return ok;
						},
					}),
				},
				args: ARGS,
				onFallback: () => {},
			});
			await expect(run).rejects.toBe(error);
			await run.catch(() => {});
			expect(browserRan).toBe(false);
		}
	});
});

describe("browser provider", () => {
	test("passes the samples, language and model to the in-browser service", async () => {
		let received: unknown;
		const provider = createBrowserTranscriptionProvider({
			service: {
				transcribe: async (args) => {
					received = args;
					return { text: "", segments: [], language: "ms" };
				},
			},
		});
		await provider.transcribe(ARGS);
		expect(received).toMatchObject({ audioData: ARGS.audio, language: "en", modelId: "whisper-small" });
	});
});

describe("normaliseTranscriptionSettings", () => {
	test("keeps valid values and replaces unknown or missing ones", () => {
		expect(normaliseTranscriptionSettings({ stored: { preference: "server", modelId: "whisper-tiny", serverBackend: "onnx" } })).toEqual({
			preference: "server",
			modelId: "whisper-tiny",
			serverBackend: "onnx",
		});
		expect(normaliseTranscriptionSettings({ stored: { preference: "cloud", modelId: "whisper-huge" } })).toEqual({
			preference: "auto",
			modelId: "whisper-small",
			serverBackend: "default",
		});
		expect(normaliseTranscriptionSettings({ stored: "garbage" }).preference).toBe("auto");
	});
});
