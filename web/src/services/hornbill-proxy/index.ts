/**
 * Same-origin proxy from the web app to the Hornbill API. Runs in the
 * Next.js server at request time, so one image can point at any API
 * (`HORNBILL_API_URL`), unlike a `next.config` rewrite, which is fixed at
 * build time.
 */

/** Prefix the browser uses; stripped before forwarding. */
export const PROXY_PREFIX = "/hornbill-api";

/** Per-connection headers that must not be forwarded (RFC 9110 §7.6.1). */
const HOP_BY_HOP = new Set([
	"connection",
	"keep-alive",
	"proxy-authenticate",
	"proxy-authorization",
	"proxy-connection",
	"te",
	"trailer",
	"transfer-encoding",
	"upgrade",
]);

/** Not forwarded upstream: fetch sets them for the new connection. */
const DROP_REQUEST = new Set([...HOP_BY_HOP, "host", "content-length", "expect"]);

/** `set-cookie` is copied separately so that several cookies stay separate headers. */
const DROP_RESPONSE = new Set([...HOP_BY_HOP, "set-cookie"]);

/** Where the API runs when nothing is configured: `cargo run -p hornbill-server`. */
export const DEFAULT_API_URL = "http://localhost:3283";

/** The API base URL, from runtime env (`HORNBILL_API_URL`), else the local default. */
export function apiBaseUrl({
	env,
}: {
	env: Record<string, string | undefined>;
}): string {
	const base = env.HORNBILL_API_URL || env.NEXT_PUBLIC_HORNBILL_API_URL || DEFAULT_API_URL;
	return base.replace(/\/+$/, "");
}

/** `/hornbill-api/api/x?y` → `{base}/api/x?y`. `null` for paths outside the prefix. */
export function upstreamUrl({
	base,
	pathname,
	search,
}: {
	base: string;
	pathname: string;
	search: string;
}): string | null {
	if (pathname !== PROXY_PREFIX && !pathname.startsWith(`${PROXY_PREFIX}/`)) {
		return null;
	}
	const rest = pathname.slice(PROXY_PREFIX.length) || "/";
	// Refuse dot segments, so the proxy can't be walked out of the API's paths.
	if (rest.split("/").some((segment) => segment === ".." || segment === ".")) {
		return null;
	}
	return `${base}${rest}${search}`;
}

/** Headers to send upstream: the browser's, minus hop-by-hop, plus X-Forwarded-*. */
export function forwardRequestHeaders({
	incoming,
	host,
	proto,
}: {
	incoming: Headers;
	host: string | null;
	proto: string;
}): Headers {
	const headers = new Headers();
	incoming.forEach((value, name) => {
		if (!DROP_REQUEST.has(name.toLowerCase())) headers.set(name, value);
	});
	if (host) headers.set("x-forwarded-host", host);
	headers.set("x-forwarded-proto", proto);
	return headers;
}

/**
 * Headers to send back to the browser, keeping every `Set-Cookie`. If the
 * body was compressed, fetch has already decoded it, so the encoding and
 * length no longer apply; otherwise the length is kept (download progress).
 */
export function forwardResponseHeaders({ upstream }: { upstream: Headers }): Headers {
	const decoded = upstream.has("content-encoding");
	const headers = new Headers();
	upstream.forEach((value, name) => {
		const lower = name.toLowerCase();
		if (DROP_RESPONSE.has(lower)) return;
		if (decoded && (lower === "content-encoding" || lower === "content-length")) return;
		headers.set(name, value);
	});
	for (const cookie of upstream.getSetCookie()) {
		headers.append("set-cookie", cookie);
	}
	return headers;
}

/** problem+json for when the API can't be reached (a 5xx: clients may fall back). */
export function badGateway({ detail }: { detail: string }): Response {
	return new Response(
		JSON.stringify({
			type: "about:blank",
			title: "Bad Gateway",
			status: 502,
			code: "bad_gateway",
			detail,
		}),
		{ status: 502, headers: { "content-type": "application/problem+json" } },
	);
}
