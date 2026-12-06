import type { EditorCore } from "@/core";
import { toast } from "sonner";
import type { MediaAsset } from "@/media/types";
import { storageService } from "@/services/storage/service";
import { generateUUID } from "@/utils/id";
import { videoCache } from "@/services/video-cache/service";
import { waveformCache } from "@/services/waveform-cache/service";
import { BatchCommand, RemoveMediaAssetCommand } from "@/commands";
import {
	ensureOriginals,
	getServerMedia,
	hydrateProjectMedia,
} from "@/services/media-sync";

export class MediaManager {
	private assets: MediaAsset[] = [];
	private isLoading = false;
	private listeners = new Set<() => void>();
	/** Server media sync; `null` in local mode (no server configured). */
	private readonly server = getServerMedia();

	constructor(private editor: EditorCore) {}

	/** Upload / processing state per media id (server mode), for the UI. */
	getSync() {
		return this.server?.sync ?? null;
	}

	async addMediaAsset({
		projectId,
		asset,
	}: {
		projectId: string;
		asset: Omit<MediaAsset, "id">;
	}): Promise<MediaAsset | null> {
		const newAsset: MediaAsset = {
			...asset,
			id: generateUUID(),
		};

		this.assets = [...this.assets, newAsset];
		this.notify();

		try {
			await storageService.saveMediaAsset({ projectId, mediaAsset: newAsset });
			this.editor.project.ratchetFpsForImportedMedia({
				importedAssets: [newAsset],
			});
			// Server mode: upload in the background; the clip is usable now.
			this.server?.sync.track({
				projectId,
				mediaId: newAsset.id,
				file: newAsset.file,
			});
			return newAsset;
		} catch (error) {
			console.error("Failed to save media asset:", error);
			this.assets = this.assets.filter((asset) => asset.id !== newAsset.id);
			this.notify();

			if (storageService.isQuotaExceededError({ error })) {
				toast.error("Not enough browser storage", {
					description: error instanceof Error ? error.message : undefined,
				});
			}

			return null;
		}
	}

	removeMediaAsset({ projectId, id }: { projectId: string; id: string }): void {
		this.removeMediaAssets({ projectId, ids: [id] });
	}

	removeMediaAssets({
		projectId,
		ids,
	}: {
		projectId: string;
		ids: string[];
	}): void {
		const uniqueIds = [...new Set(ids)];
		if (uniqueIds.length === 0) {
			return;
		}

		const command =
			uniqueIds.length === 1
				? new RemoveMediaAssetCommand({
						projectId,
						assetId: uniqueIds[0],
					})
				: new BatchCommand(
						uniqueIds.map(
							(id) =>
								new RemoveMediaAssetCommand({
									projectId,
									assetId: id,
								}),
						),
					);

		this.editor.command.execute({ command });
	}

	async loadProjectMedia({ projectId }: { projectId: string }): Promise<void> {
		this.isLoading = true;
		this.notify();

		try {
			const mediaAssets = await storageService.loadAllMediaAssets({
				projectId,
			});
			this.assets = mediaAssets;
			this.notify();
			if (this.server) {
				await this.syncWithServer({ projectId, local: mediaAssets });
			}
		} catch (error) {
			console.error("Failed to load media assets:", error);
		} finally {
			this.isLoading = false;
			this.notify();
		}
	}

	/**
	 * Server mode: add media that only the server has (another device
	 * uploaded it), cache those downloads locally, and resume uploads of
	 * local media the server doesn't have yet.
	 */
	private async syncWithServer({
		projectId,
		local,
	}: {
		projectId: string;
		local: MediaAsset[];
	}): Promise<void> {
		if (!this.server) return;
		const { sync, api } = this.server;
		try {
			const result = await hydrateProjectMedia({ projectId, local, api });
			this.assets = result.assets;
			this.notify();

			for (const asset of result.downloaded) {
				await storageService
					.saveMediaAsset({ projectId, mediaAsset: asset })
					.catch((error) =>
						console.error("Failed to cache media locally:", error),
					);
			}
			for (const [mediaId, entry] of result.server) {
				sync.markSynced({
					mediaId,
					assetId: entry.assetId,
					status: entry.status,
				});
				if (entry.status === "processing") {
					sync.watch({ mediaId, assetId: entry.assetId });
				}
			}
			for (const asset of result.notOnServer) {
				sync.track({ projectId, mediaId: asset.id, file: asset.file });
			}
		} catch (error) {
			// The server being down must not stop the user editing local media.
			console.error("Failed to sync media with the server:", error);
		}
	}

	/** Called by RemoveMediaAssetCommand after a media item is removed. */
	mediaRemoved({
		projectId,
		mediaId,
	}: {
		projectId: string;
		mediaId: string;
	}): void {
		this.server?.sync
			.remove({ projectId, mediaId })
			.catch((error) =>
				console.error("Failed to unlink media on the server:", error),
			);
	}

	/** Called when a removal is undone. */
	mediaRestored({
		projectId,
		asset,
	}: {
		projectId: string;
		asset: MediaAsset;
	}): void {
		this.server?.sync
			.restore({
				projectId,
				mediaId: asset.id,
				file: asset.file,
				assetId: asset.serverAssetId,
			})
			.catch((error) =>
				console.error("Failed to relink media on the server:", error),
			);
	}

	/**
	 * Before export: make sure every clip uses its original, downloading
	 * originals for proxy-quality media (opened on another device).
	 */
	async ensureOriginalsForExport({
		onProgress,
	}: {
		onProgress?: (args: { done: number; total: number }) => void;
	} = {}): Promise<void> {
		if (!this.server) return;
		const assets = await ensureOriginals({
			assets: this.assets,
			api: this.server.api,
			onProgress,
		});
		if (assets !== this.assets) {
			this.assets = assets;
			this.notify();
		}
	}

	async clearProjectMedia({ projectId }: { projectId: string }): Promise<void> {
		waveformCache.clearAll();

		this.assets.forEach((asset) => {
			if (asset.url) {
				URL.revokeObjectURL(asset.url);
			}
			if (asset.thumbnailUrl) {
				URL.revokeObjectURL(asset.thumbnailUrl);
			}
		});

		const mediaIds = this.assets.map((asset) => asset.id);
		this.assets = [];
		this.notify();

		try {
			await Promise.all(
				mediaIds.map((id) =>
					storageService.deleteMediaAsset({ projectId, id }),
				),
			);
		} catch (error) {
			console.error("Failed to clear media assets from storage:", error);
		}
	}

	clearAllAssets(): void {
		videoCache.clearAll();
		waveformCache.clearAll();

		this.assets.forEach((asset) => {
			if (asset.url) {
				URL.revokeObjectURL(asset.url);
			}
			if (asset.thumbnailUrl) {
				URL.revokeObjectURL(asset.thumbnailUrl);
			}
		});

		this.assets = [];
		this.notify();
	}

	getAssets(): MediaAsset[] {
		return this.assets;
	}

	setAssets({ assets }: { assets: MediaAsset[] }): void {
		this.assets = assets;
		this.notify();
	}

	isLoadingMedia(): boolean {
		return this.isLoading;
	}

	subscribe(listener: () => void): () => void {
		this.listeners.add(listener);
		return () => this.listeners.delete(listener);
	}

	private notify(): void {
		this.listeners.forEach((fn) => {
			fn();
		});
	}
}
