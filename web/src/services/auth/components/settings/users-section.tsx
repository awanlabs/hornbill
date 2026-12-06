"use client";

import { useCallback, useState, type FormEvent } from "react";
import { toast } from "sonner";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
	Dialog,
	DialogBody,
	DialogContent,
	DialogFooter,
	DialogHeader,
	DialogTitle,
} from "@/components/ui/dialog";
import {
	DropdownMenu,
	DropdownMenuContent,
	DropdownMenuItem,
	DropdownMenuSeparator,
	DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import {
	Table,
	TableBody,
	TableCell,
	TableHead,
	TableHeader,
	TableRow,
} from "@/components/ui/table";
import {
	errorMessage,
	type AuthApi,
	type UpdateUserRequest,
	type User,
} from "../../auth-api";
import { useReloadable } from "../../use-reloadable";
import { FormError } from "../auth-card";
import { SettingsSection } from "./section";

export function UsersSection({ api, me }: { api: AuthApi; me: User }) {
	const load = useCallback(() => api.listUsers(), [api]);
	const { data: users, error, reload } = useReloadable({ load });
	const [creating, setCreating] = useState(false);
	const [resetting, setResetting] = useState<User | null>(null);

	const update = async ({ user, changes }: { user: User; changes: UpdateUserRequest }) => {
		try {
			await api.updateUser({ id: user.id, changes });
			reload();
		} catch (caught) {
			toast.error("Couldn't update the user", {
				description: errorMessage({ error: caught }),
			});
		}
	};

	const remove = async ({ user }: { user: User }) => {
		const question = `Delete ${user.displayName} (${user.email})? Their projects and media are deleted too. This can't be undone.`;
		if (!window.confirm(question)) return;
		try {
			await api.deleteUser({ id: user.id });
			reload();
		} catch (caught) {
			toast.error("Couldn't delete the user", {
				description: errorMessage({ error: caught }),
			});
		}
	};

	return (
		<SettingsSection
			title="Users"
			description="Everyone who can sign in to this server. There's no public sign-up: add people here."
			action={<Button onClick={() => setCreating(true)}>Add user</Button>}
		>
			<FormError message={error} />
			{users && (
				<Table>
					<TableHeader>
						<TableRow>
							<TableHead>Name</TableHead>
							<TableHead>Email</TableHead>
							<TableHead />
							<TableHead />
						</TableRow>
					</TableHeader>
					<TableBody>
						{users.map((user) => {
							const isMe = user.id === me.id;
							return (
								<TableRow key={user.id}>
									<TableCell>
										{user.displayName}
										{isMe && <span className="text-muted-foreground"> (you)</span>}
									</TableCell>
									<TableCell>{user.email}</TableCell>
									<TableCell className="space-x-1">
										{user.isAdmin && <Badge variant="secondary">Admin</Badge>}
										{user.disabled && <Badge variant="destructive">Disabled</Badge>}
									</TableCell>
									<TableCell className="text-right">
										<DropdownMenu>
											<DropdownMenuTrigger asChild>
												<Button variant="ghost" size="sm" aria-label={`Manage ${user.displayName}`}>
													Manage
												</Button>
											</DropdownMenuTrigger>
											<DropdownMenuContent align="end">
												<DropdownMenuItem onClick={() => setResetting(user)}>
													Reset password
												</DropdownMenuItem>
												{!isMe && (
													<>
														<DropdownMenuItem
															onClick={() =>
																void update({ user, changes: { isAdmin: !user.isAdmin } })
															}
														>
															{user.isAdmin ? "Remove admin" : "Make admin"}
														</DropdownMenuItem>
														<DropdownMenuItem
															onClick={() =>
																void update({ user, changes: { disabled: !user.disabled } })
															}
														>
															{user.disabled ? "Enable" : "Disable"}
														</DropdownMenuItem>
														<DropdownMenuSeparator />
														<DropdownMenuItem
															variant="destructive"
															onClick={() => void remove({ user })}
														>
															Delete
														</DropdownMenuItem>
													</>
												)}
											</DropdownMenuContent>
										</DropdownMenu>
									</TableCell>
								</TableRow>
							);
						})}
					</TableBody>
				</Table>
			)}
			<CreateUserDialog
				api={api}
				open={creating}
				onOpenChange={setCreating}
				onCreated={reload}
			/>
			<ResetPasswordDialog
				api={api}
				user={resetting}
				onClose={() => setResetting(null)}
			/>
		</SettingsSection>
	);
}

function CreateUserDialog({
	api,
	open,
	onOpenChange,
	onCreated,
}: {
	api: AuthApi;
	open: boolean;
	onOpenChange: (open: boolean) => void;
	onCreated: () => void;
}) {
	const [displayName, setDisplayName] = useState("");
	const [email, setEmail] = useState("");
	const [password, setPassword] = useState("");
	const [isAdmin, setIsAdmin] = useState(false);
	const [pending, setPending] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const reset = () => {
		setDisplayName("");
		setEmail("");
		setPassword("");
		setIsAdmin(false);
		setError(null);
	};

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		setPending(true);
		setError(null);
		try {
			await api.createUser({ user: { displayName, email, password, isAdmin } });
			toast.success(`Added ${displayName.trim()}`, {
				description: "Share the password with them; they can change it in Settings.",
			});
			reset();
			onOpenChange(false);
			onCreated();
		} catch (caught) {
			setError(errorMessage({ error: caught }));
		} finally {
			setPending(false);
		}
	};

	return (
		<Dialog open={open} onOpenChange={onOpenChange}>
			<DialogContent>
				<form onSubmit={handleSubmit}>
					<DialogHeader>
						<DialogTitle>Add user</DialogTitle>
					</DialogHeader>
					<DialogBody className="space-y-3">
						<div className="space-y-2">
							<Label htmlFor="new-user-name">Name</Label>
							<Input
								id="new-user-name"
								required
								maxLength={100}
								value={displayName}
								onChange={(event) => setDisplayName(event.target.value)}
							/>
						</div>
						<div className="space-y-2">
							<Label htmlFor="new-user-email">Email</Label>
							<Input
								id="new-user-email"
								type="email"
								required
								value={email}
								onChange={(event) => setEmail(event.target.value)}
							/>
						</div>
						<div className="space-y-2">
							<Label htmlFor="new-user-password">Initial password</Label>
							<Input
								id="new-user-password"
								type="password"
								autoComplete="new-password"
								required
								minLength={8}
								value={password}
								onChange={(event) => setPassword(event.target.value)}
							/>
						</div>
						<div className="flex items-center gap-2">
							<Switch id="new-user-admin" checked={isAdmin} onCheckedChange={setIsAdmin} />
							<Label htmlFor="new-user-admin">Admin (can manage users)</Label>
						</div>
						<FormError message={error} />
					</DialogBody>
					<DialogFooter>
						<Button type="button" variant="outline" onClick={() => onOpenChange(false)}>
							Cancel
						</Button>
						<Button type="submit" disabled={pending}>
							{pending ? "Adding…" : "Add user"}
						</Button>
					</DialogFooter>
				</form>
			</DialogContent>
		</Dialog>
	);
}

function ResetPasswordDialog({
	api,
	user,
	onClose,
}: {
	api: AuthApi;
	user: User | null;
	onClose: () => void;
}) {
	const [password, setPassword] = useState("");
	const [pending, setPending] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const close = () => {
		setPassword("");
		setError(null);
		onClose();
	};

	const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
		event.preventDefault();
		if (!user) return;
		setPending(true);
		setError(null);
		try {
			await api.updateUser({ id: user.id, changes: { password } });
			toast.success(`Password reset for ${user.displayName}`, {
				description: "They've been signed out everywhere.",
			});
			close();
		} catch (caught) {
			setError(errorMessage({ error: caught }));
		} finally {
			setPending(false);
		}
	};

	return (
		<Dialog open={user !== null} onOpenChange={(open) => !open && close()}>
			<DialogContent>
				<form onSubmit={handleSubmit}>
					<DialogHeader>
						<DialogTitle>Reset password for {user?.displayName}</DialogTitle>
					</DialogHeader>
					<DialogBody className="space-y-3">
						<div className="space-y-2">
							<Label htmlFor="reset-password">New password</Label>
							<Input
								id="reset-password"
								type="password"
								autoComplete="new-password"
								required
								minLength={8}
								value={password}
								onChange={(event) => setPassword(event.target.value)}
							/>
						</div>
						<FormError message={error} />
					</DialogBody>
					<DialogFooter>
						<Button type="button" variant="outline" onClick={close}>
							Cancel
						</Button>
						<Button type="submit" disabled={pending}>
							{pending ? "Saving…" : "Reset password"}
						</Button>
					</DialogFooter>
				</form>
			</DialogContent>
		</Dialog>
	);
}
