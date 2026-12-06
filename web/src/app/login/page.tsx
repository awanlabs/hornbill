"use client";

import Link from "next/link";
import { useRouter, useSearchParams } from "next/navigation";
import { Suspense, useEffect } from "react";
import { Spinner } from "@/components/ui/spinner";
import { safeNextPath, useAuth } from "@/services/auth";
import { AuthCard } from "@/services/auth/components/auth-card";
import { SignInForm } from "@/services/auth/components/sign-in-form";

function LoginScreen() {
	const { state, user } = useAuth();
	const router = useRouter();
	const next = safeNextPath({ next: useSearchParams().get("next") });

	const redirect =
		state.phase === "disabled" || user
			? next
			: state.phase === "ready" && state.status.setupRequired
				? "/setup"
				: null;

	useEffect(() => {
		if (redirect) router.replace(redirect);
	}, [redirect, router]);

	if (state.phase === "loading" || redirect) {
		return (
			<main className="flex min-h-svh items-center justify-center">
				<Spinner />
			</main>
		);
	}

	return (
		<AuthCard title="Sign in to Hornbill">
			{state.phase === "unreachable" && (
				<p className="text-destructive text-sm">
					Can’t reach the Hornbill server: {state.message}
				</p>
			)}
			<SignInForm onSignedIn={() => router.replace(next)} />
			<p className="text-muted-foreground text-center text-xs">
				No account? Ask the person who runs this Hornbill server to create one.
			</p>
			<p className="text-center text-xs">
				<Link href="/" className="text-muted-foreground hover:underline">
					Back to home
				</Link>
			</p>
		</AuthCard>
	);
}

export default function LoginPage() {
	return (
		<Suspense>
			<LoginScreen />
		</Suspense>
	);
}
