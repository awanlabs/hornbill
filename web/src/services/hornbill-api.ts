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
 * Whether projects, media and accounts live on a Hornbill server: yes unless
 * the build opts into browser-only mode. The server's address is runtime
 * config for the proxy (`HORNBILL_API_URL`), not part of the build.
 */
export function serverModeFromEnv({
	browserOnly,
}: {
	browserOnly: string | undefined;
}): boolean {
	return browserOnly !== "true" && browserOnly !== "1";
}

/** Server mode (the default), or browser-only when `NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true`. */
export function isServerEnabled(): boolean {
	// A literal process.env access, so Next.js inlines it at build time.
	return serverModeFromEnv({
		browserOnly: process.env.NEXT_PUBLIC_HORNBILL_BROWSER_ONLY,
	});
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

function reportSessionLoss({ url, status }: { url: string; status: number }): void {
	if (typeof window !== "undefined" && isSessionLossResponse({ url, status })) {
		window.dispatchEvent(new Event(UNAUTHORIZED_EVENT));
	}
}

/**
 * `fetch` for API calls the typed client can't make (raw request bodies such
 * as audio uploads). Reports lost sessions like the client does.
 */
export async function hornbillFetch({
	url,
	init,
}: {
	url: string;
	init: RequestInit;
}): Promise<Response> {
	const response = await fetch(url, init);
	reportSessionLoss({ url, status: response.status });
	return response;
}

let client: HornbillClient | undefined;

/** The shared API client. Reports lost sessions via {@link UNAUTHORIZED_EVENT}. */
export function getHornbillClient(): HornbillClient {
	if (client) return client;
	client = createHornbillClient({ baseUrl: HORNBILL_API_PROXY_PATH });
	client.use({
		onResponse({ request, response }) {
			reportSessionLoss({ url: request.url, status: response.status });
			return undefined;
		},
	});
	return client;
}
