"use client";

import { useCallback, useEffect, useMemo, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
	Dialog,
	DialogBody,
	DialogContent,
	DialogDescription,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import { useEditor } from "@/editor/use-editor";
import type { TProjectMetadata } from "@/project/types";
import { useReloadable } from "@/services/auth/use-reloadable";
import { getServerMedia } from "@/services/media-sync";
import { storageService } from "@/services/storage/service";
import { formatDate } from "@/utils/date";
import { getProjectStore } from "..";
import {
	type BrowserMedia,
	type BrowserProjects,
	findBrowserOnlyProjects,
	type ImportOutcome,
	importBrowserProjects,
} from "../import";

const DISMISS_KEY = "hornbill:browser-import-dismissed";

const browserProjects: BrowserProjects = {
	listProjects: () => storageService.loadAllProjectsMetadata(),
	loadProject: async ({ id }) => (await storageService.loadProject({ id }))?.project ?? null,
	removeProject: ({ id }) => storageService.deleteProject({ id }),
};

const browserMedia: BrowserMedia = {
	listMedia: ({ projectId }) => storageService.loadAllMediaAssets({ projectId }),
};

function pluralise({ count, word }: { count: number; word: string }): string {
	return `${count} ${word}${count === 1 ? "" : "s"}`;
}

/**
 * Server mode only: offers to move projects that exist only in this browser
 * (made before it used a Hornbill server) onto the server.
 */
export function ImportBrowserProjects() {
	const server = useMemo(() => getServerMedia(), []);
	if (!server) return null;
	return <ImportBrowserProjectsBanner uploads={server.sync} />;
}

function ImportBrowserProjectsBanner({
	uploads,
}: {
	uploads: NonNullable<ReturnType<typeof getServerMedia>>["sync"];
}) {
	const load = useCallback(
		() => findBrowserOnlyProjects({ browser: browserProjects, server: getProjectStore() }),
		[],
	);
	const { data: candidates, reload } = useReloadable({ load });
	const [dismissed, setDismissed] = useState(
		() => typeof window !== "undefined" && window.sessionStorage.getItem(DISMISS_KEY) === "1",
	);
	const [open, setOpen] = useState(false);

	if (!candidates || candidates.length === 0) {
		// Keep the dialog mounted after the last import so its results stay visible.
		return open ? (
			<ImportDialog projects={[]} uploads={uploads} onOpenChange={setOpen} onImported={reload} />
		) : null;
	}

	return (
		<>
			{!dismissed && (
				<Alert className="mx-8 w-auto">
					<AlertTitle>
						{pluralise({ count: candidates.length, word: "project" })} saved only in this browser
					</AlertTitle>
					<AlertDescription className="flex flex-wrap items-center justify-between gap-3">
						<span>
							Import {candidates.length === 1 ? "it" : "them"} to your Hornbill server so{" "}
							{candidates.length === 1 ? "it's" : "they're"} backed up and open on any device.
						</span>
						<span className="flex gap-2">
							<Button
								variant="ghost"
								onClick={() => {
									window.sessionStorage.setItem(DISMISS_KEY, "1");
									setDismissed(true);
								}}
							>
								Not now
							</Button>
							<Button onClick={() => setOpen(true)}>Review and import</Button>
						</span>
					</AlertDescription>
				</Alert>
			)}
			{open && (
				<ImportDialog
					projects={candidates}
					uploads={uploads}
					onOpenChange={setOpen}
					onImported={reload}
				/>
			)}
		</>
	);
}

function ImportDialog({
	projects,
	uploads,
	onOpenChange,
	onImported,
}: {
	projects: TProjectMetadata[];
	uploads: NonNullable<ReturnType<typeof getServerMedia>>["sync"];
	onOpenChange: (open: boolean) => void;
	onImported: () => void;
}) {
	const editor = useEditor();
	const [selected, setSelected] = useState<Set<string>>(() => new Set(projects.map((p) => p.id)));
	const [running, setRunning] = useState(false);
	const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
	const [outcomes, setOutcomes] = useState<ImportOutcome[] | null>(null);
	const uploading = useUploadingCount({ uploads });

	const toggle = (id: string) =>
		setSelected((current) => {
			const next = new Set(current);
			if (next.has(id)) next.delete(id);
			else next.add(id);
			return next;
		});

	const handleImport = async () => {
		setRunning(true);
		const chosen = projects.filter((p) => selected.has(p.id));
		const results = await importBrowserProjects({
			projects: chosen,
			browser: browserProjects,
			server: getProjectStore(),
			media: browserMedia,
			uploads,
			onProgress: ({ done, total }) => setProgress({ done, total }),
		});
		setOutcomes(results);
		setRunning(false);
		onImported();
		void editor.project.loadAllProjects();
	};

	const imported = outcomes?.filter((o) => o.status === "imported") ?? [];
	const failed = outcomes?.filter((o) => o.status === "failed") ?? [];
	const queued = imported.reduce((sum, o) => sum + o.mediaQueued, 0);

	return (
		<Dialog open onOpenChange={(next) => !running && onOpenChange(next)}>
			<DialogContent className="sm:max-w-lg">
				<DialogHeader>
					<DialogTitle>Import projects from this browser</DialogTitle>
					<DialogDescription>
						Each project keeps its media. Media files upload in the background after the
						import.
					</DialogDescription>
				</DialogHeader>
				<DialogBody className="space-y-3">
					{outcomes ? (
						<ImportResults outcomes={outcomes} queued={queued} uploading={uploading} />
					) : (
						<ul className="max-h-72 space-y-2 overflow-y-auto">
							{projects.map((project) => (
								<li key={project.id} className="flex items-center gap-3">
									<Checkbox
										id={`import-${project.id}`}
										checked={selected.has(project.id)}
										disabled={running}
										onCheckedChange={() => toggle(project.id)}
									/>
									<label htmlFor={`import-${project.id}`} className="flex-1 truncate text-sm">
										{project.name}
									</label>
									<span className="text-muted-foreground text-xs">
										{formatDate({ date: project.updatedAt })}
									</span>
								</li>
							))}
						</ul>
					)}
					{running && progress && (
						<p className="text-muted-foreground text-sm">
							Importing {progress.done} of {progress.total}…
						</p>
					)}
				</DialogBody>
				<DialogFooter>
					{outcomes ? (
						<Button onClick={() => onOpenChange(false)}>
							{failed.length > 0 ? "Close (failed ones stay in this browser)" : "Done"}
						</Button>
					) : (
						<>
							<Button variant="outline" disabled={running} onClick={() => onOpenChange(false)}>
								Cancel
							</Button>
							<Button disabled={running || selected.size === 0} onClick={() => void handleImport()}>
								{running ? "Importing…" : `Import ${pluralise({ count: selected.size, word: "project" })}`}
							</Button>
						</>
					)}
				</DialogFooter>
			</DialogContent>
		</Dialog>
	);
}

function ImportResults({
	outcomes,
	queued,
	uploading,
}: {
	outcomes: ImportOutcome[];
	queued: number;
	uploading: number;
}) {
	const label: Record<ImportOutcome["status"], string> = {
		imported: "Imported",
		"already-on-server": "Already on the server",
		failed: "Failed",
	};
	return (
		<div className="space-y-3">
			<ul className="max-h-60 space-y-1.5 overflow-y-auto text-sm">
				{outcomes.map((outcome) => (
					<li key={outcome.id} className="flex flex-col">
						<span className="flex justify-between gap-3">
							<span className="truncate">{outcome.name}</span>
							<span className={outcome.status === "failed" ? "text-destructive" : "text-muted-foreground"}>
								{label[outcome.status]}
							</span>
						</span>
						{outcome.error && <span className="text-destructive text-xs">{outcome.error}</span>}
					</li>
				))}
			</ul>
			{queued > 0 && (
				<p className="text-muted-foreground text-sm">
					{uploading > 0
						? `${pluralise({ count: uploading, word: "media file" })} still uploading. Keep this tab open, or they'll continue the next time you open the project.`
						: `All ${pluralise({ count: queued, word: "media file" })} handed to the server.`}
				</p>
			)}
		</div>
	);
}

/** Media files still uploading (live). */
function useUploadingCount({
	uploads,
}: {
	uploads: NonNullable<ReturnType<typeof getServerMedia>>["sync"];
}): number {
	const count = () => uploads.getStates().filter((state) => state.phase === "uploading").length;
	const [uploading, setUploading] = useState(count);
	useEffect(
		() =>
			uploads.subscribe(() =>
				setUploading(uploads.getStates().filter((state) => state.phase === "uploading").length),
			),
		[uploads],
	);
	return uploading;
}
