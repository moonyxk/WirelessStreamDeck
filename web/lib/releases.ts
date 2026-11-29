export interface ReleaseAsset {
  name: string;
  size: number;
  url: string;
}

export interface ReleaseInfo {
  name: string | null;
  tag: string;
  published_at: string;
  assets: ReleaseAsset[];
}

interface GitHubRelease {
  name: string | null;
  tag_name: string;
  published_at: string;
  assets: Array<{
    name: string;
    size: number;
    browser_download_url: string;
  }>;
}

export async function getLatestRelease(): Promise<ReleaseInfo | null> {
  const headers: Record<string, string> = {
    Accept: "application/vnd.github+json",
    "User-Agent": "WirelessStreamDeck-Web",
  };
  if (process.env.GITHUB_TOKEN) {
    headers.Authorization = `Bearer ${process.env.GITHUB_TOKEN}`;
  }

  const response = await fetch(
    "https://api.github.com/repos/moonyxk/WirelessStreamDeck/releases/latest",
    {
      headers,
      next: { revalidate: 600 },
    },
  );
  if (!response.ok) {
    return null;
  }

  const release = (await response.json()) as GitHubRelease;
  return {
    name: release.name,
    tag: release.tag_name,
    published_at: release.published_at,
    assets: release.assets.map((asset) => ({
      name: asset.name,
      size: asset.size,
      url: asset.browser_download_url,
    })),
  };
}
