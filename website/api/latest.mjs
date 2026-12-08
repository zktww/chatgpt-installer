const LATEST_RELEASE_URL = 'https://github.com/zktww/chatgpt-installer/releases/latest';

export async function GET(request) {
  try {
    const res = await fetch(LATEST_RELEASE_URL, {
      method: 'HEAD',
      redirect: 'manual',
      headers: { 'User-Agent': 'chatgpt-installer-site/1.0' },
      signal: request.signal,
    });
    const loc = res.headers.get('location') || '';
    const match = loc.match(/\/releases\/tag\/(v?([0-9]+\.[0-9]+\.[0-9]+))(?:[/?#]|$)/i);
    if (!match) {
      return Response.json({ error: 'Unable to resolve latest release' }, { status: 502 });
    }
    const rawTag = match[1];
    const version = match[2];
    const tag = rawTag.startsWith('v') || rawTag.startsWith('V') ? `v${version}` : rawTag;

    return Response.json(
      {
        version,
        tag,
        releaseUrl: `https://github.com/zktww/chatgpt-installer/releases/tag/${tag}`,
        portableUrl: '/dl/chatgpt-installer.exe',
        setupUrl: '/dl/chatgpt-installer-setup.exe',
      },
      {
        headers: {
          'Cache-Control': 'public, max-age=300, s-maxage=900, stale-while-revalidate=86400',
        },
      }
    );
  } catch (error) {
    console.error('[latest] lookup error:', error);
    return Response.json({ error: 'Upstream unavailable' }, { status: 502 });
  }
}
