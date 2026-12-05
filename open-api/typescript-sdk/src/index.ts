/**
 * Typed client for the Hornbill API.
 *
 * `schema.d.ts` is generated from `open-api/hornbill-openapi.json`
 * (run `open-api/bin/generate.sh`); never edit it by hand.
 */
import createClient, { type ClientOptions } from "openapi-fetch";
import type { components, operations, paths } from "./schema";

export type { components, operations, paths };

/** All API schemas, e.g. `Schemas["ProjectDocument"]`. */
export type Schemas = components["schemas"];

export type HornbillClient = ReturnType<typeof createClient<paths>>;

export function createHornbillClient({
	baseUrl,
	...options
}: { baseUrl: string } & Omit<ClientOptions, "baseUrl">): HornbillClient {
	return createClient<paths>({ baseUrl, ...options });
}
