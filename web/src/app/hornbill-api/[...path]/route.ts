import type { NextRequest } from "next/server";
import {
	apiBaseUrl,
	badGateway,
	forwardRequestHeaders,
	forwardResponseHeaders,
	upstreamUrl,
} from "@/services/hornbill-proxy";

// Read HORNBILL_API_URL on every request, never at build time.
export const dynamic = "force-dynamic";
export const runtime = "nodejs";

type StreamingInit = RequestInit & { duplex?: "half" };

async function proxy(request: NextRequest): Promise<Response> {
	const base = apiBaseUrl({ env: process.env });
	const target = base
		? upstreamUrl({
				base,
				pathname: request.nextUrl.pathname,
				search: request.nextUrl.search,
			})
		: null;
	if (!target) return new Response("Not found", { status: 404 });

	const hasBody = request.method !== "GET" && request.method !== "HEAD";
	const init: StreamingInit = {
		method: request.method,
		headers: forwardRequestHeaders({
			incoming: request.headers,
			host: request.headers.get("host"),
			proto: request.nextUrl.protocol.replace(":", ""),
		}),
		// Stream uploads (tus chunks) instead of buffering them.
		body: hasBody ? request.body : undefined,
		duplex: hasBody ? "half" : undefined,
		redirect: "manual",
		signal: request.signal,
		cache: "no-store",
	};

	let upstream: Response;
	try {
		upstream = await fetch(target, init);
	} catch (error) {
		if (request.signal.aborted) return new Response(null, { status: 499 });
		console.error("Hornbill API proxy failed", error);
		return badGateway({ detail: "The Hornbill API is unreachable" });
	}

	return new Response(request.method === "HEAD" ? null : upstream.body, {
		status: upstream.status,
		statusText: upstream.statusText,
		headers: forwardResponseHeaders({ upstream: upstream.headers }),
	});
}

export const GET = proxy;
export const HEAD = proxy;
export const POST = proxy;
export const PUT = proxy;
export const PATCH = proxy;
export const DELETE = proxy;
export const OPTIONS = proxy;
