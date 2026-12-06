import type { Schemas } from "@hornbill/sdk";
import type { TranscriptionPreference, TranscriptionTarget } from "./types";

export interface TargetChoice {
	target: TranscriptionTarget;
	/** Why the browser was chosen when the server was wanted (shown to the user). */
	notice?: string;
}

/**
 * Decide up front where to transcribe (06_client_fallback, rule 1): the
 * server when it says transcription is available, otherwise this device.
 */
export function chooseTranscriptionTarget({
	preference,
	serverMode,
	health,
}: {
	preference: TranscriptionPreference;
	serverMode: boolean;
	health: Schemas["HealthResponse"] | null;
}): TargetChoice {
	if (preference === "browser" || !serverMode) return { target: "browser" };
	const available = health?.status === "ok" && health.transcription?.available === true;
	if (available) return { target: "server" };
	if (preference === "server") {
		return {
			target: "browser",
			notice: "Server transcription isn't available right now, so this runs on your device. It may be slower.",
		};
	}
	return { target: "browser" };
}

/** A short label for the server's transcription hardware, e.g. "GPU" or "CPU". */
export function serverDeviceLabel({ health }: { health: Schemas["HealthResponse"] | null }): string | null {
	const backends = health?.transcription?.backends ?? [];
	if (!health?.transcription?.available) return null;
	return backends.some((backend) => backend.available && backend.device === "cuda") ? "GPU" : "CPU";
}
