import type { ReactNode } from "react";
import { AuthGate } from "@/services/auth";

export default function Layout({ children }: { children: ReactNode }) {
	return <AuthGate>{children}</AuthGate>;
}
