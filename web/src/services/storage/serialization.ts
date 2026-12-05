/**
 * Conversion between the in-memory project (`TProject`, with `Date`s and
 * audio buffers) and its persisted form (`SerializedProject`, plain JSON).
 *
 * Shared by every project store (IndexedDB and server) so both persist the
 * exact same document. The server validates this shape against
 * `crates/hornbill-timeline` (see `server-document-contract.ts`).
 */
import type { TProject, TProjectMetadata } from "@/project/types";
import type { Bookmark, SceneTracks, TScene } from "@/timeline";
import { getProjectDurationFromScenes } from "@/timeline/scenes";
import { roundMediaTime } from "@/wasm";
import type { SerializedProject, SerializedScene } from "./types";

export function normalizeBookmarks({ raw }: { raw: unknown }): Bookmark[] {
	if (!Array.isArray(raw)) return [];
	return raw
		.map((item): Bookmark | null => {
			if (typeof item === "number") {
				return { time: roundMediaTime({ time: item }) };
			}
			const obj = item as Record<string, unknown>;
			if (
				typeof obj !== "object" ||
				obj === null ||
				typeof obj.time !== "number"
			) {
				return null;
			}
			return {
				time: roundMediaTime({ time: obj.time }),
				...(typeof obj.note === "string" && { note: obj.note }),
				...(typeof obj.color === "string" && { color: obj.color }),
				...(typeof obj.duration === "number" && {
					duration: roundMediaTime({ time: obj.duration }),
				}),
			};
		})
		.filter((b): b is Bookmark => b !== null);
}

/** Decoded audio buffers are runtime-only and must never be persisted. */
function stripAudioBuffers({ tracks }: { tracks: SceneTracks }): SceneTracks {
	return {
		...tracks,
		audio: tracks.audio.map((track) => ({
			...track,
			elements: track.elements.map((element) => {
				const { buffer: _buffer, ...rest } = element;
				return rest;
			}),
		})),
	};
}

export function serializeProject({
	project,
}: {
	project: TProject;
}): SerializedProject {
	const duration =
		project.metadata.duration ??
		getProjectDurationFromScenes({ scenes: project.scenes });
	const scenes: SerializedScene[] = project.scenes.map((scene) => ({
		id: scene.id,
		name: scene.name,
		isMain: scene.isMain,
		tracks: stripAudioBuffers({ tracks: scene.tracks }),
		bookmarks: scene.bookmarks,
		createdAt: scene.createdAt.toISOString(),
		updatedAt: scene.updatedAt.toISOString(),
	}));

	return {
		metadata: {
			id: project.metadata.id,
			name: project.metadata.name,
			thumbnail: project.metadata.thumbnail,
			duration,
			createdAt: project.metadata.createdAt.toISOString(),
			updatedAt: project.metadata.updatedAt.toISOString(),
		},
		scenes,
		currentSceneId: project.currentSceneId,
		settings: project.settings,
		version: project.version,
		timelineViewState: project.timelineViewState,
	};
}

/**
 * Returns `null` for entries without usable metadata (corrupt or foreign
 * data), so callers can skip them instead of crashing.
 */
export function deserializeProject({
	serialized,
}: {
	serialized: SerializedProject;
}): TProject | null {
	if (!hasMetadata({ serialized })) return null;

	const scenes: TScene[] =
		serialized.scenes?.map((scene) => ({
			id: scene.id,
			name: scene.name,
			isMain: scene.isMain,
			tracks: scene.tracks,
			bookmarks: normalizeBookmarks({ raw: scene.bookmarks }),
			createdAt: new Date(scene.createdAt),
			updatedAt: new Date(scene.updatedAt),
		})) ?? [];

	return {
		metadata: {
			id: serialized.metadata.id,
			name: serialized.metadata.name,
			thumbnail: serialized.metadata.thumbnail,
			duration: roundMediaTime({
				time:
					serialized.metadata.duration ??
					getProjectDurationFromScenes({ scenes }),
			}),
			createdAt: new Date(serialized.metadata.createdAt),
			updatedAt: new Date(serialized.metadata.updatedAt),
		},
		scenes,
		currentSceneId: serialized.currentSceneId || "",
		settings: serialized.settings,
		version: serialized.version,
		timelineViewState: serialized.timelineViewState,
	};
}

/** Listing metadata straight from a persisted document. */
export function metadataFromSerialized({
	serialized,
}: {
	serialized: SerializedProject;
}): TProjectMetadata | null {
	if (!hasMetadata({ serialized })) return null;
	return {
		id: serialized.metadata.id,
		name: serialized.metadata.name,
		thumbnail: serialized.metadata.thumbnail,
		duration: roundMediaTime({
			time:
				serialized.metadata.duration ??
				getProjectDurationFromScenes({
					scenes: (serialized.scenes ?? []) as unknown as TScene[],
				}),
		}),
		createdAt: new Date(serialized.metadata.createdAt),
		updatedAt: new Date(serialized.metadata.updatedAt),
	};
}

function hasMetadata({
	serialized,
}: {
	serialized: SerializedProject;
}): boolean {
	return (
		typeof serialized === "object" &&
		serialized !== null &&
		typeof serialized.metadata === "object" &&
		serialized.metadata !== null
	);
}
