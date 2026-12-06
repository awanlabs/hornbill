import type { HornbillClient, Schemas } from "@hornbill/sdk";
import { encodeWav } from "@/media/wav";
import type { TranscriptionResult } from "@/transcription/types";
import {
	TranscriptionJobFailedError,
	TranscriptionRejectedError,
	TranscriptionUnavailableError,
	type TranscribeArgs,
	type TranscriptionProvider,
} from "./types";

type Transcription = Schemas["Transcription"];

const POLL_MS = 1000;

function detail({ body, fallback }: { body: unknown; fallback: string }): string {
	if (typeof body === "object" && body !== null && "detail" in body && typeof body.detail === "string") {
		return body.detail;
	}
	return fallback;
}

function isTranscription(body: unknown): body is Transcription {
	return (
		typeof body === "object" &&
		body !== null &&
		"id" in body &&
		typeof body.id === "string" &&
		"status" in body &&
		typeof body.status === "string"
	);
}

function abortError(): DOMException {
	return new DOMException("Transcription cancelled", "AbortError");
}

/** Server segments (seconds, optional words) → the editor's caption input. */
export function toTranscriptionResult({ transcription }: { transcription: Transcription }): TranscriptionResult {
	const segments = (transcription.segments ?? []).map((segment) => ({
		text: segment.text,
		start: segment.start,
		end: segment.end,
	}));
	return {
		text: segments.map((segment) => segment.text).join(" ").trim(),
		segments,
		language: transcription.language ?? transcription.languageRequested ?? "auto",
	};
}

/**
 * Whisper on the Hornbill server (GPU when available): uploads the mix as a
 * 16 kHz WAV, then follows the job until it's ready. Same result shape as the
 * browser provider, so captions are built the same way.
 */
export function createServerTranscriptionProvider({
	client,
	uploadUrl,
	fetchImpl = ({ url, init }) => globalThis.fetch(url, init),
	sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
	pollMs = POLL_MS,
}: {
	client: HornbillClient;
	/** e.g. `/hornbill-api/api/transcriptions` */
	uploadUrl: string;
	fetchImpl?: (args: { url: string; init: RequestInit }) => Promise<Response>;
	sleep?: (ms: number) => Promise<void>;
	pollMs?: number;
}): TranscriptionProvider {
	async function upload({ args }: { args: TranscribeArgs }): Promise<Transcription> {
		const query = new URLSearchParams({ model: args.modelId });
		if (args.language !== "auto") query.set("language", args.language);
		if (args.backend) query.set("backend", args.backend);
		const wav = encodeWav({
			audio: {
				numberOfChannels: 1,
				sampleRate: args.sampleRate,
				length: args.audio.length,
				getChannelData: () => args.audio,
			},
		});

		let response: Response;
		try {
			response = await fetchImpl({
				url: `${uploadUrl}?${query.toString()}`,
				init: {
					method: "POST",
					headers: { "content-type": "audio/wav" },
					body: wav,
					signal: args.signal,
				},
			});
		} catch (cause) {
			if (args.signal?.aborted) throw abortError();
			throw new TranscriptionUnavailableError({ message: "Couldn't reach the Hornbill server", cause });
		}
		const body: unknown = await response.json().catch(() => null);
		if (response.status >= 500) {
			throw new TranscriptionUnavailableError({
				message: detail({ body, fallback: `The server failed (${response.status})` }),
			});
		}
		if (!response.ok) {
			throw new TranscriptionRejectedError({
				message: detail({ body, fallback: `The server refused the audio (${response.status})` }),
				status: response.status,
			});
		}
		if (!isTranscription(body)) {
			throw new TranscriptionUnavailableError({ message: "The server sent an unexpected response" });
		}
		return body;
	}

	async function cancel({ id }: { id: string }): Promise<void> {
		try {
			await client.POST("/api/transcriptions/{id}/cancel", { params: { path: { id } } });
		} catch {
			// Best effort: the job may already be done.
		}
	}

	return {
		target: "server",
		async transcribe(args) {
			args.onProgress?.({ status: "transcribing", progress: 0, message: "Uploading audio..." });
			let transcription = await upload({ args });

			for (;;) {
				if (args.signal?.aborted) {
					await cancel({ id: transcription.id });
					throw abortError();
				}
				switch (transcription.status) {
					case "ready":
						args.onProgress?.({ status: "complete", progress: 100 });
						return toTranscriptionResult({ transcription });
					case "failed":
						throw new TranscriptionJobFailedError({
							message: transcription.error ?? "The server couldn't transcribe the audio",
						});
					case "cancelled":
						throw abortError();
					case "queued":
						args.onProgress?.({
							status: "transcribing",
							progress: 0,
							message: "Waiting for the server...",
						});
						break;
					case "running":
						args.onProgress?.({
							status: "transcribing",
							progress: Math.round((transcription.progress ?? 0) * 100),
							message: "Transcribing on the server...",
						});
						break;
				}
				await sleep(pollMs);
				const { data, response } = await client.GET("/api/transcriptions/{id}", {
					params: { path: { id: transcription.id } },
				});
				if (!data) {
					throw new TranscriptionJobFailedError({
						message: `Lost track of the server transcription (${response.status})`,
					});
				}
				transcription = data;
			}
		},
	};
}
