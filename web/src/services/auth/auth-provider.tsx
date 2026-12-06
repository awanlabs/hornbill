"use client";

import {
	createContext,
	useCallback,
	useContext,
	useEffect,
	useMemo,
	useState,
	type ReactNode,
} from "react";
import {
	getHornbillClient,
	isServerEnabled,
	UNAUTHORIZED_EVENT,
} from "@/services/hornbill-api";
import {
	createAuthApi,
	errorMessage,
	type AuthApi,
	type AuthStatus,
	type User,
} from "./auth-api";

export type AuthState =
	/** Local mode: no server, no accounts. */
	| { phase: "disabled" }
	| { phase: "loading" }
	| { phase: "unreachable"; message: string }
	| { phase: "ready"; status: AuthStatus };

interface AuthContextValue {
	state: AuthState;
	/** The signed-in user (always set in dev mode). */
	user: User | null;
	/** The API answered 401 while signed in: the session ended. */
	sessionExpired: boolean;
	api: AuthApi | null;
	refresh: () => Promise<void>;
	signIn: (credentials: { email: string; password: string }) => Promise<User>;
	completeSetup: (account: {
		email: string;
		password: string;
		displayName: string;
	}) => Promise<User>;
	signOut: () => Promise<void>;
}

const AuthContext = createContext<AuthContextValue | null>(null);

export function AuthProvider({ children }: { children: ReactNode }) {
	const api = useMemo(
		() => (isServerEnabled() ? createAuthApi({ client: getHornbillClient() }) : null),
		[],
	);
	const [state, setState] = useState<AuthState>(
		api ? { phase: "loading" } : { phase: "disabled" },
	);
	const [sessionExpired, setSessionExpired] = useState(false);

	const refresh = useCallback(async () => {
		if (!api) return;
		try {
			const status = await api.status();
			setState({ phase: "ready", status });
			if (status.user) setSessionExpired(false);
		} catch (error) {
			setState({ phase: "unreachable", message: errorMessage({ error }) });
		}
	}, [api]);

	// First load. Later refreshes come from event handlers via `refresh`.
	useEffect(() => {
		if (!api) return;
		let cancelled = false;
		api.status().then(
			(status) => {
				if (!cancelled) setState({ phase: "ready", status });
			},
			(error: unknown) => {
				if (!cancelled) setState({ phase: "unreachable", message: errorMessage({ error }) });
			},
		);
		return () => {
			cancelled = true;
		};
	}, [api]);

	useEffect(() => {
		if (!api) return;
		const onUnauthorized = () => setSessionExpired(true);
		window.addEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
		return () => window.removeEventListener(UNAUTHORIZED_EVENT, onUnauthorized);
	}, [api]);

	const signIn = useCallback(
		async ({ email, password }: { email: string; password: string }) => {
			if (!api) throw new Error("No Hornbill server is configured");
			const user = await api.login({ email, password });
			setSessionExpired(false);
			await refresh();
			return user;
		},
		[api, refresh],
	);

	const completeSetup = useCallback(
		async (account: { email: string; password: string; displayName: string }) => {
			if (!api) throw new Error("No Hornbill server is configured");
			const user = await api.setup(account);
			await refresh();
			return user;
		},
		[api, refresh],
	);

	const signOut = useCallback(async () => {
		if (!api) return;
		await api.logout();
		await refresh();
	}, [api, refresh]);

	const user = state.phase === "ready" ? state.status.user ?? null : null;
	const value = useMemo<AuthContextValue>(
		() => ({
			state,
			user,
			sessionExpired: sessionExpired && user !== null,
			api,
			refresh,
			signIn,
			completeSetup,
			signOut,
		}),
		[state, user, sessionExpired, api, refresh, signIn, completeSetup, signOut],
	);

	return <AuthContext.Provider value={value}>{children}</AuthContext.Provider>;
}

export function useAuth(): AuthContextValue {
	const value = useContext(AuthContext);
	if (!value) throw new Error("useAuth must be used inside <AuthProvider>");
	return value;
}
