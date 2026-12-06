import { describe, expect, test } from "bun:test";
import { BridgeError, createBridgeClient } from "../bridge-client";
import { frameCount, parseRenderParams } from "../params";
import { encodeWav } from "@/media/wav";

describe("parseRenderParams", () => {
	test("reads the worker, secret and token from the fragment", () => {
		const params = parseRenderParams({
			hash: "#worker=http%3A%2F%2F127.0.0.1%3A4100&secret=s%2F%2B&token=hbr_x",
		});
		expect(params).toEqual({ worker: "http://127.0.0.1:4100", secret: "s/+", token: "hbr_x" });
	});

	test("refuses missing values and bridges that aren't on loopback", () => {
		expect(parseRenderParams({ hash: "" })).toBeNull();
		expect(parseRenderParams({ hash: "#worker=http%3A%2F%2F127.0.0.1%3A1&secret=s" })).toBeNull();
		expect(
			parseRenderParams({ hash: "#worker=http%3A%2F%2Fevil.example%3A80&secret=s&token=t" }),
		).toBeNull();
		expect(
			parseRenderParams({ hash: "#worker=https%3A%2F%2F127.0.0.1%3A1&secret=s&token=t" }),
		).toBeNull();
	});
});

describe("frameCount", () => {
	test("whole frames that fit, like the browser exporter", () => {
		// 120000 ticks per second, 2.5 s at 30 fps = 75 frames.
		expect(frameCount({ durationTicks: 300_000, ticksPerSecond: 120_000, fpsNumerator: 30, fpsDenominator: 1 })).toEqual({
			count: 75,
			ticksPerFrame: 4000,
		});
		// 29.97: 4004 ticks per frame; 10 s → 299 frames.
		expect(
			frameCount({ durationTicks: 1_200_000, ticksPerSecond: 120_000, fpsNumerator: 30000, fpsDenominator: 1001 }).count,
		).toBe(299);
		expect(frameCount({ durationTicks: 0, ticksPerSecond: 120_000, fpsNumerator: 30, fpsDenominator: 1 }).count).toBe(0);
	});
});

describe("encodeWav", () => {
	test("16-bit interleaved PCM with a valid header", () => {
		const left = new Float32Array([0, 1, -1]);
		const right = new Float32Array([0.5, -0.5, 2]);
		const wav = encodeWav({
			audio: { numberOfChannels: 2, sampleRate: 48_000, length: 3, getChannelData: (c) => (c === 0 ? left : right) },
		});
		const view = new DataView(wav);
		const text = (offset: number) => String.fromCharCode(...new Uint8Array(wav, offset, 4));
		expect(text(0)).toBe("RIFF");
		expect(text(8)).toBe("WAVE");
		expect(view.getUint16(22, true)).toBe(2);
		expect(view.getUint32(24, true)).toBe(48_000);
		expect(view.getUint32(40, true)).toBe(3 * 2 * 2);
		expect(wav.byteLength).toBe(44 + 12);
		// Interleaved L R L R …, clipped to [-1, 1].
		expect([0, 1, 2, 3, 4, 5].map((i) => view.getInt16(44 + i * 2, true))).toEqual([
			0, 16383, 32767, -16384, -32768, 32767,
		]);
	});
});

describe("createBridgeClient", () => {
	test("sends the secret and the right bodies", async () => {
		const calls: Array<{ url: string; method?: string; secret?: string; type?: string; size?: number }> = [];
		const fetchImpl = async ({ url, init }: { url: string; init: RequestInit }) => {
			const headers = new Headers(init.headers);
			const body = init.body;
			calls.push({
				url,
				method: init.method,
				secret: headers.get("x-bridge-secret") ?? undefined,
				type: headers.get("content-type") ?? undefined,
				size: body instanceof Uint8ClampedArray ? body.byteLength : undefined,
			});
			if (url.endsWith("/job")) {
				return Response.json({ exportId: "e", projectId: "p", document: {}, preset: { width: 2, height: 2 } });
			}
			return new Response(null, { status: 204 });
		};
		const bridge = createBridgeClient({ params: { worker: "http://127.0.0.1:9", secret: "s3" }, fetchImpl });
		const job = await bridge.job();
		expect(job.projectId).toBe("p");
		await bridge.start({ frameCount: 2 });
		await bridge.frame({ rgba: new Uint8ClampedArray(16) });
		await bridge.done();
		expect(calls.map((c) => `${c.method} ${c.url.replace("http://127.0.0.1:9", "")}`)).toEqual([
			"GET /job",
			"POST /start",
			"POST /frame",
			"POST /done",
		]);
		expect(calls.every((c) => c.secret === "s3")).toBe(true);
		expect(calls[2]).toMatchObject({ type: "application/octet-stream", size: 16 });
	});

	test("a stopped worker (410) surfaces as a BridgeError", async () => {
		const bridge = createBridgeClient({
			params: { worker: "http://127.0.0.1:9", secret: "s" },
			fetchImpl: async () => new Response(null, { status: 410 }),
		});
		const error = await bridge.frame({ rgba: new Uint8ClampedArray(4) }).catch((caught: unknown) => caught);
		expect(error).toBeInstanceOf(BridgeError);
		if (error instanceof BridgeError) expect(error.status).toBe(410);
	});
});
