export const SITE_URL =
	process.env.NEXT_PUBLIC_SITE_URL ?? "http://localhost:3000";

export const SITE_INFO = {
	title: "Hornbill",
	description:
		"A friendly, self-hosted video editor. Upload clips, trim, caption, export.",
	url: SITE_URL,
	openGraphImage: "/open-graph/default.png",
	twitterImage: "/open-graph/default.png",
	favicon: "/favicon.ico",
};

export const DEFAULT_LOGO_URL = "/logos/hornbill/logo-512.png";
