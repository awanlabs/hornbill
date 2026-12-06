/**
 * The render page's parameters, from the URL fragment the render worker
 * builds: `#worker=…&secret=…&token=…`. Fragments never reach the web server,
 * so the secret and token stay out of its logs.
 */
export interface RenderParams {
	/** The render worker's local bridge, e.g. `http://127.0.0.1:41234`. */
	worker: string;
	/** Sent to the bridge as `x-bridge-secret`. */
	secret: string;
	/** Read-only API credential, sent as `x-render-token`. */
	token: string;
}

export function parseRenderParams({ hash }: { hash: string }): RenderParams | null {
	const params = new URLSearchParams(hash.replace(/^#/, ""));
	const worker = params.get("worker");
	const secret = params.get("secret");
	const token = params.get("token");
	if (!worker || !secret || !token) return null;
	// The bridge only ever runs on the worker's loopback interface.
	let url: URL;
	try {
		url = new URL(worker);
	} catch {
		return null;
	}
	if (url.protocol !== "http:" || !["127.0.0.1", "localhost", "[::1]"].includes(url.hostname)) {
		return null;
	}
	return { worker: url.origin, secret, token };
}

/** Frames in an export: whole frames that fit in the timeline (as the browser exporter). */
export function frameCount({
	durationTicks,
	ticksPerSecond,
	fpsNumerator,
	fpsDenominator,
}: {
	durationTicks: number;
	ticksPerSecond: number;
	fpsNumerator: number;
	fpsDenominator: number;
}): { count: number; ticksPerFrame: number } {
	const ticksPerFrame = Math.round((ticksPerSecond * fpsDenominator) / fpsNumerator);
	if (ticksPerFrame <= 0) return { count: 0, ticksPerFrame: 1 };
	return { count: Math.floor(durationTicks / ticksPerFrame), ticksPerFrame };
}
