import type { HornbillClient } from "@hornbill/sdk";
import type {
	DerivedFileKind,
	ServerMediaApi,
	ServerProjectMedia,
} from "./types";

/**
 * `ServerMediaApi` over the generated SDK client. `baseUrl` is the same-origin
 * proxy path (e.g. `/hornbill-api`) used for plain downloads and `<img>` URLs.
 */
export function createServerMediaApi({
	client,
	baseUrl,
	get = ({ url }) => globalThis.fetch(url),
}: {
	client: HornbillClient;
	baseUrl: string;
	/** Plain GET for file downloads (injectable for tests). */
	get?: (args: { url: string }) => Promise<Response>;
}): ServerMediaApi {
	const base = baseUrl.replace(/\/+$/, "");

	async function ok<T>({
		label,
		send,
	}: {
		label: string;
		send: () => Promise<{ data?: T; error?: unknown; response: Response }>;
	}): Promise<T | undefined> {
		const { data, error, response } = await send();
		if (!response.ok) {
			const detail = problemDetail({ error });
			throw new Error(
				`${label} failed (${response.status})${detail ? `: ${detail}` : ""}`,
			);
		}
		return data;
	}

	return {
		async listProjectMedia({ projectId }) {
			const entries =
				(await ok({
					label: "List project media",
					send: () =>
						client.GET("/api/projects/{id}/media", {
							params: { path: { id: projectId } },
						}),
				})) ?? [];
			return entries.map(
				(entry): ServerProjectMedia => ({
					mediaId: entry.mediaId,
					assetId: entry.asset.id,
					filename: entry.asset.filename,
					mime: entry.asset.mime,
					kind: entry.asset.kind,
					status: entry.asset.status,
					durationMs: entry.asset.durationMs ?? null,
					width: entry.asset.width ?? null,
					height: entry.asset.height ?? null,
					fps: entry.asset.fps ?? null,
					hasAudio: entry.asset.hasAudio ?? null,
					files: entry.files,
				}),
			);
		},

		async link({ projectId, mediaId, assetId }) {
			await ok({
				label: "Link media",
				send: () =>
					client.PUT("/api/projects/{id}/media/{media_id}", {
						params: { path: { id: projectId, media_id: mediaId } },
						body: { assetId },
					}),
			});
		},

		async unlink({ projectId, mediaId }) {
			const { response } = await client.DELETE(
				"/api/projects/{id}/media/{media_id}",
				{
					params: { path: { id: projectId, media_id: mediaId } },
				},
			);
			if (!response.ok && response.status !== 404) {
				throw new Error(`Unlink media failed (${response.status})`);
			}
		},

		async assetStatus({ assetId }) {
			const detail = await ok({
				label: "Get asset",
				send: () =>
					client.GET("/api/assets/{id}", { params: { path: { id: assetId } } }),
			});
			if (!detail) throw new Error("Get asset returned no body");
			return { status: detail.asset.status, error: detail.asset.error ?? null };
		},

		async download({ assetId, kind }) {
			const url =
				kind === "original"
					? `${base}/api/assets/${assetId}/original`
					: `${base}/api/assets/${assetId}/files/${kind}`;
			const response = await get({ url });
			if (!response.ok) {
				throw new Error(`Download ${kind} failed (${response.status})`);
			}
			return response.blob();
		},

		fileUrl({ assetId, kind }: { assetId: string; kind: DerivedFileKind }) {
			return `${base}/api/assets/${assetId}/files/${kind}`;
		},
	};
}

/** `detail` from a problem+json error body, if present. */
function problemDetail({ error }: { error: unknown }): string | undefined {
	if (typeof error === "object" && error !== null && "detail" in error) {
		const { detail } = error;
		return typeof detail === "string" ? detail : undefined;
	}
	return undefined;
}
