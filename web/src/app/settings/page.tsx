"use client";

import Link from "next/link";
import {
	Breadcrumb,
	BreadcrumbItem,
	BreadcrumbLink,
	BreadcrumbList,
	BreadcrumbPage,
	BreadcrumbSeparator,
} from "@/components/ui/breadcrumb";
import { AccountMenu, useAuth } from "@/services/auth";
import { AccountSection } from "@/services/auth/components/settings/account-section";
import { ApiKeysSection } from "@/services/auth/components/settings/api-keys-section";
import { UsersSection } from "@/services/auth/components/settings/users-section";

export default function SettingsPage() {
	const { state, user, api } = useAuth();

	return (
		<div className="bg-background min-h-svh">
			<header className="flex h-16 items-center justify-between px-8 pt-2">
				<Breadcrumb>
					<BreadcrumbList>
						<BreadcrumbItem>
							<BreadcrumbLink asChild>
								<Link href="/projects">All projects</Link>
							</BreadcrumbLink>
						</BreadcrumbItem>
						<BreadcrumbSeparator />
						<BreadcrumbItem>
							<BreadcrumbPage className="font-medium">Settings</BreadcrumbPage>
						</BreadcrumbItem>
					</BreadcrumbList>
				</Breadcrumb>
				<AccountMenu />
			</header>
			<main className="mx-auto max-w-3xl space-y-6 px-8 py-6">
				{!api || !user || state.phase !== "ready" ? (
					<p className="text-muted-foreground text-sm">
						Accounts are only available when Hornbill runs with a server.
					</p>
				) : (
					<>
						<AccountSection api={api} user={user} isDev={state.status.mode === "dev"} />
						{state.status.mode === "local" && <ApiKeysSection api={api} />}
						{state.status.mode === "local" && user.isAdmin && (
							<UsersSection api={api} me={user} />
						)}
					</>
				)}
			</main>
		</div>
	);
}
