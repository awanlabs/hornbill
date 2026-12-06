import {
	getHornbillClient,
	HORNBILL_API_PROXY_PATH,
	isServerEnabled,
} from "@/services/hornbill-api";
import { storageService } from "@/services/storage/service";
import { projectCodec } from "./codec";
import { createLocalProjectStore } from "./local-store";
import { createServerProjectStore } from "./server-store";
import type { ProjectStore } from "./types";

export * from "./types";

export { HORNBILL_API_PROXY_PATH };

/** Projects live on the server when an API URL is configured. */
export function isServerProjectsEnabled(): boolean {
	return isServerEnabled();
}

let store: ProjectStore | undefined;

export function getProjectStore(): ProjectStore {
	store ??= isServerProjectsEnabled()
		? createServerProjectStore({
				client: getHornbillClient(),
				codec: projectCodec,
			})
		: createLocalProjectStore({ storage: storageService });
	return store;
}
