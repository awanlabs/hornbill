"use client";

import { useCallback, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/components/ui/table";
import { errorMessage, type ApiKey, type AuthApi } from "../../auth-api";
import { useReloadable } from "../../use-reloadable";
import { FormError } from "../auth-card";
import { formatWhen, SettingsSection } from "./section";

export function ApiKeysSection({ api }: { api: AuthApi }) {
	const load = useCallback(() => api.listApiKeys(), [api]);
	const { data: keys, error: loadError, reload } = useReloadable({ load });
	const [name, setName] = useState("");
	const [revealed, setRevealed] = useState<string | null>(null);
	const [error, setError] = useState<string | null>(null);

	const handleCreate = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		setError(null);
		try {
			const created = await api.createApiKey({ name });
			setRevealed(created.secret);
			setName("");
			reload();
		} catch (caught) {
			setError(errorMessage({ error: caught }));
		}
	};

	const handleRevoke = async ({ key }: { key: ApiKey }) => {
		if (!window.confirm(`Revoke "${key.name}"? Anything using it stops working.`)) {
			return;
		}
		try {
			await api.deleteApiKey({ id: key.id });
			reload();
		} catch (caught) {
			toast.error("Couldn't revoke the key", {
				description: errorMessage({ error: caught }),
			});
		}
	};

	const copySecret = async () => {
		if (!revealed) return;
		await navigator.clipboard.writeText(revealed);
		toast.success("Copied");
	};

	return (
		<SettingsSection
			title="API keys"
			description="For scripts, the mobile app and AI assistants. Send the key in the x-api-key header."
		>
			<div className="space-y-4">
				{revealed && (
					<div className="bg-accent space-y-2 rounded-md border p-3">
						<p className="text-sm font-medium">
							Copy your new key now. It won’t be shown again.
						</p>
						<div className="flex gap-2">
							<Input readOnly value={revealed} className="font-mono text-xs" />
							<Button type="button" variant="outline" onClick={() => void copySecret()}>
								Copy
							</Button>
							<Button type="button" variant="ghost" onClick={() => setRevealed(null)}>
								Done
							</Button>
						</div>
					</div>
				)}
				<form onSubmit={handleCreate} className="flex max-w-md gap-2">
					<Input
						placeholder="What is this key for?"
						aria-label="API key name"
						required
						maxLength={100}
						value={name}
						onChange={(event) => setName(event.target.value)}
					/>
					<Button type="submit">Create key</Button>
				</form>
				<FormError message={error ?? loadError} />
				{keys && keys.length > 0 && (
					<Table>
						<TableHeader>
							<TableRow>
								<TableHead>Name</TableHead>
								<TableHead>Key</TableHead>
								<TableHead>Last used</TableHead>
								<TableHead>Created</TableHead>
								<TableHead />
							</TableRow>
						</TableHeader>
						<TableBody>
							{keys.map((key) => (
								<TableRow key={key.id}>
									<TableCell>{key.name}</TableCell>
									<TableCell className="font-mono text-xs">{key.prefix}…</TableCell>
									<TableCell>{formatWhen({ iso: key.lastUsedAt })}</TableCell>
									<TableCell>{formatWhen({ iso: key.createdAt })}</TableCell>
									<TableCell className="text-right">
										<Button
											variant="destructive-foreground"
											size="sm"
											onClick={() => void handleRevoke({ key })}
										>
											Revoke
										</Button>
									</TableCell>
								</TableRow>
							))}
						</TableBody>
					</Table>
				)}
				{keys?.length === 0 && (
					<p className="text-muted-foreground text-sm">No API keys yet.</p>
				)}
			</div>
		</SettingsSection>
	);
}
