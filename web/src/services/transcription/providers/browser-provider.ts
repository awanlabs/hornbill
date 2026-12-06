import { transcriptionService } from "@/services/transcription/service";
import type { TranscriptionProvider } from "./types";

/** In-browser Whisper (transformers.js, ONNX): works offline, uses this device. */
export function createBrowserTranscriptionProvider({
	service = transcriptionService,
}: {
	service?: Pick<typeof transcriptionService, "transcribe">;
} = {}): TranscriptionProvider {
	return {
		target: "browser",
		transcribe: ({ audio, language, modelId, onProgress }) =>
			service.transcribe({ audioData: audio, language, modelId, onProgress }),
	};
}
