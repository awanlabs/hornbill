"use client";

import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "./auth-api";

/**
 * Load data on mount and whenever `reload()` is called. `load` must be
 * stable (wrap it in `useCallback`).
 */
export function useReloadable<T>({ load }: { load: () => Promise<T> }): {
	data: T | null;
	error: string | null;
	reload: () => void;
} {
	const [data, setData] = useState<T | null>(null);
	const [error, setError] = useState<string | null>(null);
	const [generation, setGeneration] = useState(0);

	useEffect(() => {
		let cancelled = false;
		load().then(
			(loaded) => {
				if (cancelled) return;
				setData(loaded);
				setError(null);
			},
			(caught: unknown) => {
				if (!cancelled) setError(errorMessage({ error: caught }));
			},
		);
		return () => {
			cancelled = true;
		};
	}, [load, generation]);

	const reload = useCallback(() => setGeneration((value) => value + 1), []);
	return { data, error, reload };
}
