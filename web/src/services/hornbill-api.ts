import { createHornbillClient, type HornbillClient } from "@hornbill/sdk";

/**
 * Same-origin path proxied to the Hornbill API by the route handler in
 * `src/app/hornbill-api`, so the browser never makes cross-origin requests
 * and the session cookie is sent automatically.
 */
export const HORNBILL_API_PROXY_PATH = "/hornbill-api";

/** Fired on `window` when the API answers 401 outside the auth endpoints. */
export const UNAUTHORIZED_EVENT = "hornbill:unauthorized";

/**
 * Projects, media and accounts live on the server. Inlined at build time:
 * published images set `NEXT_PUBLIC_HORNBILL_SERVER_MODE=true` (the API
 * address itself is runtime config, `HORNBILL_API_URL`); for `bun dev:web`
 * setting `NEXT_PUBLIC_HORNBILL_API_URL` is enough.
 */
export function isServerEnabled(): boolean {
	return (
		process.env.NEXT_PUBLIC_HORNBILL_SERVER_MODE === "true" ||
		Boolean(process.env.NEXT_PUBLIC_HORNBILL_API_URL)
	);
}

/** Whether a 401 from this URL means "your session ended". */
export function isSessionLossResponse({
	url,
	status,
}: {
	url: string;
	status: number;
}): boolean {
	if (status !== 401) return false;
	// The auth endpoints answer 401 for wrong passwords; that's not a lost session.
	return !new URL(url, "http://localhost").pathname.includes("/api/auth/");
}

let client: HornbillClient | undefined;

/** The shared API client. Reports lost sessions via {@link UNAUTHORIZED_EVENT}. */
export function getHornbillClient(): HornbillClient {
	if (client) return client;
	client = createHornbillClient({ baseUrl: HORNBILL_API_PROXY_PATH });
	client.use({
		onResponse({ request, response }) {
			if (
				typeof window !== "undefined" &&
				isSessionLossResponse({ url: request.url, status: response.status })
			) {
				window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
			}
			return undefined;
		},
	});
	return client;
}
