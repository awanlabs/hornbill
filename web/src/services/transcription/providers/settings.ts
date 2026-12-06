import { TRANSCRIPTION_MODELS, DEFAULT_TRANSCRIPTION_MODEL } from "@/transcription/models";
import type { TranscriptionModelId } from "@/transcription/types";
import type { ServerBackend, TranscriptionPreference } from "./types";

/** The caption panel's advanced options, kept in localStorage. */
export interface TranscriptionSettings {
	/** auto: the server when it's available, else this device. */
	preference: TranscriptionPreference;
	modelId: TranscriptionModelId;
	/** "default": whatever the server is configured with (faster-whisper unless changed). */
	serverBackend: ServerBackend | "default";
}

export const TRANSCRIPTION_SETTINGS_KEY = "hornbill:transcription-settings";

export const DEFAULT_TRANSCRIPTION_SETTINGS: TranscriptionSettings = {
	preference: "auto",
	modelId: DEFAULT_TRANSCRIPTION_MODEL,
	serverBackend: "default",
};

const PREFERENCES: readonly TranscriptionPreference[] = ["auto", "server", "browser"];
const BACKENDS: readonly TranscriptionSettings["serverBackend"][] = ["default", "faster-whisper", "onnx"];

function pick<T>({ value, allowed, fallback }: { value: unknown; allowed: readonly T[]; fallback: T }): T {
	return allowed.find((candidate) => candidate === value) ?? fallback;
}

/** Whatever was stored (possibly by an older version) → valid settings. */
export function normaliseTranscriptionSettings({ stored }: { stored: unknown }): TranscriptionSettings {
	const raw: Map<string, unknown> =
		typeof stored === "object" && stored !== null ? new Map(Object.entries(stored)) : new Map();
	return {
		preference: pick({ value: raw.get("preference"), allowed: PREFERENCES, fallback: DEFAULT_TRANSCRIPTION_SETTINGS.preference }),
		modelId: pick({
			value: raw.get("modelId"),
			allowed: TRANSCRIPTION_MODELS.map((model) => model.id),
			fallback: DEFAULT_TRANSCRIPTION_SETTINGS.modelId,
		}),
		serverBackend: pick({ value: raw.get("serverBackend"), allowed: BACKENDS, fallback: DEFAULT_TRANSCRIPTION_SETTINGS.serverBackend }),
	};
}
