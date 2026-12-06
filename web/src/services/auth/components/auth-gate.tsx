"use client";

import { usePathname, useRouter } from "next/navigation";
import { useEffect, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogBody,
	DialogContent,
	DialogDescription,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import { Spinner } from "@/components/ui/spinner";
import { useAuth } from "../auth-provider";
import { SignInForm } from "./sign-in-form";

/** Where a signed-out visitor of `pathname` should be sent, if anywhere. */
export function gateRedirect({
	setupRequired,
	signedIn,
	pathname,
}: {
	setupRequired: boolean;
	signedIn: boolean;
	pathname: string;
}): string | null {
	if (setupRequired) return "/setup";
	if (!signedIn) return `/login?next=${encodeURIComponent(pathname)}`;
	return null;
}

/**
 * Shows its children only to signed-in users (server mode). Local mode has
 * no accounts, so everything passes through.
 */
export function AuthGate({ children }: { children: ReactNode }) {
	const { state, user, refresh } = useAuth();
	const router = useRouter();
	const pathname = usePathname();

	const redirect =
		state.phase === "ready"
			? gateRedirect({
					setupRequired: state.status.setupRequired,
					signedIn: user !== null,
					pathname,
				})
			: null;

	useEffect(() => {
		if (redirect) router.replace(redirect);
	}, [redirect, router]);

	if (state.phase === "disabled") return children;
	if (state.phase === "unreachable") {
		return (
			<main className="flex min-h-svh flex-col items-center justify-center gap-4 px-4 text-center">
				<h1 className="text-lg font-semibold">Can’t reach the Hornbill server</h1>
				<p className="text-muted-foreground max-w-md text-sm">{state.message}</p>
				{process.env.NODE_ENV === "development" ? (
					<p className="text-muted-foreground max-w-md text-sm">
						Start it with <code>cargo run -p hornbill-server</code> (the web app looks
						for it at <code>HORNBILL_API_URL</code>, default http://localhost:3283), or
						set <code>NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true</code> to keep projects in
						this browser only.
					</p>
				) : (
					<p className="text-muted-foreground max-w-md text-sm">
						If you run this server, check that the Hornbill API is up.
					</p>
				)}
				<Button variant="outline" onClick={() => void refresh()}>
					Try again
				</Button>
			</main>
		);
	}
	if (state.phase === "loading" || redirect) {
		return (
			<main className="flex min-h-svh items-center justify-center">
				<Spinner />
			</main>
		);
	}
	return (
		<>
			{children}
			<SessionExpiredDialog />
		</>
	);
}

/**
 * The session ended mid-edit (expired, signed out elsewhere, password
 * reset). Sign in again in place so the open project isn't lost.
 */
function SessionExpiredDialog() {
	const { sessionExpired, user } = useAuth();
	return (
		<Dialog open={sessionExpired}>
			<DialogContent
				onInteractOutside={(event) => event.preventDefault()}
				onEscapeKeyDown={(event) => event.preventDefault()}
			>
				<DialogHeader>
					<DialogTitle>You’ve been signed out</DialogTitle>
					<DialogDescription>
						Sign in again to keep saving. Your open project stays as it is.
					</DialogDescription>
				</DialogHeader>
				<DialogBody>
					<SignInForm defaultEmail={user?.email} onSignedIn={() => undefined} />
				</DialogBody>
			</DialogContent>
		</Dialog>
	);
}
