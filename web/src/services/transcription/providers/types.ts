import type {
	TranscriptionLanguage,
	TranscriptionModelId,
	TranscriptionProgress,
	TranscriptionResult,
} from "@/transcription/types";

/** Where a transcription runs. */
export type TranscriptionTarget = "server" | "browser";

/** What the user asked for: the server when it's available, or a fixed place. */
export type TranscriptionPreference = "auto" | TranscriptionTarget;

/** Speech-to-text runtime on the server (the browser always uses ONNX). */
export type ServerBackend = "faster-whisper" | "onnx";

export interface TranscribeArgs {
	/** Mono samples at `sampleRate` (the editor's timeline mix). */
	audio: Float32Array;
	sampleRate: number;
	language: TranscriptionLanguage;
	modelId: TranscriptionModelId;
	/** Server only; omitted = the server's default (faster-whisper). */
	backend?: ServerBackend;
	onProgress?: (progress: TranscriptionProgress) => void;
	signal?: AbortSignal;
}

/** Runs speech-to-text somewhere. The UI only talks to this interface. */
export interface TranscriptionProvider {
	readonly target: TranscriptionTarget;
	transcribe(args: TranscribeArgs): Promise<TranscriptionResult>;
}

/**
 * The server couldn't be used at all (unreachable, 5xx) before the job
 * started. Falling back to the browser is fine (06_client_fallback, rule 2).
 */
export class TranscriptionUnavailableError extends Error {
	constructor({ message, cause }: { message: string; cause?: unknown }) {
		super(message, { cause });
		this.name = "TranscriptionUnavailableError";
	}
}

/** The server refused the request (4xx). Show the error; never fall back. */
export class TranscriptionRejectedError extends Error {
	readonly status: number;

	constructor({ message, status }: { message: string; status: number }) {
		super(message);
		this.name = "TranscriptionRejectedError";
		this.status = status;
	}
}

/** A server job failed part-way. Ask the user before switching to the browser. */
export class TranscriptionJobFailedError extends Error {
	constructor({ message }: { message: string }) {
		super(message);
		this.name = "TranscriptionJobFailedError";
	}
}
