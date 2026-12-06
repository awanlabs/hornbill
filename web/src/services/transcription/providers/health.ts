import type { HornbillClient, Schemas } from "@hornbill/sdk";

/** The server's health, or null when it can't be reached (treated as unavailable). */
export async function fetchServerHealth({
	client,
}: {
	client: HornbillClient;
}): Promise<Schemas["HealthResponse"] | null> {
	try {
		const { data } = await client.GET("/api/health");
		return data ?? null;
	} catch {
		return null;
	}
}
