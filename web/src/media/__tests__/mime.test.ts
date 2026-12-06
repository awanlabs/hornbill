import { describe, expect, test } from "bun:test";
import { guessMimeType, resolveMimeType } from "../mime";

describe("guessMimeType", () => {
	test("known media extensions, any case", () => {
		expect(guessMimeType({ name: "q3.mov" })).toBe("video/quicktime");
		expect(guessMimeType({ name: "Holiday.MP4" })).toBe("video/mp4");
		expect(guessMimeType({ name: "IMG_0001.HEIC" })).toBe("image/heic");
		expect(guessMimeType({ name: "voice.m4a" })).toBe("audio/mp4");
		expect(guessMimeType({ name: "logo.svg" })).toBe("image/svg+xml");
	});

	test("unknown or missing extension", () => {
		expect(guessMimeType({ name: "6f1c2b8e-4d3a-4b7e" })).toBeUndefined();
		expect(guessMimeType({ name: "notes.txt" })).toBeUndefined();
		expect(guessMimeType({ name: "trailing." })).toBeUndefined();
	});
});

describe("resolveMimeType", () => {
	test("recorded type wins, then extension, then the media kind", () => {
		expect(resolveMimeType({ mimeType: "video/webm", name: "a.mp4", mediaType: "video" })).toBe("video/webm");
		expect(resolveMimeType({ mimeType: undefined, name: "a.mov", mediaType: "video" })).toBe("video/quicktime");
		expect(resolveMimeType({ mimeType: "", name: "clip", mediaType: "video" })).toBe("video/mp4");
		expect(resolveMimeType({ mimeType: undefined, name: "song", mediaType: "audio" })).toBe("audio/mpeg");
	});
});
