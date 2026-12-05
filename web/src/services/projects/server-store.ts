import type { HornbillClient, Schemas } from "@hornbill/sdk";
import type { TProject, TProjectMetadata } from "@/project/types";
import type { SerializedProject } from "@/services/storage/types";
import {
	ProjectConflictError,
	ProjectRejectedError,
	ProjectServerUnavailableError,
	type ProjectStore,
} from "./types";

/**
 * Converts between editor projects and API documents. Injected so this module
 * stays free of WASM imports (and unit-testable under bun).
 */
export interface ProjectCodec {
	serialize(args: { project: TProject }): SerializedProject;
	/** Upgrades documents saved by older editor versions, then converts. */
	deserialize(args: {
		document: Schemas["ProjectDocument"];
	}): Promise<TProject | null>;
	metadataFromSummary(args: {
		summary: Schemas["ProjectSummary"];
	}): TProjectMetadata;
}

type Problem = Partial<Schemas["Problem"]>;

/**
 * Projects stored on the Hornbill server.
 *
 * Saves use optimistic locking: each save sends the version it was based on.
 * The store remembers the last version it loaded or saved per project; if the
 * server has moved on (another tab or device saved), `saveProject` throws
 * `ProjectConflictError` and the caller decides (reload or overwrite).
 */
export function createServerProjectStore({
	client,
	codec,
}: {
	client: HornbillClient;
	codec: ProjectCodec;
}): ProjectStore {
	const versions = new Map<string, number>();

	async function request<T>({
		label,
		send,
	}: {
		label: string;
		send: () => Promise<T>;
	}): Promise<T> {
		try {
			return await send();
		} catch (cause) {
			throw new ProjectServerUnavailableError({
				message: `${label}: could not reach the Hornbill server`,
				cause,
			});
		}
	}

	function failure({
		label,
		response,
		error,
	}: {
		label: string;
		response: Response;
		error: unknown;
	}): Error {
		if (response.status >= 500) {
			return new ProjectServerUnavailableError({
				message: `${label}: server error (${response.status})`,
			});
		}
		const problem = (error ?? {}) as Problem;
		return new ProjectRejectedError({
			message: problem.detail ?? `${label} failed (${response.status})`,
			status: response.status,
			issues: problem.issues ?? [],
		});
	}

	async function fetchProject({ id }: { id: string }) {
		const { data, error, response } = await request({
			label: "Load project",
			send: () =>
				client.GET("/api/projects/{id}", { params: { path: { id } } }),
		});
		if (response.status === 404) return null;
		if (!data) throw failure({ label: "Load project", response, error });
		return data;
	}

	async function save({
		project,
		baseVersion,
	}: {
		project: TProject;
		baseVersion: number;
	}): Promise<void> {
		const id = project.metadata.id;
		const { data, error, response } = await request({
			label: "Save project",
			send: () =>
				client.PUT("/api/projects/{id}/document", {
					params: { path: { id } },
					body: { baseVersion, document: codec.serialize({ project }) },
				}),
		});
		if (data) {
			versions.set(id, data.version);
			return;
		}
		const problem = (error ?? {}) as Problem;
		if (response.status === 409 && problem.code === "version_conflict") {
			throw new ProjectConflictError({
				projectId: id,
				currentVersion: problem.currentVersion ?? null,
			});
		}
		throw failure({ label: "Save project", response, error });
	}

	return {
		kind: "server",

		async listProjects() {
			const { data, error, response } = await request({
				label: "List projects",
				send: () => client.GET("/api/projects"),
			});
			if (!data) throw failure({ label: "List projects", response, error });
			return data.map((summary) => codec.metadataFromSummary({ summary }));
		},

		async loadProject({ id }) {
			const detail = await fetchProject({ id });
			// A project without a document (created by another client but never
			// saved) has nothing to open.
			if (!detail?.document) return null;
			versions.set(id, detail.project.version);
			return codec.deserialize({ document: detail.document });
		},

		async createProject({ project }) {
			const id = project.metadata.id;
			const { data, error, response } = await request({
				label: "Create project",
				send: () =>
					client.POST("/api/projects", {
						body: {
							id,
							name: project.metadata.name,
							document: codec.serialize({ project }),
						},
					}),
			});
			if (!data) throw failure({ label: "Create project", response, error });
			versions.set(id, data.version);
		},

		async saveProject({ project }) {
			const baseVersion = versions.get(project.metadata.id);
			if (baseVersion === undefined) {
				throw new Error(
					`Project ${project.metadata.id} must be loaded or created before saving`,
				);
			}
			await save({ project, baseVersion });
		},

		async overwriteProject({ project }) {
			const current = await fetchProject({ id: project.metadata.id });
			if (!current) {
				throw new ProjectRejectedError({
					message: "Project no longer exists on the server",
					status: 404,
				});
			}
			await save({ project, baseVersion: current.project.version });
		},

		async deleteProject({ id }) {
			const { error, response } = await request({
				label: "Delete project",
				send: () =>
					client.DELETE("/api/projects/{id}", { params: { path: { id } } }),
			});
			versions.delete(id);
			if (response.ok || response.status === 404) return;
			throw failure({ label: "Delete project", response, error });
		},
	};
}
