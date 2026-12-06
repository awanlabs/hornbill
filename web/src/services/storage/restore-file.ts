import { resolveMimeType } from "@/media/mime";
import type { MediaAssetData } from "./types";

/**
 * Rebuild the user's file from browser storage. OPFS keeps only the bytes,
 * under the media id: the stored file's name is the id and its type is "".
 * Uploading that would send `application/octet-stream` (rejected with 415)
 * and the id as the filename, so restore both from the metadata. Wrapping a
 * File in a File doesn't copy its bytes.
 */
export function restoreStoredFile({
	stored,
	metadata,
}: {
	stored: File;
	metadata: Pick<MediaAssetData, "name" | "type" | "mimeType" | "lastModified">;
}): File {
	return new File([stored], metadata.name, {
		type: resolveMimeType({
			// Metadata saved before mimeType existed falls back to the extension.
			mimeType: metadata.mimeType || stored.type || undefined,
			name: metadata.name,
			mediaType: metadata.type,
		}),
		lastModified: metadata.lastModified,
	});
}
