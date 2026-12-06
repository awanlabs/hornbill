import type { MediaAsset } from "@/media/types";
import type { TProject, TProjectMetadata } from "@/project/types";
import { ProjectRejectedError, type ProjectStore } from "./types";

/**
 * One-off migration of projects made in browser-only mode into the server.
 *
 * In server mode the editor never reads or writes the browser's project list,
 * so whatever is still in it was made before this browser used a server.
 * Importing keeps each project's id, so its media in browser storage (the
 * server mode media cache, same keys) stays attached and uploads in the
 * background.
 */

/** The browser's project list (IndexedDB). */
export interface BrowserProjects {
	listProjects(): Promise<TProjectMetadata[]>;
	loadProject(args: { id: string }): Promise<TProject | null>;
	/** Removes the project entry only; media files are kept. */
	removeProject(args: { id: string }): Promise<void>;
}

export interface BrowserMedia {
	listMedia(args: { projectId: string }): Promise<MediaAsset[]>;
}

export interface MediaUploads {
	track(args: { projectId: string; mediaId: string; file: File }): void;
}

export type ImportStatus = "imported" | "already-on-server" | "failed";

export interface ImportOutcome {
	id: string;
	name: string;
	status: ImportStatus;
	/** Media files queued for background upload. */
	mediaQueued: number;
	error?: string;
}

/** Projects in this browser that the server doesn't have. */
export async function findBrowserOnlyProjects({
	browser,
	server,
}: {
	browser: Pick<BrowserProjects, "listProjects">;
	server: Pick<ProjectStore, "listProjects">;
}): Promise<TProjectMetadata[]> {
	const local = await browser.listProjects();
	if (local.length === 0) return [];
	const onServer = new Set((await server.listProjects()).map((p) => p.id));
	return local.filter((project) => !onServer.has(project.id));
}

function describe({ error }: { error: unknown }): string {
	return error instanceof Error ? error.message : String(error);
}

/**
 * Import the given projects one by one. A project's browser entry is removed
 * only after the server accepted it; anything that fails stays in the browser
 * so the import can be retried. Never throws: each project gets an outcome.
 */
export async function importBrowserProjects({
	projects,
	browser,
	server,
	media,
	uploads,
	onProgress,
}: {
	projects: Array<Pick<TProjectMetadata, "id" | "name">>;
	browser: BrowserProjects;
	server: Pick<ProjectStore, "createProject">;
	media: BrowserMedia;
	uploads: MediaUploads;
	onProgress?: (args: { done: number; total: number; current: ImportOutcome }) => void;
}): Promise<ImportOutcome[]> {
	const outcomes: ImportOutcome[] = [];

	for (const { id, name } of projects) {
		const outcome = await importOne({ id, name, browser, server, media, uploads });
		outcomes.push(outcome);
		onProgress?.({ done: outcomes.length, total: projects.length, current: outcome });
	}

	return outcomes;
}

async function importOne({
	id,
	name,
	browser,
	server,
	media,
	uploads,
}: {
	id: string;
	name: string;
	browser: BrowserProjects;
	server: Pick<ProjectStore, "createProject">;
	media: BrowserMedia;
	uploads: MediaUploads;
}): Promise<ImportOutcome> {
	let project: TProject | null;
	try {
		project = await browser.loadProject({ id });
	} catch (error) {
		return { id, name, status: "failed", mediaQueued: 0, error: describe({ error }) };
	}
	if (!project) {
		return {
			id,
			name,
			status: "failed",
			mediaQueued: 0,
			error: "This project couldn't be read from browser storage",
		};
	}

	try {
		await server.createProject({ project });
	} catch (error) {
		if (error instanceof ProjectRejectedError && error.status === 409) {
			// Same id already on the server: imported before. Leave both alone.
			return { id, name, status: "already-on-server", mediaQueued: 0 };
		}
		return { id, name, status: "failed", mediaQueued: 0, error: describe({ error }) };
	}

	// The document is safe on the server. Media upload is best effort here:
	// whatever doesn't go now is uploaded when the project is next opened.
	let mediaQueued = 0;
	try {
		for (const asset of await media.listMedia({ projectId: id })) {
			if (asset.serverAssetId) continue;
			uploads.track({ projectId: id, mediaId: asset.id, file: asset.file });
			mediaQueued += 1;
		}
	} catch (error) {
		console.warn(`Import: couldn't queue media for project ${id}`, error);
	}

	try {
		await browser.removeProject({ id });
	} catch (error) {
		// Harmless: it's on the server now, so it won't be offered again.
		console.warn(`Import: couldn't remove browser copy of project ${id}`, error);
	}

	return { id, name, status: "imported", mediaQueued };
}
