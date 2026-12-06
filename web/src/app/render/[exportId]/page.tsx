"use client";

import { useEffect, useState } from "react";
import { parseRenderParams } from "@/services/server-render/params";
import type { RenderStatus } from "@/services/server-render/run";

/**
 * Server export page: opened by the render worker's headless Chromium, never
 * by people. Without the worker's URL fragment it does nothing.
 */
export default function RenderPage() {
	const [status, setStatus] = useState<RenderStatus | { phase: "idle" }>({ phase: "idle" });

	useEffect(() => {
		const params = parseRenderParams({ hash: window.location.hash });
		if (!params) return;
		// Keep the secret and token out of the visible URL and history.
		window.history.replaceState(null, "", window.location.pathname);
		let cancelled = false;
		void import("@/services/server-render/run").then(({ runServerRender }) =>
			runServerRender({
				params,
				onStatus: (next) => {
					if (!cancelled) setStatus(next);
				},
			}),
		);
		return () => {
			cancelled = true;
		};
	}, []);

	return (
		<main className="text-muted-foreground p-6 font-mono text-sm" data-render-phase={status.phase}>
			{status.phase === "idle" && "Hornbill render page (used by the render worker)."}
			{status.phase === "loading" && "Loading project and media…"}
			{status.phase === "rendering" && `Rendering frame ${status.frame} of ${status.total}`}
			{status.phase === "done" && `Done: ${status.frames} frames`}
			{status.phase === "failed" && `Failed: ${status.message}`}
		</main>
	);
}
