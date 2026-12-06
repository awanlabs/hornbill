import type { MediaAsset } from "@/media/types";
import type { ServerMediaApi, ServerProjectMedia } from "./types";

export interface HydrateResult {
	/** Every media item the project should show, local copies first. */
	assets: MediaAsset[];
	/** Assets downloaded from the server (to cache locally). */
	downloaded: MediaAsset[];
	/** Local assets the server doesn't have yet (to upload). */
	notOnServer: MediaAsset[];
	/** Server entries, by media id (for sync state). */
	server: Map<string, ServerProjectMedia>;
}

/**
 * Merge the browser's copies of a project's media with what the server has.
 *
 * - On this device already: use the local file (original quality).
 * - Only on the server: download the proxy for video (if produced yet), or
 *   the original for images/audio (small), and wrap it as a `File` so every
 *   existing consumer keeps working.
 *
 * A failed download is skipped (the clip shows as missing) rather than
 * failing the whole project.
 */
export async function hydrateProjectMedia({
	projectId,
	local,
	api,
	createObjectUrl = (blob) => URL.createObjectURL(blob),
	onDownloadError = ({ entry, error }) =>
		console.error(`Failed to download media ${entry.filename}:`, error),
}: {
	projectId: string;
	local: MediaAsset[];
	api: ServerMediaApi;
	createObjectUrl?: (blob: Blob) => string;
	onDownloadError?: (args: {
		entry: ServerProjectMedia;
		error: unknown;
	}) => void;
}): Promise<HydrateResult> {
	const entries = await api.listProjectMedia({ projectId });
	const server = new Map(entries.map((entry) => [entry.mediaId, entry]));
	const localIds = new Set(local.map((asset) => asset.id));

	const assets = local.map((asset) => {
		const entry = server.get(asset.id);
		return entry && !asset.serverAssetId
			? { ...asset, serverAssetId: entry.assetId }
			: asset;
	});
	const notOnServer = local.filter((asset) => !server.has(asset.id));

	const downloaded: MediaAsset[] = [];
	for (const entry of entries) {
		if (localIds.has(entry.mediaId) || entry.status === "failed") continue;
		const useProxy = entry.kind === "video" && entry.files.includes("proxy");
		try {
			const blob = await api.download({
				assetId: entry.assetId,
				kind: useProxy ? "proxy" : "original",
			});
			const file = new File([blob], entry.filename, {
				type: useProxy ? "video/mp4" : entry.mime,
			});
			downloaded.push(
				toMediaAsset({ entry, file, useProxy, api, createObjectUrl }),
			);
		} catch (error) {
			onDownloadError({ entry, error });
		}
	}

	return {
		assets: [...assets, ...downloaded],
		downloaded,
		notOnServer,
		server,
	};
}

export function toMediaAsset({
	entry,
	file,
	useProxy,
	api,
	createObjectUrl,
}: {
	entry: ServerProjectMedia;
	file: File;
	useProxy: boolean;
	api: ServerMediaApi;
	createObjectUrl: (blob: Blob) => string;
}): MediaAsset {
	const fps = entry.fps
		? Math.round(entry.fps.numerator / entry.fps.denominator)
		: undefined;
	return {
		id: entry.mediaId,
		name: entry.filename,
		type: entry.kind,
		file,
		url: createObjectUrl(file),
		width: entry.width ?? undefined,
		height: entry.height ?? undefined,
		duration: entry.durationMs === null ? undefined : entry.durationMs / 1000,
		fps,
		hasAudio: entry.hasAudio ?? undefined,
		thumbnailUrl: entry.files.includes("thumbnail")
			? api.fileUrl({ assetId: entry.assetId, kind: "thumbnail" })
			: undefined,
		quality: useProxy ? "proxy" : "original",
		serverAssetId: entry.assetId,
	};
}

/**
 * Before exporting: replace proxy-quality files with their originals, so the
 * export is full quality. Returns the assets with originals swapped in.
 */
export async function ensureOriginals({
	assets,
	api,
	createObjectUrl = (blob) => URL.createObjectURL(blob),
	onProgress,
}: {
	assets: MediaAsset[];
	api: ServerMediaApi;
	createObjectUrl?: (blob: Blob) => string;
	onProgress?: (args: { done: number; total: number }) => void;
}): Promise<MediaAsset[]> {
	const proxies = assets.flatMap((asset) =>
		asset.quality === "proxy" && asset.serverAssetId
			? [{ asset, assetId: asset.serverAssetId }]
			: [],
	);
	if (proxies.length === 0) return assets;

	const replaced = new Map<string, MediaAsset>();
	let done = 0;
	for (const { asset, assetId } of proxies) {
		const blob = await api.download({ assetId, kind: "original" });
		const file = new File([blob], asset.name, {
			type: blob.type || asset.file.type,
		});
		replaced.set(asset.id, {
			...asset,
			file,
			url: createObjectUrl(file),
			quality: "original",
		});
		done += 1;
		onProgress?.({ done, total: proxies.length });
	}
	return assets.map((asset) => replaced.get(asset.id) ?? asset);
}
