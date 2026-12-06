import type { MediaType } from "@/media/types";

/** Common media extensions → MIME type (lowercase extension, no dot). */
const MIME_BY_EXTENSION: Readonly<Record<string, string>> = {
	// video
	mp4: "video/mp4",
	m4v: "video/x-m4v",
	mov: "video/quicktime",
	qt: "video/quicktime",
	webm: "video/webm",
	mkv: "video/x-matroska",
	avi: "video/x-msvideo",
	mts: "video/mp2t",
	m2ts: "video/mp2t",
	ts: "video/mp2t",
	"3gp": "video/3gpp",
	ogv: "video/ogg",
	mpg: "video/mpeg",
	mpeg: "video/mpeg",
	wmv: "video/x-ms-wmv",
	flv: "video/x-flv",
	// image
	jpg: "image/jpeg",
	jpeg: "image/jpeg",
	png: "image/png",
	gif: "image/gif",
	webp: "image/webp",
	avif: "image/avif",
	heic: "image/heic",
	heif: "image/heif",
	bmp: "image/bmp",
	tif: "image/tiff",
	tiff: "image/tiff",
	svg: "image/svg+xml",
	// audio
	mp3: "audio/mpeg",
	m4a: "audio/mp4",
	aac: "audio/aac",
	wav: "audio/wav",
	flac: "audio/flac",
	ogg: "audio/ogg",
	oga: "audio/ogg",
	opus: "audio/opus",
	aif: "audio/aiff",
	aiff: "audio/aiff",
	wma: "audio/x-ms-wma",
};

/**
 * Last resort when neither the stored type nor the extension says anything.
 * The server only needs the right top-level type to accept the upload; it
 * probes the real container format itself.
 */
const FALLBACK_BY_MEDIA_TYPE: Readonly<Record<MediaType, string>> = {
	video: "video/mp4",
	image: "image/png",
	audio: "audio/mpeg",
};

/** MIME type from a file name's extension, if it's a known media extension. */
export function guessMimeType({ name }: { name: string }): string | undefined {
	const dot = name.lastIndexOf(".");
	if (dot < 0 || dot === name.length - 1) return undefined;
	return MIME_BY_EXTENSION[name.slice(dot + 1).toLowerCase()];
}

/** The best MIME type available: recorded type, then extension, then media kind. */
export function resolveMimeType({
	mimeType,
	name,
	mediaType,
}: {
	mimeType: string | undefined;
	name: string;
	mediaType: MediaType;
}): string {
	return mimeType || guessMimeType({ name }) || FALLBACK_BY_MEDIA_TYPE[mediaType];
}
