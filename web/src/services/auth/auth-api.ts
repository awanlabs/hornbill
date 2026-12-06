import type { HornbillClient, Schemas } from "@hornbill/sdk";

export type User = Schemas["User"];
export type AuthStatus = Schemas["AuthStatus"];
export type ApiKey = Schemas["ApiKey"];
export type CreatedApiKey = Schemas["CreatedApiKey"];
export type CreateUserRequest = Schemas["CreateUserRequest"];
export type UpdateUserRequest = Schemas["UpdateUserRequest"];

/** A failed API call, carrying the server's problem+json `detail`. */
export class HornbillApiError extends Error {
	readonly status: number;

	constructor({ status, detail }: { status: number; detail: string }) {
		super(detail);
		this.name = "HornbillApiError";
		this.status = status;
	}
}

function problemDetail({ error }: { error: unknown }): string | undefined {
	if (typeof error !== "object" || error === null || !("detail" in error)) {
		return undefined;
	}
	return typeof error.detail === "string" ? error.detail : undefined;
}

/** Throw a {@link HornbillApiError} unless the response is a success. */
function ensureOk({
	error,
	response,
}: {
	error?: unknown;
	response: Response;
}): void {
	if (response.ok) return;
	throw new HornbillApiError({
		status: response.status,
		detail:
			problemDetail({ error }) ??
			`Request failed (${response.status} ${response.statusText})`,
	});
}

function required<T>({ data }: { data?: T }): T {
	if (data === undefined) {
		throw new HornbillApiError({ status: 0, detail: "Empty response" });
	}
	return data;
}

/** Typed wrappers over the auth, API key and admin endpoints. */
export function createAuthApi({ client }: { client: HornbillClient }) {
	return {
		async status(): Promise<AuthStatus> {
			const result = await client.GET("/api/auth/status");
			ensureOk(result);
			return required(result);
		},
		async setup({
			email,
			password,
			displayName,
		}: {
			email: string;
			password: string;
			displayName: string;
		}): Promise<User> {
			const result = await client.POST("/api/auth/setup", {
				body: { email, password, displayName },
			});
			ensureOk(result);
			return required(result);
		},
		async login({
			email,
			password,
		}: {
			email: string;
			password: string;
		}): Promise<User> {
			const result = await client.POST("/api/auth/login", {
				body: { email, password },
			});
			ensureOk(result);
			return required(result);
		},
		async logout(): Promise<void> {
			ensureOk(await client.POST("/api/auth/logout"));
		},
		async changePassword({
			currentPassword,
			newPassword,
		}: {
			currentPassword: string;
			newPassword: string;
		}): Promise<void> {
			ensureOk(
				await client.POST("/api/auth/password", {
					body: { currentPassword, newPassword },
				}),
			);
		},
		async listApiKeys(): Promise<ApiKey[]> {
			const result = await client.GET("/api/api-keys");
			ensureOk(result);
			return required(result);
		},
		async createApiKey({ name }: { name: string }): Promise<CreatedApiKey> {
			const result = await client.POST("/api/api-keys", { body: { name } });
			ensureOk(result);
			return required(result);
		},
		async deleteApiKey({ id }: { id: string }): Promise<void> {
			ensureOk(
				await client.DELETE("/api/api-keys/{id}", {
					params: { path: { id } },
				}),
			);
		},
		async listUsers(): Promise<User[]> {
			const result = await client.GET("/api/admin/users");
			ensureOk(result);
			return required(result);
		},
		async createUser({ user }: { user: CreateUserRequest }): Promise<User> {
			const result = await client.POST("/api/admin/users", { body: user });
			ensureOk(result);
			return required(result);
		},
		async updateUser({
			id,
			changes,
		}: {
			id: string;
			changes: UpdateUserRequest;
		}): Promise<User> {
			const result = await client.PATCH("/api/admin/users/{id}", {
				params: { path: { id } },
				body: changes,
			});
			ensureOk(result);
			return required(result);
		},
		async deleteUser({ id }: { id: string }): Promise<void> {
			ensureOk(
				await client.DELETE("/api/admin/users/{id}", {
					params: { path: { id } },
				}),
			);
		},
	};
}

export type AuthApi = ReturnType<typeof createAuthApi>;

/**
 * Where to go after signing in. Only same-site paths are allowed, so a
 * crafted `?next=` link can't bounce people to another site.
 */
export function safeNextPath({ next }: { next: string | null }): string {
	if (!next || !next.startsWith("/") || next.startsWith("//")) {
		return "/projects";
	}
	if (next.startsWith("/\\") || next.startsWith("/login") || next.startsWith("/setup")) {
		return "/projects";
	}
	return next;
}

/** A readable message for any error thrown by the auth API. */
export function errorMessage({ error }: { error: unknown }): string {
	if (error instanceof HornbillApiError) return error.message;
	if (error instanceof Error) return error.message;
	return "Something went wrong";
}
