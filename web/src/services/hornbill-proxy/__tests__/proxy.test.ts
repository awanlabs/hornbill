import { describe, expect, test } from "bun:test";
import {
	apiBaseUrl,
	forwardRequestHeaders,
	forwardResponseHeaders,
	upstreamUrl,
} from "..";

describe("apiBaseUrl", () => {
	test("prefers the runtime variable and trims trailing slashes", () => {
		expect(
			apiBaseUrl({
				env: {
					HORNBILL_API_URL: "http://hornbill-server:3283/",
					NEXT_PUBLIC_HORNBILL_API_URL: "http://localhost:3283",
				},
			}),
		).toBe("http://hornbill-server:3283");
		expect(apiBaseUrl({ env: { NEXT_PUBLIC_HORNBILL_API_URL: "http://localhost:3283" } })).toBe(
			"http://localhost:3283",
		);
		expect(apiBaseUrl({ env: {} })).toBe("http://localhost:3283");
	});
});

describe("upstreamUrl", () => {
	const base = "http://api:3283";

	test("strips the prefix and keeps the query", () => {
		expect(upstreamUrl({ base, pathname: "/hornbill-api/api/projects", search: "?a=1" })).toBe(
			"http://api:3283/api/projects?a=1",
		);
		expect(upstreamUrl({ base, pathname: "/hornbill-api", search: "" })).toBe("http://api:3283/");
	});

	test("refuses paths outside the prefix and dot segments", () => {
		expect(upstreamUrl({ base, pathname: "/hornbill-apix/api", search: "" })).toBeNull();
		expect(upstreamUrl({ base, pathname: "/other", search: "" })).toBeNull();
		expect(upstreamUrl({ base, pathname: "/hornbill-api/api/../internal", search: "" })).toBeNull();
	});
});

describe("headers", () => {
	test("request: drops hop-by-hop and host, keeps cookies and origin, adds forwarded", () => {
		const incoming = new Headers({
			host: "hornbill.example.com",
			connection: "keep-alive",
			"content-length": "5",
			cookie: "hornbill_session=abc",
			origin: "https://hornbill.example.com",
			range: "bytes=0-99",
			"upload-offset": "0",
		});
		const out = forwardRequestHeaders({ incoming, host: "hornbill.example.com", proto: "https" });
		expect(out.get("host")).toBeNull();
		expect(out.get("connection")).toBeNull();
		expect(out.get("content-length")).toBeNull();
		expect(out.get("cookie")).toBe("hornbill_session=abc");
		expect(out.get("origin")).toBe("https://hornbill.example.com");
		expect(out.get("range")).toBe("bytes=0-99");
		expect(out.get("upload-offset")).toBe("0");
		expect(out.get("x-forwarded-host")).toBe("hornbill.example.com");
		expect(out.get("x-forwarded-proto")).toBe("https");
	});

	test("response: keeps the length of bodies that weren't re-encoded", () => {
		const out = forwardResponseHeaders({ upstream: new Headers({ "content-length": "100" }) });
		expect(out.get("content-length")).toBe("100");
	});

	test("response: keeps every Set-Cookie separately, drops encoding and length of decoded bodies", () => {
		const upstream = new Headers();
		upstream.append("set-cookie", "a=1; Path=/");
		upstream.append("set-cookie", "b=2; Path=/");
		upstream.set("content-encoding", "gzip");
		upstream.set("content-length", "10");
		upstream.set("content-range", "bytes 0-99/1000");
		upstream.set("location", "/hornbill-api/api/uploads/1");
		const out = forwardResponseHeaders({ upstream });
		expect(out.getSetCookie()).toEqual(["a=1; Path=/", "b=2; Path=/"]);
		expect(out.get("content-encoding")).toBeNull();
		expect(out.get("content-length")).toBeNull();
		expect(out.get("content-range")).toBe("bytes 0-99/1000");
		expect(out.get("location")).toBe("/hornbill-api/api/uploads/1");
	});
});
