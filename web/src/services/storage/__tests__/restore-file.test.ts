import { describe, expect, test } from "bun:test";
import { restoreStoredFile } from "../restore-file";

/** What OPFS hands back: named by the media id, no type. */
function storedFile() {
	return new File([new Uint8Array([1, 2, 3, 4])], "6f1c2b8e-4d3a-4b7e-9f10-2a3b4c5d6e7f");
}

describe("restoreStoredFile", () => {
	test("restores the original name, type and timestamp without changing the bytes", async () => {
		const file = restoreStoredFile({
			stored: storedFile(),
			metadata: { name: "q3.mov", type: "video", mimeType: "video/quicktime", lastModified: 1700000000000 },
		});
		expect(file.name).toBe("q3.mov");
		expect(file.type).toBe("video/quicktime");
		expect(file.lastModified).toBe(1700000000000);
		expect(new Uint8Array(await file.arrayBuffer())).toEqual(new Uint8Array([1, 2, 3, 4]));
	});

	test("media saved before mimeType was recorded gets it from the extension", () => {
		const file = restoreStoredFile({
			stored: storedFile(),
			metadata: { name: "q3.mov", type: "video", lastModified: 0 },
		});
		expect(file.type).toBe("video/quicktime");
	});

	test("never ends up with a type the server rejects", () => {
		const file = restoreStoredFile({
			stored: storedFile(),
			metadata: { name: "clip-without-extension", type: "video", lastModified: 0 },
		});
		expect(file.type.startsWith("video/")).toBe(true);
	});
});
