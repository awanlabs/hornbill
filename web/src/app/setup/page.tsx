"use client";

import { useRouter } from "next/navigation";
import { useEffect, useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Spinner } from "@/components/ui/spinner";
import { errorMessage, useAuth } from "@/services/auth";
import { AuthCard, FormError } from "@/services/auth/components/auth-card";

const MIN_PASSWORD_LENGTH = 8;

export default function SetupPage() {
	const { state, completeSetup } = useAuth();
	const router = useRouter();
	const [displayName, setDisplayName] = useState("");
	const [email, setEmail] = useState("");
	const [password, setPassword] = useState("");
	const [confirm, setConfirm] = useState("");
	const [pending, setPending] = useState(false);
	const [error, setError] = useState<string | null>(null);

	// Setup only happens once; afterwards this page sends people to sign in.
	const redirect =
		state.phase === "disabled"
			? "/projects"
			: state.phase === "ready" && !state.status.setupRequired
				? "/login"
				: null;

	useEffect(() => {
		if (redirect && !pending) router.replace(redirect);
	}, [redirect, pending, router]);

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (password !== confirm) {
			setError("Passwords don't match");
			return;
		}
		setPending(true);
		setError(null);
		try {
			await completeSetup({ email, password, displayName });
			router.replace("/projects");
		} catch (caught) {
			setError(errorMessage({ error: caught }));
			setPending(false);
		}
	};

	if (state.phase === "loading" || (redirect && !pending)) {
		return (
			<main className="flex min-h-svh items-center justify-center">
				<Spinner />
			</main>
		);
	}

	return (
		<AuthCard
			title="Welcome to Hornbill"
			description="Create the admin account. You can add everyone else from Settings afterwards."
		>
			<form onSubmit={handleSubmit} className="space-y-4">
				<div className="space-y-2">
					<Label htmlFor="setup-name">Your name</Label>
					<Input
						id="setup-name"
						autoComplete="name"
						required
						maxLength={100}
						value={displayName}
						onChange={(event) => setDisplayName(event.target.value)}
					/>
				</div>
				<div className="space-y-2">
					<Label htmlFor="setup-email">Email</Label>
					<Input
						id="setup-email"
						type="email"
						autoComplete="username"
						required
						value={email}
						onChange={(event) => setEmail(event.target.value)}
					/>
				</div>
				<div className="space-y-2">
					<Label htmlFor="setup-password">Password</Label>
					<Input
						id="setup-password"
						type="password"
						autoComplete="new-password"
						required
						minLength={MIN_PASSWORD_LENGTH}
						value={password}
						onChange={(event) => setPassword(event.target.value)}
					/>
					<p className="text-muted-foreground text-xs">
						At least {MIN_PASSWORD_LENGTH} characters.
					</p>
				</div>
				<div className="space-y-2">
					<Label htmlFor="setup-confirm">Confirm password</Label>
					<Input
						id="setup-confirm"
						type="password"
						autoComplete="new-password"
						required
						value={confirm}
						onChange={(event) => setConfirm(event.target.value)}
					/>
				</div>
				<FormError message={error} />
				<Button type="submit" className="w-full" disabled={pending}>
					{pending ? "Creating account…" : "Create admin account"}
				</Button>
			</form>
		</AuthCard>
	);
}
