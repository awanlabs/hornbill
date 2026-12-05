import type { NextConfig } from "next";
import { withBotId } from "botid/next/config";

const nextConfig: NextConfig = {
	compiler: {
		removeConsole: process.env.NODE_ENV === "production",
	},
	reactStrictMode: true,
	// Proxy the Hornbill API under the web origin, so the browser never makes
	// cross-origin requests (no CORS, and cookies will just work once auth
	// lands). Enabled when NEXT_PUBLIC_HORNBILL_API_URL is set.
	async rewrites() {
		const apiUrl = process.env.NEXT_PUBLIC_HORNBILL_API_URL;
		if (!apiUrl) return [];
		return [
			{
				source: "/hornbill-api/:path*",
				destination: `${apiUrl.replace(/\/+$/, "")}/:path*`,
			},
		];
	},
	productionBrowserSourceMaps: true,
	output: "standalone",
	images: {
		remotePatterns: [
			{
				protocol: "https",
				hostname: "plus.unsplash.com",
			},
			{
				protocol: "https",
				hostname: "images.unsplash.com",
			},
			{
				protocol: "https",
				hostname: "lh3.googleusercontent.com",
			},
			{
				protocol: "https",
				hostname: "avatars.githubusercontent.com",
			},
			{
				protocol: "https",
				hostname: "api.iconify.design",
			},
			{
				protocol: "https",
				hostname: "api.simplesvg.com",
			},
			{
				protocol: "https",
				hostname: "api.unisvg.com",
			},
			{
				protocol: "https",
				hostname: "cdn.brandfetch.io",
			},
		],
	},
};

export default withBotId(nextConfig);
