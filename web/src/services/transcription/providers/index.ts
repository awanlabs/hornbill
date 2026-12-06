import type { TranscriptionResult } from "@/transcription/types";
import {
	TranscriptionUnavailableError,
	type TranscribeArgs,
	type TranscriptionProvider,
	type TranscriptionTarget,
} from "./types";

export * from "./types";
export { chooseTranscriptionTarget, serverDeviceLabel } from "./choose";
export { createBrowserTranscriptionProvider } from "./browser-provider";
export { createServerTranscriptionProvider, toTranscriptionResult } from "./server-provider";
export { fetchServerHealth } from "./health";
export * from "./settings";

/**
 * Run on `target`, falling back to the browser only when the server can't be
 * used at all (06_client_fallback, rule 2). Refusals (4xx) and jobs that fail
 * part-way are thrown to the caller: show the error, ask before retrying on
 * the device.
 */
export async function transcribeWithFallback({
	target,
	providers,
	args,
	onFallback,
}: {
	target: TranscriptionTarget;
	providers: Record<TranscriptionTarget, TranscriptionProvider>;
	args: TranscribeArgs;
	onFallback: (args: { reason: string }) => void;
}): Promise<{ result: TranscriptionResult; ranOn: TranscriptionTarget }> {
	if (target === "browser") {
		return { result: await providers.browser.transcribe(args), ranOn: "browser" };
	}
	try {
		return { result: await providers.server.transcribe(args), ranOn: "server" };
	} catch (error) {
		if (!(error instanceof TranscriptionUnavailableError)) throw error;
		onFallback({ reason: error.message });
		return { result: await providers.browser.transcribe(args), ranOn: "browser" };
	}
}
