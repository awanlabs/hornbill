"use client";

import { useState, type FormEvent } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { errorMessage } from "../auth-api";
import { useAuth } from "../auth-provider";
import { FormError } from "./auth-card";

/** Email + password form. Used by /login and the "signed out" dialog. */
export function SignInForm({
	defaultEmail = "",
	onSignedIn,
}: {
	defaultEmail?: string;
	onSignedIn: () => void;
}) {
	const { signIn } = useAuth();
	const [email, setEmail] = useState(defaultEmail);
	const [password, setPassword] = useState("");
	const [pending, setPending] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		setPending(true);
		setError(null);
		try {
			await signIn({ email, password });
			onSignedIn();
		} catch (caught) {
			setError(errorMessage({ error: caught }));
			setPassword("");
		} finally {
			setPending(false);
		}
	};

	return (
		<form onSubmit={handleSubmit} className="space-y-4">
			<div className="space-y-2">
				<Label htmlFor="sign-in-email">Email</Label>
				<Input
					id="sign-in-email"
					type="email"
					autoComplete="username"
					required
					value={email}
					onChange={(event) => setEmail(event.target.value)}
				/>
			</div>
			<div className="space-y-2">
				<Label htmlFor="sign-in-password">Password</Label>
				<Input
					id="sign-in-password"
					type="password"
					autoComplete="current-password"
					required
					value={password}
					onChange={(event) => setPassword(event.target.value)}
				/>
			</div>
			<FormError message={error} />
			<Button type="submit" className="w-full" disabled={pending}>
				{pending ? "Signing in…" : "Sign in"}
			</Button>
		</form>
	);
}
