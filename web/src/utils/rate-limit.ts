import { Ratelimit } from "@upstash/ratelimit";
import { Redis } from "@upstash/redis";
import { webEnv } from "@/env/web";

let limiter: Ratelimit | null | undefined;

/** 100 requests per minute per client, or `null` when Upstash isn't configured. */
function getLimiter(): Ratelimit | null {
	if (limiter !== undefined) return limiter;
	const url = webEnv.UPSTASH_REDIS_REST_URL;
	const token = webEnv.UPSTASH_REDIS_REST_TOKEN;
	limiter =
		url && token
			? new Ratelimit({
					redis: new Redis({ url, token }),
					limiter: Ratelimit.slidingWindow(100, "1 m"),
					analytics: true,
					prefix: "rate-limit",
				})
			: null;
	return limiter;
}

export async function checkRateLimit({ request }: { request: Request }) {
	const active = getLimiter();
	if (!active) return { success: true, limited: false };
	const ip = request.headers.get("x-forwarded-for") ?? "anonymous";
	const { success } = await active.limit(ip);
	return { success, limited: !success };
}
