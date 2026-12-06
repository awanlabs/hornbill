"use client";

import { useCallback, useSyncExternalStore } from "react";
import { useEditor } from "@/editor/use-editor";
import type { MediaAsset } from "@/media/types";
import type { MediaSyncState } from "@/services/media-sync";
import { cn } from "@/utils/ui";

const noSubscribe = () => () => {};

/** Server sync state of one media item (server mode only). */
function useMediaSyncState({
	mediaId,
}: {
	mediaId: string;
}): MediaSyncState | undefined {
	const editor = useEditor();
	const sync = editor.media.getSync();
	const subscribe = useCallback(
		(onChange: () => void) => (sync ? sync.subscribe(onChange) : noSubscribe()),
		[sync],
	);
	return useSyncExternalStore(
		subscribe,
		() => sync?.getState({ mediaId }),
		() => undefined,
	);
}

/**
 * Small overlay on a media tile: upload progress, then "Processing", then
 * nothing once the server has it. Failed uploads offer a retry.
 */
export function MediaSyncBadge({
	item,
	projectId,
	compact = false,
}: {
	item: MediaAsset;
	projectId: string | undefined;
	compact?: boolean;
}) {
	const editor = useEditor();
	const state = useMediaSyncState({ mediaId: item.id });
	if (!state || state.phase === "ready") return null;

	const label =
		state.phase === "uploading"
			? `Uploading ${Math.round(state.progress * 100)}%`
			: state.phase === "processing"
				? "Processing"
				: "Upload failed";

	return (
		<div
			className={cn(
				"absolute top-1 left-1 flex items-center gap-1 rounded bg-black/70 px-1 text-[10px] text-white",
				compact && "static bg-transparent text-muted-foreground",
				state.phase === "failed" && "bg-destructive/90 text-white",
			)}
			title={state.error ?? label}
		>
			<span>{label}</span>
			{state.phase === "failed" && projectId ? (
				<button
					type="button"
					className="underline"
					onClick={(event) => {
						event.stopPropagation();
						editor.media
							.getSync()
							?.retry({ projectId, mediaId: item.id, file: item.file });
					}}
				>
					Retry
				</button>
			) : null}
		</div>
	);
}
