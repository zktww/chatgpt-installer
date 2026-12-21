import { createHash } from 'node:crypto';

// The Actions secret determines the root filename. Never echo arbitrary filenames.
const digest = '0e053bb5022c0d623fa62336491895eebceb903077c4f51575e2807d430030e8';

export function GET(request) {
  const keys = new URL(request.url).searchParams.getAll('key');
  const [key] = keys;
  if (keys.length !== 1 || !/^[a-f0-9]{32}$/.test(key) ||
      createHash('sha256').update(key).digest('hex') !== digest) {
    return new Response(null, { status: 404 });
  }
  return new Response(request.method === 'HEAD' ? null : key, {
    headers: { 'Content-Type': 'text/plain; charset=utf-8', 'Cache-Control': 'no-store' },
  });
}

export const HEAD = GET;
