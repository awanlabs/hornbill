/**
 * Compile-time contract between the editor and the server.
 *
 * Every project the editor persists (`SerializedProject`) must be accepted by
 * the server's document schema (`ProjectDocument`, generated from the Rust
 * crate `hornbill-timeline` via the OpenAPI spec). If either side changes
 * shape without the other, `tsc` fails here.
 *
 * When adding a field to the editor document: add it to
 * `crates/hornbill-timeline`, run `open-api/bin/generate.sh`, and bump
 * `SUPPORTED_DOCUMENT_VERSION` if the project version changed.
 */
import type { Schemas } from "@hornbill/sdk";
import type { SerializedProject } from "./types";

export function toServerDocument({
	project,
}: {
	project: SerializedProject;
}): Schemas["ProjectDocument"] {
	return project;
}
