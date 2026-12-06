"use client";

import type { Schemas } from "@hornbill/sdk";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
	HORNBILL_API_PROXY_PATH,
	getHornbillClient,
	hornbillFetch,
	isServerEnabled,
} from "@/services/hornbill-api";
import { useLocalStorage } from "@/services/storage/use-local-storage";
import { createBrowserTranscriptionProvider } from "./browser-provider";
import { fetchServerHealth } from "./health";
import { createServerTranscriptionProvider } from "./server-provider";
import {
	DEFAULT_TRANSCRIPTION_SETTINGS,
	TRANSCRIPTION_SETTINGS_KEY,
	normaliseTranscriptionSettings,
	type TranscriptionSettings,
} from "./settings";
import type { TranscriptionProvider, TranscriptionTarget } from "./types";

/**
 * Everything the caption panel needs to pick where to transcribe: the stored
 * settings, the server's transcription health, and both providers.
 */
export function useTranscription() {
	const serverMode = isServerEnabled();
	const [stored, setStored] = useLocalStorage<unknown>({
		key: TRANSCRIPTION_SETTINGS_KEY,
		defaultValue: DEFAULT_TRANSCRIPTION_SETTINGS,
	});
	const settings = useMemo(() => normaliseTranscriptionSettings({ stored }), [stored]);
	/** Patch values come from the UI as strings; invalid ones are ignored. */
	const updateSettings = useCallback(
		(patch: Partial<Record<keyof TranscriptionSettings, string>>) => {
			setStored({
				value: (previous: unknown) =>
					normaliseTranscriptionSettings({
						stored: { ...normaliseTranscriptionSettings({ stored: previous }), ...patch },
					}),
			});
		},
		[setStored],
	);

	const [health, setHealth] = useState<Schemas["HealthResponse"] | null>(null);
	const refreshHealth = useCallback(async () => {
		if (!serverMode) return null;
		const latest = await fetchServerHealth({ client: getHornbillClient() });
		setHealth(latest);
		return latest;
	}, [serverMode]);
	useEffect(() => {
		if (!serverMode) return;
		let current = true;
		void fetchServerHealth({ client: getHornbillClient() }).then((latest) => {
			if (current) setHealth(latest);
		});
		return () => {
			current = false;
		};
	}, [serverMode]);

	const providers = useMemo<Record<TranscriptionTarget, TranscriptionProvider>>(
		() => ({
			browser: createBrowserTranscriptionProvider(),
			server: createServerTranscriptionProvider({
				client: getHornbillClient(),
				uploadUrl: `${HORNBILL_API_PROXY_PATH}/api/transcriptions`,
				fetchImpl: hornbillFetch,
			}),
		}),
		[],
	);

	return { serverMode, settings, updateSettings, health, refreshHealth, providers };
}
