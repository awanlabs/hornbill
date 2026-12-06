import Image from "next/image";
import type { ReactNode } from "react";
import { DEFAULT_LOGO_URL } from "@/site/brand";

/** Centered card used by the sign-in and setup screens. */
export function AuthCard({
	title,
	description,
	children,
}: {
	title: string;
	description?: string;
	children: ReactNode;
}) {
	return (
		<main className="bg-background flex min-h-svh items-center justify-center px-4">
			<div className="w-full max-w-sm space-y-6">
				<div className="flex flex-col items-center gap-3 text-center">
					<Image src={DEFAULT_LOGO_URL} alt="Hornbill" width={48} height={48} />
					<h1 className="text-xl font-semibold">{title}</h1>
					{description && (
						<p className="text-muted-foreground text-sm">{description}</p>
					)}
				</div>
				{children}
			</div>
		</main>
	);
}

export function FormError({ message }: { message: string | null }) {
	if (!message) return null;
	return (
		<p role="alert" className="text-destructive text-sm">
			{message}
		</p>
	);
}
