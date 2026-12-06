/* eslint-disable @typescript-eslint/no-unsafe-type-assertion -- test doubles: minimal fakes of editor types (branded MediaTime needs WASM, which bun cannot load) */
import { describe, expect, test } from "bun:test";
import type { MediaAsset } from "@/media/types";
import type { TProject, TProjectMetadata } from "@/project/types";
import {
	type BrowserProjects,
	findBrowserOnlyProjects,
	importBrowserProjects,
} from "../import";
import { ProjectRejectedError, ProjectServerUnavailableError } from "../types";

function meta({ id, name = id }: { id: string; name?: string }): TProjectMetadata {
	return { id, name, updatedAt: new Date(0), createdAt: new Date(0) } as unknown as TProjectMetadata;
}

function project({ id }: { id: string }): TProject {
	return { metadata: meta({ id }) } as unknown as TProject;
}

function asset({ id, serverAssetId }: { id: string; serverAssetId?: string }): MediaAsset {
	return { id, name: `${id}.mp4`, type: "video", file: new File(["x"], `${id}.mp4`), serverAssetId } as MediaAsset;
}

class FakeBrowser implements BrowserProjects {
	projects = new Map<string, TProject>();
	unreadable = new Set<string>();
	removed: string[] = [];

	constructor({ ids }: { ids: string[] }) {
		for (const id of ids) this.projects.set(id, project({ id }));
	}

	async listProjects() {
		return [...this.projects.keys()].map((id) => meta({ id }));
	}

	async loadProject({ id }: { id: string }) {
		if (this.unreadable.has(id)) return null;
		return this.projects.get(id) ?? null;
	}

	async removeProject({ id }: { id: string }) {
		this.removed.push(id);
		this.projects.delete(id);
	}
}

function setup({ ids, serverIds = [] }: { ids: string[]; serverIds?: string[] }) {
	const browser = new FakeBrowser({ ids });
	const created: string[] = [];
	const serverHas = new Set(serverIds);
	const failNext = new Map<string, Error>();
	const server = {
		listProjects: async () => [...serverHas].map((id) => meta({ id })),
		createProject: async ({ project: p }: { project: TProject }) => {
			const id = p.metadata.id;
			const failure = failNext.get(id);
			if (failure) throw failure;
			if (serverHas.has(id)) {
				throw new ProjectRejectedError({ message: "exists", status: 409 });
			}
			serverHas.add(id);
			created.push(id);
		},
	};
	const mediaByProject = new Map<string, MediaAsset[]>();
	const media = { listMedia: async ({ projectId }: { projectId: string }) => mediaByProject.get(projectId) ?? [] };
	const tracked: string[] = [];
	const uploads = { track: ({ mediaId }: { mediaId: string }) => void tracked.push(mediaId) };
	return { browser, server, created, failNext, mediaByProject, media, tracked, uploads };
}

describe("findBrowserOnlyProjects", () => {
	test("offers only projects the server doesn't have", async () => {
		const { browser, server } = setup({ ids: ["a", "b", "c"], serverIds: ["b"] });
		const found = await findBrowserOnlyProjects({ browser, server });
		expect(found.map((p) => p.id)).toEqual(["a", "c"]);
	});

	test("doesn't call the server when the browser has nothing", async () => {
		const { server } = setup({ ids: [] });
		let called = false;
		const found = await findBrowserOnlyProjects({
			browser: { listProjects: async () => [] },
			server: { listProjects: async () => ((called = true), []) },
		});
		expect(found).toEqual([]);
		expect(called).toBe(false);
		void server;
	});
});

describe("importBrowserProjects", () => {
	test("creates each project with its id, queues its unsynced media, then removes the browser entry", async () => {
		const s = setup({ ids: ["p1", "p2"] });
		s.mediaByProject.set("p1", [asset({ id: "m1" }), asset({ id: "m2", serverAssetId: "srv" })]);
		const progress: number[] = [];

		const outcomes = await importBrowserProjects({
			projects: [meta({ id: "p1", name: "Trip" }), meta({ id: "p2" })],
			browser: s.browser,
			server: s.server,
			media: s.media,
			uploads: s.uploads,
			onProgress: ({ done }) => progress.push(done),
		});

		expect(outcomes).toEqual([
			{ id: "p1", name: "Trip", status: "imported", mediaQueued: 1 },
			{ id: "p2", name: "p2", status: "imported", mediaQueued: 0 },
		]);
		expect(s.created).toEqual(["p1", "p2"]);
		expect(s.tracked).toEqual(["m1"]);
		expect(s.browser.removed).toEqual(["p1", "p2"]);
		expect(progress).toEqual([1, 2]);
	});

	test("failures keep the browser copy and don't stop the rest", async () => {
		const s = setup({ ids: ["down", "rejected", "unreadable", "ok"] });
		s.failNext.set("down", new ProjectServerUnavailableError({ message: "could not reach the Hornbill server" }));
		s.failNext.set("rejected", new ProjectRejectedError({ message: "document is invalid", status: 422 }));
		s.browser.unreadable.add("unreadable");

		const outcomes = await importBrowserProjects({
			projects: ["down", "rejected", "unreadable", "ok"].map((id) => meta({ id })),
			browser: s.browser,
			server: s.server,
			media: s.media,
			uploads: s.uploads,
		});

		expect(outcomes.map((o) => [o.id, o.status])).toEqual([
			["down", "failed"],
			["rejected", "failed"],
			["unreadable", "failed"],
			["ok", "imported"],
		]);
		expect(outcomes[0].error).toContain("could not reach");
		expect(outcomes[1].error).toBe("document is invalid");
		expect(s.browser.removed).toEqual(["ok"]);
	});

	test("a project already on the server is skipped and left in place", async () => {
		const s = setup({ ids: ["dup"], serverIds: ["dup"] });
		const [outcome] = await importBrowserProjects({
			projects: [meta({ id: "dup" })],
			browser: s.browser,
			server: s.server,
			media: s.media,
			uploads: s.uploads,
		});
		expect(outcome.status).toBe("already-on-server");
		expect(s.browser.removed).toEqual([]);
	});

	test("media listing failing still counts as imported (media uploads on next open)", async () => {
		const s = setup({ ids: ["p"] });
		const [outcome] = await importBrowserProjects({
			projects: [meta({ id: "p" })],
			browser: s.browser,
			server: s.server,
			media: { listMedia: async () => Promise.reject(new Error("OPFS unavailable")) },
			uploads: s.uploads,
		});
		expect(outcome).toEqual({ id: "p", name: "p", status: "imported", mediaQueued: 0 });
		expect(s.browser.removed).toEqual(["p"]);
	});
});
