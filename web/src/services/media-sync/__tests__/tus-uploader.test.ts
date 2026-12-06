import { describe, expect, test } from "bun:test";
import { absoluteEndpoint } from "../tus-uploader";

describe("absoluteEndpoint", () => {
	const page = "https://hornbill.example.com/editor/6f1c2b8e/";

	test("makes the proxy path absolute against the page's origin", () => {
		const endpoint = absoluteEndpoint({ endpoint: "/hornbill-api/api/uploads", base: page });
		expect(endpoint).toBe("https://hornbill.example.com/hornbill-api/api/uploads");
		// The server's relative Location then lands on the API, not on the page.
		expect(new URL("uploads/01a2", endpoint).toString()).toBe(
			"https://hornbill.example.com/hornbill-api/api/uploads/01a2",
		);
	});

	test("leaves absolute endpoints alone", () => {
		expect(absoluteEndpoint({ endpoint: "http://api.lan:3283/api/uploads", base: page })).toBe(
			"http://api.lan:3283/api/uploads",
		);
	});

	test("without a page (server-side rendering) returns the endpoint unchanged", () => {
		expect(absoluteEndpoint({ endpoint: "/hornbill-api/api/uploads", base: undefined })).toBe(
			"/hornbill-api/api/uploads",
		);
	});
});
