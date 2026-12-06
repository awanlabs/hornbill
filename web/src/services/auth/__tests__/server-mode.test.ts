import { describe, expect, test } from "bun:test";
import { serverModeFromEnv } from "@/services/hornbill-api";

describe("serverModeFromEnv", () => {
	test("server mode unless browser-only is switched on", () => {
		expect(serverModeFromEnv({ browserOnly: undefined })).toBe(true);
		expect(serverModeFromEnv({ browserOnly: "" })).toBe(true);
		expect(serverModeFromEnv({ browserOnly: "false" })).toBe(true);
		expect(serverModeFromEnv({ browserOnly: "true" })).toBe(false);
		expect(serverModeFromEnv({ browserOnly: "1" })).toBe(false);
	});
});
