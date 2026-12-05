import Link from "next/link";
import { FaGithub } from "react-icons/fa6";
import Image from "next/image";
import { DEFAULT_LOGO_URL, SITE_INFO } from "@/site/brand";
import { SOCIAL_LINKS, UPSTREAM_CREDIT } from "@/site/social";

export function Footer() {
	return (
		<footer className="bg-background border-t">
			<div className="mx-auto flex max-w-5xl flex-col gap-6 px-8 py-10 md:flex-row md:items-start md:justify-between">
				<div className="max-w-sm">
					<div className="mb-4 flex items-center gap-2">
						<Image
							src={DEFAULT_LOGO_URL}
							alt={SITE_INFO.title}
							width={24}
							height={24}
						/>
						<span className="text-lg font-bold">{SITE_INFO.title}</span>
					</div>
					<p className="text-muted-foreground text-sm">
						{SITE_INFO.description}
					</p>
				</div>

				<div className="text-muted-foreground flex flex-col gap-2 text-sm md:items-end">
					<Link
						href={SOCIAL_LINKS.github}
						className="hover:text-foreground flex items-center gap-2 transition-colors"
						target="_blank"
						rel="noopener noreferrer"
					>
						<FaGithub className="size-4" />
						Source code
					</Link>
					<span>
						Forked from{" "}
						<Link
							href={UPSTREAM_CREDIT.url}
							className="hover:text-foreground underline transition-colors"
							target="_blank"
							rel="noopener noreferrer"
						>
							{UPSTREAM_CREDIT.name}
						</Link>{" "}
						({UPSTREAM_CREDIT.license})
					</span>
					<span>
						© {new Date().getFullYear()} The {SITE_INFO.title} Authors.
						Apache-2.0.
					</span>
				</div>
			</div>
		</footer>
	);
}
