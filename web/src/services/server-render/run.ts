/**
 * Server export, page side: what the chrome render engine runs inside
 * headless Chromium. It reuses the browser exporter's pieces (scene builder,
 * WASM compositor, audio mix), but sends raw RGBA frames and a WAV to the
 * render worker instead of encoding in the browser. The worker encodes with
 * NVENC/x264.
 */
import { createHornbillClient } from "@hornbill/sdk";
import { registerDefaultEffects } from "@/effects/definitions";
import { loadFonts } from "@/fonts/google-fonts";
import { registerDefaultGraphics } from "@/graphics/definitions";
import { registerDefaultMasks } from "@/masks/builtin/definitions";
import { createTimelineAudioBuffer } from "@/media/audio";
import type { MediaAsset } from "@/media/types";
import type { TProject } from "@/project/types";
import { HORNBILL_API_PROXY_PATH } from "@/services/hornbill-api";
import { toMediaAsset } from "@/services/media-sync/hydrate";
import { createServerMediaApi } from "@/services/media-sync/server-media";
import type { ServerMediaApi } from "@/services/media-sync/types";
import { projectCodec } from "@/services/projects/codec";
import { CanvasRenderer } from "@/services/renderer/canvas-renderer";
import { initializeGpuRenderer } from "@/services/renderer/gpu-renderer";
import { buildScene } from "@/services/renderer/scene-builder";
import { registerDefaultStickerProviders } from "@/stickers/providers";
import { calculateTotalDuration } from "@/timeline";
import { getElementFontFamilies } from "@/timeline/element-utils";
import { TICKS_PER_SECOND } from "@/wasm";
import { createBridgeClient, type BridgeClient, type RenderJob } from "./bridge-client";
import { frameCount, type RenderParams } from "./params";
import { encodeWav } from "@/media/wav";

export type RenderStatus =
	| { phase: "loading" }
	| { phase: "rendering"; frame: number; total: number }
	| { phase: "done"; frames: number }
	| { phase: "failed"; message: string };

const RENDER_TOKEN_HEADER = "x-render-token";

function mediaApi({ token }: { token: string }): ServerMediaApi {
	return createServerMediaApi({
		client: createHornbillClient({
			baseUrl: HORNBILL_API_PROXY_PATH,
			headers: { [RENDER_TOKEN_HEADER]: token },
		}),
		baseUrl: HORNBILL_API_PROXY_PATH,
		get: ({ url }) => globalThis.fetch(url, { headers: { [RENDER_TOKEN_HEADER]: token } }),
	});
}

/** The project's media at full quality (originals, never proxies). */
async function loadOriginals({
	projectId,
	api,
}: {
	projectId: string;
	api: ServerMediaApi;
}): Promise<MediaAsset[]> {
	const entries = await api.listProjectMedia({ projectId });
	const assets: MediaAsset[] = [];
	for (const entry of entries) {
		if (entry.status === "failed") continue;
		const blob = await api.download({ assetId: entry.assetId, kind: "original" });
		const file = new File([blob], entry.filename, { type: entry.mime });
		assets.push(
			toMediaAsset({
				entry,
				file,
				useProxy: false,
				api,
				createObjectUrl: (value) => URL.createObjectURL(value),
			}),
		);
	}
	return assets;
}

function activeScene({ project }: { project: TProject }) {
	return (
		project.scenes.find((scene) => scene.id === project.currentSceneId) ??
		project.scenes.find((scene) => scene.isMain) ??
		project.scenes[0]
	);
}

/** Read the compositor's output as RGBA at the export size. */
function createPixelReader({ width, height }: { width: number; height: number }) {
	const canvas = new OffscreenCanvas(width, height);
	const context = canvas.getContext("2d", { willReadFrequently: true });
	if (!context) throw new Error("2D canvas is not available");
	return (source: CanvasImageSource) => {
		context.clearRect(0, 0, width, height);
		context.drawImage(source, 0, 0, width, height);
		return context.getImageData(0, 0, width, height).data;
	};
}

/**
 * What the editor sets up when it boots and opens a project (`EditorCore`,
 * `EditorProvider`, `ProjectManager.loadProject`): effect, mask, sticker and
 * graphic definitions, the GPU renderer, and the fonts the project uses.
 */
async function prepareRenderer({ project }: { project: TProject }): Promise<void> {
	registerDefaultEffects();
	registerDefaultMasks();
	registerDefaultStickerProviders();
	registerDefaultGraphics();
	await initializeGpuRenderer();
	await loadFonts({
		families: [
			...new Set(
				project.scenes.flatMap((scene) => getElementFontFamilies({ tracks: scene.tracks })),
			),
		],
	});
}

async function render({
	job,
	bridge,
	token,
	onStatus,
}: {
	job: RenderJob;
	bridge: BridgeClient;
	token: string;
	onStatus: (status: RenderStatus) => void;
}): Promise<number> {
	// The worker sends the export's own snapshot; the codec upgrades old versions.
	const project = await projectCodec.deserialize({ document: job.document });
	if (!project) throw new Error("the project document couldn't be read");
	const scene = activeScene({ project });
	if (!scene) throw new Error("the project has no scenes");
	// Video decoding needs WebCodecs, which only exists in secure contexts.
	// Without it every video would silently render black.
	if (typeof VideoDecoder === "undefined") {
		throw new Error(
			`WebCodecs isn't available in the render page (secure context: ${String(globalThis.isSecureContext)})`,
		);
	}
	await prepareRenderer({ project });

	const api = mediaApi({ token });
	const mediaAssets = await loadOriginals({ projectId: job.projectId, api });
	const duration = calculateTotalDuration({ tracks: scene.tracks });
	const { width, height, fpsNumerator, fpsDenominator } = job.preset;
	const { count, ticksPerFrame } = frameCount({
		durationTicks: duration,
		ticksPerSecond: TICKS_PER_SECOND,
		fpsNumerator,
		fpsDenominator,
	});
	if (count === 0) throw new Error("the project is empty");
	await bridge.start({ frameCount: count });

	const audio = await createTimelineAudioBuffer({
		tracks: scene.tracks,
		mediaAssets,
		duration,
	});
	if (audio) await bridge.audio({ wav: encodeWav({ audio }) });

	const root = buildScene({
		canvasSize: project.settings.canvasSize,
		tracks: scene.tracks,
		mediaAssets,
		duration,
		background: project.settings.background,
	});
	const renderer = new CanvasRenderer({
		width,
		height,
		fps: { numerator: fpsNumerator, denominator: fpsDenominator },
	});
	const read = createPixelReader({ width, height });
	for (let frame = 0; frame < count; frame++) {
		await renderer.render({ node: root, time: frame * ticksPerFrame });
		await bridge.frame({ rgba: read(renderer.getOutputCanvas()) });
		onStatus({ phase: "rendering", frame: frame + 1, total: count });
	}
	await bridge.done();
	return count;
}

/**
 * Network trouble (fetch failing, the API answering 5xx) is worth retrying;
 * anything else (a project the renderer can't handle) isn't.
 */
export function isNetworkError({ error }: { error: unknown }): boolean {
	if (error instanceof TypeError) return true; // fetch: network failure
	const message = error instanceof Error ? error.message : String(error);
	return /\b(5\d\d|network|timed? ?out|failed to fetch)\b/i.test(message);
}

/** Run a whole server render; reports failures to the worker too. */
export async function runServerRender({
	params,
	onStatus,
}: {
	params: RenderParams;
	onStatus: (status: RenderStatus) => void;
}): Promise<void> {
	const bridge = createBridgeClient({ params });
	onStatus({ phase: "loading" });
	try {
		const job = await bridge.job();
		const frames = await render({ job, bridge, token: params.token, onStatus });
		onStatus({ phase: "done", frames });
	} catch (error) {
		const message = error instanceof Error ? error.message : String(error);
		onStatus({ phase: "failed", message });
		try {
			await bridge.error({ message, retryable: isNetworkError({ error }) });
		} catch {
			// The worker is gone; it already knows.
		}
	}
}
