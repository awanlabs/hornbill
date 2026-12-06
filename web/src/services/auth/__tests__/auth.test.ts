import { describe, expect, test } from "bun:test";
import { createHornbillClient } from "@hornbill/sdk";
import { isSessionLossResponse } from "@/services/hornbill-api";
import { createAuthApi, errorMessage, HornbillApiError, safeNextPath } from "../auth-api";
import { gateRedirect } from "../components/auth-gate";
import { initials } from "../components/account-menu";

function problem({ status, detail }: { status: number; detail: string }): Response {
	return new Response(
		JSON.stringify({ type: "about:blank", title: "x", status, code: "x", detail }),
		{ status, headers: { "content-type": "application/problem+json" } },
	);
}

function apiWith({ respond }: { respond: (request: Request) => Response }) {
	const requests: string[] = [];
	const client = createHornbillClient({
		baseUrl: "http://hornbill.test",
		fetch: async (request: Request) => {
			requests.push(`${request.method} ${new URL(request.url).pathname}`);
			return respond(request);
		},
	});
	return { api: createAuthApi({ client }), requests };
}

describe("safeNextPath", () => {
	test("keeps same-site paths", () => {
		expect(safeNextPath({ next: "/editor/abc?x=1" })).toBe("/editor/abc?x=1");
	});

	test("refuses anything that could leave the site or loop", () => {
		for (const next of [null, "", "https://evil.com", "//evil.com", "/\\evil.com", "/login", "/setup"]) {
			expect(safeNextPath({ next })).toBe("/projects");
		}
	});
});

describe("gateRedirect", () => {
	test("setup first, then sign in, then through", () => {
		expect(gateRedirect({ setupRequired: true, signedIn: false, pathname: "/projects" })).toBe("/setup");
		expect(gateRedirect({ setupRequired: false, signedIn: false, pathname: "/editor/a b" })).toBe(
			"/login?next=%2Feditor%2Fa%20b",
		);
		expect(gateRedirect({ setupRequired: false, signedIn: true, pathname: "/projects" })).toBeNull();
	});
});

describe("isSessionLossResponse", () => {
	test("401 outside the auth endpoints means the session ended", () => {
		expect(isSessionLossResponse({ url: "/hornbill-api/api/projects", status: 401 })).toBe(true);
		expect(isSessionLossResponse({ url: "http://x/hornbill-api/api/auth/login", status: 401 })).toBe(false);
		expect(isSessionLossResponse({ url: "/hornbill-api/api/projects", status: 403 })).toBe(false);
	});
});

describe("initials", () => {
	test("first and last word", () => {
		expect(initials({ name: "ada lovelace byron" })).toBe("AB");
		expect(initials({ name: "Mum" })).toBe("M");
		expect(initials({ name: "  " })).toBe("?");
	});
});

describe("createAuthApi", () => {
	test("surfaces the server's problem detail", async () => {
		const { api } = apiWith({
			respond: () => problem({ status: 401, detail: "invalid email or password" }),
		});
		const error = await api.login({ email: "a@b.lan", password: "nope" }).catch((caught: unknown) => caught);
		expect(error).toBeInstanceOf(HornbillApiError);
		expect(errorMessage({ error })).toBe("invalid email or password");
		if (error instanceof HornbillApiError) expect(error.status).toBe(401);
	});

	test("void calls succeed on 204 and hit the right routes", async () => {
		const { api, requests } = apiWith({ respond: () => new Response(null, { status: 204 }) });
		await api.logout();
		await api.deleteApiKey({ id: "k1" });
		await api.deleteUser({ id: "u1" });
		expect(requests).toEqual([
			"POST /api/auth/logout",
			"DELETE /api/api-keys/k1",
			"DELETE /api/admin/users/u1",
		]);
	});
});
