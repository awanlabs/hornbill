import * as tus from "tus-js-client";
import type { Uploader } from "./types";

/** 50 MB: comfortably under Cloudflare Tunnel's 100 MB request limit. */
export const UPLOAD_CHUNK_BYTES = 50 * 1024 * 1024;
const ASSET_ID_HEADER = "Hornbill-Asset-Id";

/**
 * Resumable uploads to `/api/uploads` (tus 1.0.0, ADR-008). Interrupted
 * uploads resume from where they stopped, also across page reloads
 * (tus-js-client remembers upload URLs by file fingerprint).
 */
export function createTusUploader({
	endpoint,
}: {
	endpoint: string;
}): Uploader {
	return {
		upload({ file, onProgress, signal }) {
			return new Promise<string>((resolve, reject) => {
				let assetId: string | null = null;
				const upload = new tus.Upload(file, {
					endpoint,
					chunkSize: UPLOAD_CHUNK_BYTES,
					retryDelays: [0, 1000, 3000, 10000, 30000],
					removeFingerprintOnSuccess: true,
					metadata: {
						filename: file.name,
						filetype: file.type || "application/octet-stream",
					},
					onProgress: (sent, total) => onProgress(total > 0 ? sent / total : 0),
					onAfterResponse: (_req, res) => {
						const id = res.getHeader(ASSET_ID_HEADER);
						if (id) assetId = id;
					},
					onSuccess: () => {
						if (assetId) resolve(assetId);
						else
							reject(
								new Error(
									"Upload finished but the server returned no asset id",
								),
							);
					},
					onError: (error) => reject(error),
				});

				signal.addEventListener("abort", () => {
					void upload.abort(false);
					reject(new DOMException("Upload cancelled", "AbortError"));
				});

				void upload.findPreviousUploads().then((previous) => {
					if (previous[0]) upload.resumeFromPreviousUpload(previous[0]);
					upload.start();
				});
			});
		},
	};
}
