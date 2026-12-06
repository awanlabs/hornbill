"use client";

import { useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { errorMessage, type AuthApi, type User } from "../../auth-api";
import { FormError } from "../auth-card";
import { SettingsSection } from "./section";

export function AccountSection({
	api,
	user,
	isDev,
}: {
	api: AuthApi;
	user: User;
	isDev: boolean;
}) {
	return (
		<SettingsSection title="Account" description={`${user.displayName} · ${user.email}`}>
			{isDev ? (
				<p className="text-muted-foreground text-sm">
					Sign-in is off on this server (HORNBILL_AUTH_MODE=dev), so there is no
					password to change.
				</p>
			) : (
				<ChangePasswordForm api={api} />
			)}
		</SettingsSection>
	);
}

function ChangePasswordForm({ api }: { api: AuthApi }) {
	const [currentPassword, setCurrentPassword] = useState("");
	const [newPassword, setNewPassword] = useState("");
	const [confirm, setConfirm] = useState("");
	const [pending, setPending] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (newPassword !== confirm) {
			setError("New passwords don't match");
			return;
		}
		setPending(true);
		setError(null);
		try {
			await api.changePassword({ currentPassword, newPassword });
			setCurrentPassword("");
			setNewPassword("");
			setConfirm("");
			toast.success("Password changed", {
				description: "Your other devices have been signed out.",
			});
		} catch (caught) {
			setError(errorMessage({ error: caught }));
		} finally {
			setPending(false);
		}
	};

	return (
		<form onSubmit={handleSubmit} className="max-w-sm space-y-3">
			<div className="space-y-2">
				<Label htmlFor="current-password">Current password</Label>
				<Input
					id="current-password"
					type="password"
					autoComplete="current-password"
					required
					value={currentPassword}
					onChange={(event) => setCurrentPassword(event.target.value)}
				/>
			</div>
			<div className="space-y-2">
				<Label htmlFor="new-password">New password</Label>
				<Input
					id="new-password"
					type="password"
					autoComplete="new-password"
					required
					minLength={8}
					value={newPassword}
					onChange={(event) => setNewPassword(event.target.value)}
				/>
			</div>
			<div className="space-y-2">
				<Label htmlFor="confirm-password">Confirm new password</Label>
				<Input
					id="confirm-password"
					type="password"
					autoComplete="new-password"
					required
					value={confirm}
					onChange={(event) => setConfirm(event.target.value)}
				/>
			</div>
			<FormError message={error} />
			<Button type="submit" disabled={pending}>
				{pending ? "Saving…" : "Change password"}
			</Button>
		</form>
	);
}
