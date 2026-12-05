import type { MetadataRoute } from "next";

// Hornbill is self-hosted; instances should not be indexed by default.
export default function robots(): MetadataRoute.Robots {
	return {
		rules: {
			userAgent: "*",
			disallow: "/",
		},
	};
}
