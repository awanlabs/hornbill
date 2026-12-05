import { createHornbillClient } from "@hornbill/sdk";
import { storageService } from "@/services/storage/service";
import { projectCodec } from "./codec";
import { createLocalProjectStore } from "./local-store";
import { createServerProjectStore } from "./server-store";
import type { ProjectStore } from "./types";

export * from "./types";

/**
 * Same-origin path that Next.js rewrites to the Hornbill API (see
 * `next.config.ts`), so the browser never makes cross-origin requests.
 */
export const HORNBILL_API_PROXY_PATH = "/hornbill-api";

/** Projects live on the server when an API URL is configured. */
export function isServerProjectsEnabled(): boolean {
	return Boolean(process.env.NEXT_PUBLIC_HORNBILL_API_URL);
}

let store: ProjectStore | undefined;

export function getProjectStore(): ProjectStore {
	store ??= isServerProjectsEnabled()
		? createServerProjectStore({
				client: createHornbillClient({ baseUrl: HORNBILL_API_PROXY_PATH }),
				codec: projectCodec,
			})
		: createLocalProjectStore({ storage: storageService });
	return store;
}
