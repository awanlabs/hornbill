import type { MediaSyncState, ServerMediaApi, Uploader } from "./types";

interface Job {
	projectId: string;
	mediaId: string;
	file: File;
}

type Sleep = (ms: number) => Promise<void>;

/**
 * Keeps a project's media in sync with the server, in the background:
 *
 *     uploading (progress) → link to project → processing → ready | failed
 *
 * Follows the editor's manager pattern: plain class, `subscribe()` for the
 * UI, collaborators injected (Uploader, ServerMediaApi) so it is testable
 * without network or WASM.
 */
export class MediaSync {
	private readonly api: ServerMediaApi;
	private readonly uploader: Uploader;
	private readonly concurrency: number;
	private readonly pollIntervalMs: number;
	private readonly sleep: Sleep;

	private states = new Map<string, MediaSyncState>();
	private queue: Job[] = [];
	private active = new Map<string, AbortController>();
	private listeners = new Set<() => void>();

	constructor({
		api,
		uploader,
		concurrency = 2,
		pollIntervalMs = 3000,
		sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
	}: {
		api: ServerMediaApi;
		uploader: Uploader;
		concurrency?: number;
		pollIntervalMs?: number;
		sleep?: Sleep;
	}) {
		this.api = api;
		this.uploader = uploader;
		this.concurrency = Math.max(1, concurrency);
		this.pollIntervalMs = pollIntervalMs;
		this.sleep = sleep;
	}

	/** Upload a newly imported (or not yet synced) file and link it. */
	track({ projectId, mediaId, file }: Job): void {
		if (
			this.active.has(mediaId) ||
			this.queue.some((job) => job.mediaId === mediaId)
		) {
			return;
		}
		this.setState({ mediaId, phase: "uploading", progress: 0 });
		this.queue.push({ projectId, mediaId, file });
		this.pump();
	}

	/** Media already on the server (e.g. opened on another device). */
	markSynced({
		mediaId,
		assetId,
		status,
		error,
	}: {
		mediaId: string;
		assetId: string;
		status: "processing" | "ready" | "failed";
		error?: string | null;
	}): void {
		this.setState({
			mediaId,
			phase: status,
			progress: 1,
			assetId,
			error: error ?? undefined,
		});
	}

	/** Watch an already-linked asset until processing finishes. */
	watch({ mediaId, assetId }: { mediaId: string; assetId: string }): void {
		void this.pollUntilDone({ mediaId, assetId });
	}

	/** Media removed from the project: stop uploading and unlink it. */
	async remove({
		projectId,
		mediaId,
	}: {
		projectId: string;
		mediaId: string;
	}): Promise<void> {
		this.queue = this.queue.filter((job) => job.mediaId !== mediaId);
		this.active.get(mediaId)?.abort();
		this.active.delete(mediaId);
		const known = this.states.get(mediaId);
		this.states.delete(mediaId);
		this.notify();
		if (known?.assetId) {
			await this.api.unlink({ projectId, mediaId });
		}
	}

	/**
	 * Undo of a removal: relink if the server already has the asset,
	 * otherwise upload again.
	 */
	async restore({
		projectId,
		mediaId,
		file,
		assetId,
	}: Job & { assetId?: string }): Promise<void> {
		if (!assetId) {
			this.track({ projectId, mediaId, file });
			return;
		}
		await this.api.link({ projectId, mediaId, assetId });
		this.setState({ mediaId, phase: "processing", progress: 1, assetId });
		await this.pollUntilDone({ mediaId, assetId });
	}

	/** Retry a failed upload. */
	retry({ projectId, mediaId, file }: Job): void {
		this.states.delete(mediaId);
		this.track({ projectId, mediaId, file });
	}

	getState({ mediaId }: { mediaId: string }): MediaSyncState | undefined {
		return this.states.get(mediaId);
	}

	getStates(): MediaSyncState[] {
		return [...this.states.values()];
	}

	/** Uploads queued or running (e.g. to warn before leaving the page). */
	hasPendingUploads(): boolean {
		return this.queue.length > 0 || this.active.size > 0;
	}

	subscribe(listener: () => void): () => void {
		this.listeners.add(listener);
		return () => this.listeners.delete(listener);
	}

	private pump(): void {
		while (this.active.size < this.concurrency && this.queue.length > 0) {
			const job = this.queue.shift();
			if (!job) break;
			const controller = new AbortController();
			this.active.set(job.mediaId, controller);
			void this.run({ job, signal: controller.signal }).finally(() => {
				if (this.active.get(job.mediaId) === controller) {
					this.active.delete(job.mediaId);
				}
				this.pump();
			});
		}
	}

	private async run({
		job,
		signal,
	}: {
		job: Job;
		signal: AbortSignal;
	}): Promise<void> {
		const { projectId, mediaId, file } = job;
		try {
			const assetId = await this.uploader.upload({
				file,
				signal,
				onProgress: (fraction) => {
					if (!signal.aborted) {
						this.setState({ mediaId, phase: "uploading", progress: fraction });
					}
				},
			});
			if (signal.aborted) return;
			await this.api.link({ projectId, mediaId, assetId });
			if (signal.aborted) return;
			this.setState({ mediaId, phase: "processing", progress: 1, assetId });
			await this.pollUntilDone({ mediaId, assetId });
		} catch (error) {
			if (signal.aborted) return;
			this.setState({
				mediaId,
				phase: "failed",
				progress: this.states.get(mediaId)?.progress ?? 0,
				error: error instanceof Error ? error.message : String(error),
			});
		}
	}

	private async pollUntilDone({
		mediaId,
		assetId,
	}: {
		mediaId: string;
		assetId: string;
	}): Promise<void> {
		for (;;) {
			// Stop if the media was removed meanwhile.
			if (this.states.get(mediaId)?.assetId !== assetId) return;
			let result: Awaited<ReturnType<ServerMediaApi["assetStatus"]>>;
			try {
				result = await this.api.assetStatus({ assetId });
			} catch {
				await this.sleep(this.pollIntervalMs);
				continue; // transient: keep polling
			}
			if (this.states.get(mediaId)?.assetId !== assetId) return;
			if (result.status !== "processing") {
				this.setState({
					mediaId,
					phase: result.status,
					progress: 1,
					assetId,
					error: result.error ?? undefined,
				});
				return;
			}
			await this.sleep(this.pollIntervalMs);
		}
	}

	private setState(state: MediaSyncState): void {
		this.states.set(state.mediaId, state);
		this.notify();
	}

	private notify(): void {
		for (const listener of this.listeners) listener();
	}
}
