import type { Schemas } from "@hornbill/sdk";
import type { TProject } from "@/project/types";
import {
	CURRENT_PROJECT_VERSION,
	migrations,
} from "@/services/storage/migrations";
import type { ProjectRecord } from "@/services/storage/migrations/transformers/types";
import {
	deserializeProject,
	serializeProject,
} from "@/services/storage/serialization";
import type { SerializedProject } from "@/services/storage/types";
import { mediaTime } from "@/wasm";
import type { ProjectCodec } from "./server-store";

const orderedMigrations = [...migrations].sort((a, b) => a.from - b.from);

/**
 * Bring a document saved by an older editor version up to
 * `CURRENT_PROJECT_VERSION` in memory, using the same per-project migrations
 * as local storage. The next save persists the upgrade.
 */
async function upgrade({
	document,
}: {
	document: Schemas["ProjectDocument"];
}): Promise<ProjectRecord> {
	let record: ProjectRecord = { ...document };
	for (const migration of orderedMigrations) {
		const version = record.version;
		if (typeof version !== "number" || version >= CURRENT_PROJECT_VERSION) {
			break;
		}
		if (version !== migration.from) continue;
		const result = await migration.run({
			projectId: document.metadata.id,
			project: record,
		});
		if (!result.skipped) record = result.project;
	}
	return record;
}

export const projectCodec: ProjectCodec = {
	serialize: ({ project }) => serializeProject({ project }),

	async deserialize({ document }): Promise<TProject | null> {
		const record = await upgrade({ document });
		// The server validated the document against the editor schema
		// (crates/hornbill-timeline) and the migrations only move it forward to
		// the current shape, so it is a SerializedProject.
		// eslint-disable-next-line @typescript-eslint/no-unsafe-type-assertion -- trusted boundary, see above
		const serialized = record as SerializedProject;
		return deserializeProject({ serialized });
	},

	metadataFromSummary: ({ summary }) => ({
		id: summary.id,
		name: summary.name,
		thumbnail: summary.thumbnail ?? undefined,
		duration: mediaTime({ ticks: summary.durationTicks ?? 0 }),
		createdAt: new Date(summary.createdAt),
		updatedAt: new Date(summary.updatedAt),
	}),
};
