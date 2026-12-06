"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { toast } from "sonner";
import { Button } from "@/components/ui/button";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuLabel,
	DropdownMenuSeparator,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { errorMessage } from "../auth-api";
import { useAuth } from "../auth-provider";

export function initials({ name }: { name: string }): string {
	const parts = name.trim().split(/\s+/).filter(Boolean);
	const letters = parts.length > 1 ? [parts[0], parts[parts.length - 1]] : parts;
	return letters.map((part) => part.charAt(0).toUpperCase()).join("") || "?";
}

/** Avatar button with settings and sign-out. Hidden in local mode. */
export function AccountMenu() {
	const { state, user, signOut } = useAuth();
	const router = useRouter();
	if (!user || state.phase !== "ready") return null;
	const isDev = state.status.mode === "dev";

	const handleSignOut = async () => {
		try {
			await signOut();
			router.replace("/login");
		} catch (error) {
			toast.error("Couldn't sign out", { description: errorMessage({ error }) });
		}
	};

	return (
		<DropdownMenu>
			<DropdownMenuTrigger asChild>
				<Button
					variant="outline"
					size="icon"
					className="rounded-full text-xs font-semibold"
					aria-label="Account"
				>
					{initials({ name: user.displayName })}
				</Button>
			</DropdownMenuTrigger>
			<DropdownMenuContent align="end" className="w-56">
				<DropdownMenuLabel className="space-y-0.5">
					<div className="truncate text-sm font-medium">{user.displayName}</div>
					<div className="text-muted-foreground truncate text-xs font-normal">
						{user.email}
					</div>
				</DropdownMenuLabel>
				<DropdownMenuSeparator />
				<DropdownMenuItem asChild>
					<Link href="/settings">Settings</Link>
				</DropdownMenuItem>
				{!isDev && (
					<DropdownMenuItem onClick={() => void handleSignOut()}>
						Sign out
					</DropdownMenuItem>
				)}
			</DropdownMenuContent>
		</DropdownMenu>
	);
}
