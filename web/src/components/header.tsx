"use client";

import Link from "next/link";
import Image from "next/image";
import { ArrowRight } from "lucide-react";
import { GithubIcon } from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { Button } from "./ui/button";
import { ThemeToggle } from "./theme-toggle";
import { DEFAULT_LOGO_URL, SITE_INFO } from "@/site/brand";
import { SOCIAL_LINKS } from "@/site/social";

export function Header() {
	return (
		<header className="bg-background shadow-background/85 sticky top-0 z-10 shadow-[0_30px_35px_15px_rgba(0,0,0,1)]">
			<div className="relative flex w-full items-center justify-between px-6 pt-4">
				<Link href="/" className="relative z-10 flex items-center gap-3">
					<Image
						src={DEFAULT_LOGO_URL}
						alt={`${SITE_INFO.title} logo`}
						width={32}
						height={32}
					/>
					<span className="text-lg font-bold">{SITE_INFO.title}</span>
				</Link>

				<div className="relative z-10 flex items-center gap-3">
					<Link
						href={SOCIAL_LINKS.github}
						target="_blank"
						rel="noopener noreferrer"
						className="hidden md:block"
					>
						<Button className="bg-background text-sm" variant="outline">
							<HugeiconsIcon icon={GithubIcon} className="size-4" />
							GitHub
						</Button>
					</Link>
					<Link href="/projects">
						<Button className="text-sm">
							Projects
							<ArrowRight className="size-4" />
						</Button>
					</Link>
					<ThemeToggle />
				</div>
			</div>
		</header>
	);
}
