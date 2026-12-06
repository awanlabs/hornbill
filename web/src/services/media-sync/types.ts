/**
 * Server media sync: types shared by the sync service, its adapters and the
 * UI. See docs 04 "Web client".
 */

/** Where a media item is in its journey to the server. */
export type SyncPhase = "uploading" | "processing" | "ready" | "failed";

export interface MediaSyncState {
	mediaId: string;
	phase: SyncPhase;
	/** 0..1 while uploading. */
	progress: number;
	/** Known once the upload finished. */
	assetId?: string;
	error?: string;
}

/** Uploads a file and resolves with the server asset id. */
export interface Uploader {
	upload(args: {
		file: File;
		onProgress: (fraction: number) => void;
		signal: AbortSignal;
	}): Promise<string>;
}

export type AssetKind = "video" | "image" | "audio";
export type AssetStatus = "processing" | "ready" | "failed";
export type DerivedFileKind = "proxy" | "thumbnail" | "waveform";

/** A project media entry as the server reports it. */
export interface ServerProjectMedia {
	mediaId: string;
	assetId: string;
	filename: string;
	mime: string;
	kind: AssetKind;
	status: AssetStatus;
	durationMs: number | null;
	width: number | null;
	height: number | null;
	fps: { numerator: number; denominator: number } | null;
	hasAudio: boolean | null;
	/** Derived files available so far. */
	files: string[];
}

/** The server endpoints media sync needs (adapter over `@hornbill/sdk`). */
export interface ServerMediaApi {
	listProjectMedia(args: { projectId: string }): Promise<ServerProjectMedia[]>;
	link(args: {
		projectId: string;
		mediaId: string;
		assetId: string;
	}): Promise<void>;
	/** Resolves even if the link did not exist. */
	unlink(args: { projectId: string; mediaId: string }): Promise<void>;
	assetStatus(args: {
		assetId: string;
	}): Promise<{ status: AssetStatus; error: string | null }>;
	download(args: {
		assetId: string;
		kind: "original" | DerivedFileKind;
	}): Promise<Blob>;
	/** Same-origin URL for a derived file, e.g. for `<img src>`. */
	fileUrl(args: { assetId: string; kind: DerivedFileKind }): string;
}
