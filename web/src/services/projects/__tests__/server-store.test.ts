/* eslint-disable @typescript-eslint/no-unsafe-type-assertion -- test doubles: minimal fakes of editor types (branded MediaTime needs WASM, which bun cannot load) */
import { beforeEach, describe, expect, test } from "bun:test";
import { createHornbillClient, type Schemas } from "@hornbill/sdk";
import type { TProject } from "@/project/types";
import type { SerializedProject } from "@/services/storage/types";
import { createServerProjectStore, type ProjectCodec } from "../server-store";
import {
	ProjectConflictError,
	ProjectRejectedError,
	ProjectServerUnavailableError,
} from "../types";

/**
 * In-memory stand-in for the Hornbill API: the same routes, optimistic
 * locking and status codes as `server/src/routes/projects.rs`, driven
 * through the real generated SDK client.
 */
class FakeHornbillApi {
	projects = new Map<
		string,
		{ version: number; document: unknown; name: string }
	>();
	failNext: "network" | number | null = null;
	requests: string[] = [];

	fetch = async (input: Request): Promise<Response> => {
		const url = new URL(input.url);
		const route = `${input.method} ${url.pathname}`;
		this.requests.push(route);

		if (this.failNext === "network") {
			this.failNext = null;
			throw new TypeError("fetch failed");
		}
		if (typeof this.failNext === "number") {
			const status = this.failNext;
			this.failNext = null;
			return problem({ status, code: "internal", detail: "boom" });
		}

		const match = url.pathname.match(
			/^\/api\/projects(?:\/([^/]+))?(\/document)?$/,
		);
		if (!match)
			return problem({ status: 404, code: "not_found", detail: "no route" });
		const [, id, isDocument] = match;
		const body =
			input.method === "GET" || input.method === "DELETE"
				? null
				: await input.json();

		if (!id && input.method === "GET") {
			return json({
				status: 200,
				body: [...this.projects].map(([projectId, p]) =>
					summary({ id: projectId, ...p }),
				),
			});
		}
		if (!id && input.method === "POST") {
			if (this.projects.has(body.id)) {
				return problem({
					status: 409,
					code: "already_exists",
					detail: "taken",
				});
			}
			const version = body.document ? 1 : 0;
			this.projects.set(body.id, {
				version,
				document: body.document ?? null,
				name: body.name,
			});
			return json({
				status: 201,
				body: summary({
					id: body.id,
					version,
					name: body.name,
					document: body.document,
				}),
			});
		}

		const project = id ? this.projects.get(id) : undefined;
		if (!id || !project)
			return problem({
				status: 404,
				code: "not_found",
				detail: "project not found",
			});

		if (input.method === "GET" && !isDocument) {
			return json({
				status: 200,
				body: {
					project: summary({ id, ...project }),
					document: project.version > 0 ? project.document : null,
				},
			});
		}
		if (input.method === "DELETE") {
			this.projects.delete(id);
			return new Response(null, { status: 204 });
		}
		if (input.method === "PUT" && isDocument) {
			if (body.baseVersion !== project.version) {
				return problem({
					status: 409,
					code: "version_conflict",
					detail: "stale",
					currentVersion: project.version,
				});
			}
			project.version += 1;
			project.document = body.document;
			return json({ status: 200, body: { version: project.version } });
		}
		return problem({ status: 405, code: "bad_request", detail: "method" });
	};

	/** Simulate a save from another tab or device. */
	saveElsewhere(id: string): void {
		const project = this.projects.get(id);
		if (project) project.version += 1;
	}
}

function json({ status, body }: { status: number; body: unknown }): Response {
	return new Response(JSON.stringify(body), {
		status,
		headers: { "content-type": "application/json" },
	});
}

function problem({
	status,
	code,
	detail,
	currentVersion,
}: {
	status: number;
	code: string;
	detail: string;
	currentVersion?: number;
}): Response {
	return new Response(
		JSON.stringify({
			type: "about:blank",
			title: "Error",
			status,
			code,
			detail,
			currentVersion,
		}),
		{ status, headers: { "content-type": "application/problem+json" } },
	);
}

function summary({
	id,
	version,
	name,
}: {
	id: string;
	version: number;
	name: string;
	document?: unknown;
}): Schemas["ProjectSummary"] {
	return {
		id,
		name,
		version,
		durationTicks: 120_000,
		thumbnail: null,
		createdAt: "2026-12-05T00:00:00Z",
		updatedAt: "2026-12-05T00:00:00Z",
	};
}

function project({
	id,
	name = "Trip",
}: {
	id: string;
	name?: string;
}): TProject {
	return {
		metadata: { id, name, createdAt: new Date(), updatedAt: new Date() },
		scenes: [],
		currentSceneId: "",
		version: 31,
	} as unknown as TProject;
}

/** Identity-ish codec: these tests exercise the store, not serialization. */
const codec: ProjectCodec = {
	serialize: ({ project: p }) =>
		({
			metadata: { id: p.metadata.id, name: p.metadata.name },
			version: p.version,
		}) as unknown as SerializedProject,
	deserialize: async ({ document }) =>
		project({ id: document.metadata.id, name: document.metadata.name }),
	metadataFromSummary: ({ summary: s }) =>
		({
			id: s.id,
			name: s.name,
			duration: s.durationTicks ?? 0,
		}) as unknown as ReturnType<ProjectCodec["metadataFromSummary"]>,
};

const ID = "6f1c2b8e-4d3a-4b7e-9f10-2a3b4c5d6e7f";
let api: FakeHornbillApi;
let store: ReturnType<typeof createServerProjectStore>;

beforeEach(() => {
	api = new FakeHornbillApi();
	store = createServerProjectStore({
		client: createHornbillClient({
			baseUrl: "http://hornbill.test",
			fetch: api.fetch,
		}),
		codec,
	});
});

describe("ServerProjectStore", () => {
	test("creates with the editor's id and first document, then saves on top of it", async () => {
		await store.createProject({ project: project({ id: ID }) });
		expect(api.projects.get(ID)?.version).toBe(1);

		await store.saveProject({ project: project({ id: ID, name: "Renamed" }) });
		await store.saveProject({ project: project({ id: ID, name: "Again" }) });
		expect(api.projects.get(ID)?.version).toBe(3);
		expect(api.requests).toEqual([
			"POST /api/projects",
			"PUT /api/projects/" + ID + "/document",
			"PUT /api/projects/" + ID + "/document",
		]);
	});

	test("loads documents and lists summaries", async () => {
		await store.createProject({ project: project({ id: ID, name: "Trip" }) });
		const loaded = await store.loadProject({ id: ID });
		expect(loaded?.metadata.name).toBe("Trip");

		const list = await store.listProjects();
		expect(list.map((p) => p.id)).toEqual([ID]);
		expect(
			await store.loadProject({ id: "00000000-0000-4000-8000-000000000000" }),
		).toBeNull();
	});

	test("a save after someone else saved raises a conflict with the current version", async () => {
		await store.createProject({ project: project({ id: ID }) });
		api.saveElsewhere(ID);

		const error = await store
			.saveProject({ project: project({ id: ID }) })
			.catch((e: unknown) => e);
		expect(error).toBeInstanceOf(ProjectConflictError);
		expect((error as ProjectConflictError).currentVersion).toBe(2);
	});

	test("overwrite resolves a conflict by saving on the server's current version", async () => {
		await store.createProject({ project: project({ id: ID }) });
		api.saveElsewhere(ID);
		await store.overwriteProject({
			project: project({ id: ID, name: "Mine" }),
		});
		expect(api.projects.get(ID)?.version).toBe(3);
		// Subsequent saves continue from the overwritten version.
		await store.saveProject({ project: project({ id: ID }) });
		expect(api.projects.get(ID)?.version).toBe(4);
	});

	test("network failures and 5xx are 'unavailable', 4xx are 'rejected'", async () => {
		await store.createProject({ project: project({ id: ID }) });

		api.failNext = "network";
		expect(
			await store
				.saveProject({ project: project({ id: ID }) })
				.catch((e: unknown) => e),
		).toBeInstanceOf(ProjectServerUnavailableError);
		api.failNext = 503;
		expect(await store.listProjects().catch((e: unknown) => e)).toBeInstanceOf(
			ProjectServerUnavailableError,
		);

		const duplicate = await store
			.createProject({ project: project({ id: ID }) })
			.catch((e: unknown) => e);
		expect(duplicate).toBeInstanceOf(ProjectRejectedError);
		expect((duplicate as ProjectRejectedError).status).toBe(409);

		// The failed attempts did not desync the version: saving still works.
		await store.saveProject({ project: project({ id: ID }) });
		expect(api.projects.get(ID)?.version).toBe(2);
	});

	test("saving a project that was never loaded is a programming error", async () => {
		await expect(
			store.saveProject({ project: project({ id: ID }) }),
		).rejects.toThrow("must be loaded or created before saving");
	});

	test("delete is idempotent", async () => {
		await store.createProject({ project: project({ id: ID }) });
		await store.deleteProject({ id: ID });
		await store.deleteProject({ id: ID });
		expect(api.projects.size).toBe(0);
	});
});
