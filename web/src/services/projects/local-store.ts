import type { StorageService } from "@/services/storage/service";
import type { ProjectStore } from "./types";

/** Projects in the browser's IndexedDB: the behaviour without a server. */
export function createLocalProjectStore({
	storage,
}: {
	storage: Pick<
		StorageService,
		"loadAllProjectsMetadata" | "loadProject" | "saveProject" | "deleteProject"
	>;
}): ProjectStore {
	return {
		kind: "local",
		listProjects: () => storage.loadAllProjectsMetadata(),
		loadProject: async ({ id }) =>
			(await storage.loadProject({ id }))?.project ?? null,
		createProject: ({ project }) => storage.saveProject({ project }),
		saveProject: ({ project }) => storage.saveProject({ project }),
		overwriteProject: ({ project }) => storage.saveProject({ project }),
		deleteProject: ({ id }) => storage.deleteProject({ id }),
	};
}
