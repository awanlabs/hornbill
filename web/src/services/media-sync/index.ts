import { createHornbillClient } from "@hornbill/sdk";
import {
	HORNBILL_API_PROXY_PATH,
	isServerProjectsEnabled,
} from "@/services/projects";
import { MediaSync } from "./media-sync";
import { createServerMediaApi } from "./server-media";
import { createTusUploader } from "./tus-uploader";
import type { ServerMediaApi } from "./types";

export * from "./types";
export { MediaSync } from "./media-sync";
export { ensureOriginals, hydrateProjectMedia } from "./hydrate";

let instance: { sync: MediaSync; api: ServerMediaApi } | null | undefined;

/**
 * The media sync service in server mode, `null` in local mode (no server
 * configured). Created once.
 */
export function getServerMedia(): {
	sync: MediaSync;
	api: ServerMediaApi;
} | null {
	if (instance !== undefined) return instance;
	if (!isServerProjectsEnabled()) {
		instance = null;
		return instance;
	}
	const api = createServerMediaApi({
		client: createHornbillClient({ baseUrl: HORNBILL_API_PROXY_PATH }),
		baseUrl: HORNBILL_API_PROXY_PATH,
	});
	const uploader = createTusUploader({
		endpoint: `${HORNBILL_API_PROXY_PATH}/api/uploads`,
	});
	instance = { sync: new MediaSync({ api, uploader }), api };
	return instance;
}
