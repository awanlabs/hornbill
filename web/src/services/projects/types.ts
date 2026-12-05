import type { TProject, TProjectMetadata } from "@/project/types";

/**
 * Where projects are persisted. The UI talks only to this interface;
 * `getProjectStore()` picks the implementation once, from configuration.
 *
 * - `local`: the browser's IndexedDB (no server configured).
 * - `server`: the Hornbill API; the server is the source of truth.
 *
 * Media files are not part of this interface: they stay in the browser
 * until uploads land.
 */
export interface ProjectStore {
	readonly kind: "local" | "server";
	listProjects(): Promise<TProjectMetadata[]>;
	/** `null` when the project does not exist. */
	loadProject(args: { id: string }): Promise<TProject | null>;
	createProject(args: { project: TProject }): Promise<void>;
	/** Throws `ProjectConflictError` if someone else saved first. */
	saveProject(args: { project: TProject }): Promise<void>;
	/** Save even if someone else saved first (resolving a conflict). */
	overwriteProject(args: { project: TProject }): Promise<void>;
	/** Deleting a missing project is not an error. */
	deleteProject(args: { id: string }): Promise<void>;
}

/** Someone else (another tab or device) saved this project first. */
export class ProjectConflictError extends Error {
	readonly projectId: string;
	readonly currentVersion: number | null;

	constructor({
		projectId,
		currentVersion,
	}: {
		projectId: string;
		currentVersion: number | null;
	}) {
		super(
			`Project ${projectId} was saved elsewhere (version ${currentVersion ?? "unknown"})`,
		);
		this.name = "ProjectConflictError";
		this.projectId = projectId;
		this.currentVersion = currentVersion;
	}
}

/**
 * The server could not be reached or failed (network error, 5xx). Changes
 * are kept in memory and retried; this is not the user's fault.
 */
export class ProjectServerUnavailableError extends Error {
	constructor({ message, cause }: { message: string; cause?: unknown }) {
		super(message, { cause });
		this.name = "ProjectServerUnavailableError";
	}
}

/** The server rejected the request (4xx): retrying the same data won't help. */
export class ProjectRejectedError extends Error {
	readonly status: number;
	readonly issues: Array<{ path: string; message: string }>;

	constructor({
		message,
		status,
		issues = [],
	}: {
		message: string;
		status: number;
		issues?: Array<{ path: string; message: string }>;
	}) {
		super(message);
		this.name = "ProjectRejectedError";
		this.status = status;
		this.issues = issues;
	}
}
