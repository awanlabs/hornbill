/* eslint-disable @typescript-eslint/no-unsafe-type-assertion -- test doubles: partial fakes of editor types */
import { describe, expect, test } from "bun:test";
import type { MediaAsset } from "@/media/types";
import { ensureOriginals, hydrateProjectMedia } from "../hydrate";
import { MediaSync } from "../media-sync";
import type {
	AssetStatus,
	ServerMediaApi,
	ServerProjectMedia,
	Uploader,
} from "../types";

const PROJECT = "project-1";

/** In-memory server: links, asset statuses, downloadable files. */
class FakeApi implements ServerMediaApi {
	links = new Map<string, string>();
	statuses = new Map<string, AssetStatus[]>();
	entries: ServerProjectMedia[] = [];
	downloads: string[] = [];
	failDownloads = false;

	async listProjectMedia() {
		return this.entries;
	}
	async link({
		mediaId,
		assetId,
	}: {
		projectId: string;
		mediaId: string;
		assetId: string;
	}) {
		this.links.set(mediaId, assetId);
	}
	async unlink({ mediaId }: { projectId: string; mediaId: string }) {
		this.links.delete(mediaId);
	}
	/** Each call consumes the next scripted status; the last one repeats. */
	async assetStatus({ assetId }: { assetId: string }) {
		const script = this.statuses.get(assetId) ?? ["ready"];
		const status =
			script.length > 1 ? (script.shift() as AssetStatus) : script[0];
		return { status, error: status === "failed" ? "corrupt file" : null };
	}
	async download({ assetId, kind }: { assetId: string; kind: string }) {
		if (this.failDownloads) throw new Error("network down");
		this.downloads.push(`${assetId}:${kind}`);
		return new Blob([`${kind} bytes`], {
			type: kind === "proxy" ? "video/mp4" : "video/quicktime",
		});
	}
	fileUrl({ assetId, kind }: { assetId: string; kind: string }) {
		return `/hornbill-api/api/assets/${assetId}/files/${kind}`;
	}
}

/** Upload that the test completes or fails by hand. */
class ManualUploader implements Uploader {
	pending = new Map<
		string,
		{
			resolve: (id: string) => void;
			reject: (e: Error) => void;
			progress: (f: number) => void;
			signal: AbortSignal;
		}
	>();
	started: string[] = [];

	upload({ file, onProgress, signal }: Parameters<Uploader["upload"]>[0]) {
		this.started.push(file.name);
		return new Promise<string>((resolve, reject) => {
			this.pending.set(file.name, {
				resolve,
				reject,
				progress: onProgress,
				signal,
			});
		});
	}
	finish({ name, assetId }: { name: string; assetId: string }) {
		this.pending.get(name)?.resolve(assetId);
	}
}

const file = (name: string) => new File(["bytes"], name, { type: "video/mp4" });
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function setup() {
	const api = new FakeApi();
	const uploader = new ManualUploader();
	const sync = new MediaSync({
		api,
		uploader,
		concurrency: 2,
		pollIntervalMs: 0,
		sleep: async () => {},
	});
	return { api, uploader, sync };
}

describe("MediaSync", () => {
	test("upload → link → processing → ready, with progress and notifications", async () => {
		const { api, uploader, sync } = setup();
		api.statuses.set("asset-1", ["processing", "processing", "ready"]);
		const phases: string[] = [];
		sync.subscribe(() =>
			phases.push(sync.getState({ mediaId: "m1" })?.phase ?? "gone"),
		);

		sync.track({ projectId: PROJECT, mediaId: "m1", file: file("a.mp4") });
		expect(sync.getState({ mediaId: "m1" })).toMatchObject({
			phase: "uploading",
			progress: 0,
		});

		uploader.pending.get("a.mp4")?.progress(0.5);
		expect(sync.getState({ mediaId: "m1" })?.progress).toBe(0.5);

		uploader.finish({ name: "a.mp4", assetId: "asset-1" });
		await flush();
		await flush();
		expect(api.links.get("m1")).toBe("asset-1");
		expect(sync.getState({ mediaId: "m1" })).toMatchObject({
			phase: "ready",
			assetId: "asset-1",
		});
		expect(phases).toContain("processing");
		expect(sync.hasPendingUploads()).toBe(false);
	});

	test("runs at most `concurrency` uploads at once and ignores duplicates", async () => {
		const { uploader, sync } = setup();
		for (const name of ["a", "b", "c"]) {
			sync.track({ projectId: PROJECT, mediaId: name, file: file(name) });
		}
		sync.track({ projectId: PROJECT, mediaId: "a", file: file("a") });
		expect(uploader.started).toEqual(["a", "b"]);

		uploader.finish({ name: "a", assetId: "asset-a" });
		await flush();
		await flush();
		expect(uploader.started).toEqual(["a", "b", "c"]);
	});

	test("a failed upload or processing ends in `failed` with the reason", async () => {
		const { api, uploader, sync } = setup();
		sync.track({ projectId: PROJECT, mediaId: "m1", file: file("a.mp4") });
		uploader.pending.get("a.mp4")?.reject(new Error("offline"));
		await flush();
		expect(sync.getState({ mediaId: "m1" })).toMatchObject({
			phase: "failed",
			error: "offline",
		});

		api.statuses.set("asset-2", ["failed"]);
		sync.track({ projectId: PROJECT, mediaId: "m2", file: file("b.mp4") });
		uploader.finish({ name: "b.mp4", assetId: "asset-2" });
		await flush();
		await flush();
		expect(sync.getState({ mediaId: "m2" })).toMatchObject({
			phase: "failed",
			error: "corrupt file",
		});
	});

	test("removing media aborts its upload and unlinks it; undo relinks without re-uploading", async () => {
		const { api, uploader, sync } = setup();
		sync.track({ projectId: PROJECT, mediaId: "m1", file: file("a.mp4") });
		const running = uploader.pending.get("a.mp4");
		await sync.remove({ projectId: PROJECT, mediaId: "m1" });
		expect(running?.signal.aborted).toBe(true);
		expect(sync.getState({ mediaId: "m1" })).toBeUndefined();

		// A synced item: removal unlinks, undo relinks with the known asset.
		sync.markSynced({ mediaId: "m2", assetId: "asset-2", status: "ready" });
		api.links.set("m2", "asset-2");
		await sync.remove({ projectId: PROJECT, mediaId: "m2" });
		expect(api.links.has("m2")).toBe(false);

		await sync.restore({
			projectId: PROJECT,
			mediaId: "m2",
			file: file("b.mp4"),
			assetId: "asset-2",
		});
		expect(api.links.get("m2")).toBe("asset-2");
		expect(uploader.started).toEqual(["a.mp4"]);
		expect(sync.getState({ mediaId: "m2" })?.phase).toBe("ready");
	});
});

function entry(overrides: Partial<ServerProjectMedia>): ServerProjectMedia {
	return {
		mediaId: "m",
		assetId: "asset",
		filename: "clip.mov",
		mime: "video/quicktime",
		kind: "video",
		status: "ready",
		durationMs: 2500,
		width: 1080,
		height: 1920,
		fps: { numerator: 30000, denominator: 1001 },
		hasAudio: true,
		files: ["proxy", "thumbnail"],
		...overrides,
	};
}

const localAsset = (id: string) =>
	({
		id,
		name: `${id}.mp4`,
		type: "video",
		file: file(`${id}.mp4`),
	}) as MediaAsset;

describe("hydrateProjectMedia", () => {
	test("prefers local files, downloads proxies for server-only video, reports what to upload", async () => {
		const api = new FakeApi();
		api.entries = [
			entry({ mediaId: "local-and-server", assetId: "a1" }),
			entry({ mediaId: "server-only-video", assetId: "a2" }),
			entry({
				mediaId: "server-only-photo",
				assetId: "a3",
				kind: "image",
				mime: "image/jpeg",
				files: ["thumbnail"],
				durationMs: null,
			}),
			entry({ mediaId: "broken", assetId: "a4", status: "failed" }),
		];

		const result = await hydrateProjectMedia({
			projectId: PROJECT,
			local: [localAsset("local-and-server"), localAsset("local-only")],
			api,
			createObjectUrl: () => "blob:fake",
		});

		expect(result.notOnServer.map((a) => a.id)).toEqual(["local-only"]);
		expect(api.downloads).toEqual(["a2:proxy", "a3:original"]);
		expect(result.assets.map((a) => a.id)).toEqual([
			"local-and-server",
			"local-only",
			"server-only-video",
			"server-only-photo",
		]);
		expect(result.assets[0].serverAssetId).toBe("a1");

		const video = result.downloaded[0];
		expect(video).toMatchObject({
			type: "video",
			quality: "proxy",
			serverAssetId: "a2",
			duration: 2.5,
			fps: 30,
			width: 1080,
			height: 1920,
			thumbnailUrl: "/hornbill-api/api/assets/a2/files/thumbnail",
		});
		expect(video.file.type).toBe("video/mp4");
		expect(result.downloaded[1]).toMatchObject({
			quality: "original",
			duration: undefined,
		});
	});

	test("a download failure skips that clip instead of failing the project", async () => {
		const api = new FakeApi();
		api.entries = [entry({ mediaId: "m", assetId: "a" })];
		api.failDownloads = true;
		const errors: string[] = [];
		const result = await hydrateProjectMedia({
			projectId: PROJECT,
			local: [],
			api,
			onDownloadError: ({ entry: e }) => errors.push(e.mediaId),
		});
		expect(result.assets).toEqual([]);
		expect(errors).toEqual(["m"]);
	});
});

describe("ensureOriginals", () => {
	test("swaps proxy files for originals before export", async () => {
		const api = new FakeApi();
		const proxy = {
			...localAsset("p"),
			quality: "proxy",
			serverAssetId: "a1",
		} as MediaAsset;
		const original = localAsset("o");
		const progress: number[] = [];

		const assets = await ensureOriginals({
			assets: [proxy, original],
			api,
			createObjectUrl: () => "blob:original",
			onProgress: ({ done }) => progress.push(done),
		});

		expect(api.downloads).toEqual(["a1:original"]);
		expect(assets[0]).toMatchObject({
			id: "p",
			quality: "original",
			url: "blob:original",
		});
		expect(await assets[0].file.text()).toBe("original bytes");
		expect(assets[1]).toBe(original);
		expect(progress).toEqual([1]);
	});
});
