#!/usr/bin/env node
// Stage the verified published release assets into website/_dl/ during Vercel builds
// so pinned /dl/*?version=<published> downloads are served directly from Vercel Static
// Edge CDN with zero Serverless cold start, zero GitHub proxy latency, and native Range support.
import { createHash } from 'node:crypto';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { published } from './published-release.mjs';

const REPO = 'zktww/chatgpt-installer';

export function parseChecksums(text, expectedFiles) {
  if (typeof text !== 'string' || text.length === 0 || text.length > 8192) {
    throw new Error('Invalid SHA256SUMS.txt size');
  }
  const map = new Map();
  for (const rawLine of text.split(/\r?\n/)) {
    if (!rawLine) continue;
    const sep = rawLine.indexOf('  ');
    if (sep !== 64) {
      throw new Error(`Malformed SHA256SUMS.txt line: ${rawLine}`);
    }
    const hash = rawLine.slice(0, 64);
    const name = rawLine.slice(66);
    if (!/^[0-9a-fA-F]{64}$/.test(hash) || !name || name !== name.trim()) {
      throw new Error(`Invalid digest or filename in SHA256SUMS.txt: ${rawLine}`);
    }
    const lowerName = name.toLowerCase();
    for (const existing of map.keys()) {
      if (existing.toLowerCase() === lowerName) {
        throw new Error(`Duplicate entry in SHA256SUMS.txt: ${name}`);
      }
    }
    map.set(name, hash.toLowerCase());
  }
  for (const file of expectedFiles) {
    if (!map.has(file)) {
      throw new Error(`Missing ${file} in SHA256SUMS.txt`);
    }
  }
  return map;
}

async function fetchWithRetry(url, fetchImpl, retries = 3, retryDelayMs = 600) {
  let lastError;
  for (let attempt = 0; attempt < retries; attempt += 1) {
    try {
      const res = await fetchImpl(url, {
        redirect: 'follow',
        headers: { 'User-Agent': 'chatgpt-installer-vercel-build/1.0' },
        signal: AbortSignal.timeout(45_000),
      });
      if (res.ok) {
        return Buffer.from(await res.arrayBuffer());
      }
      lastError = new Error(`HTTP ${res.status} fetching ${url}`);
      if (res.status >= 400 && res.status < 500 && res.status !== 429) {
        throw lastError;
      }
    } catch (err) {
      lastError = err;
      if (attempt + 1 < retries && retryDelayMs > 0) {
        await new Promise((r) => setTimeout(r, retryDelayMs * (attempt + 1)));
      }
    }
  }
  throw lastError;
}

export async function stageRelease({
  version = published.version,
  baseDir = fileURLToPath(new URL('../website/_dl', import.meta.url)),
  repo = REPO,
  fetchImpl = globalThis.fetch,
  retryDelayMs = 600,
} = {}) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(`Invalid release version: ${version}`);
  }
  const portable = 'chatgpt-installer.exe';
  const setup = `chatgpt-installer_${version}_x64-setup.exe`;
  const sumsName = 'SHA256SUMS.txt';
  const baseUrl = `https://github.com/${repo}/releases/download/v${version}`;

  const sumsBytes = await fetchWithRetry(`${baseUrl}/${sumsName}`, fetchImpl, 3, retryDelayMs);
  const sumsText = sumsBytes.toString('utf8');
  const expected = parseChecksums(sumsText, [portable, setup]);

  const [portableBytes, setupBytes] = await Promise.all([
    fetchWithRetry(`${baseUrl}/${portable}`, fetchImpl, 3, retryDelayMs),
    fetchWithRetry(`${baseUrl}/${setup}`, fetchImpl, 3, retryDelayMs),
  ]);

  for (const [name, bytes] of [[portable, portableBytes], [setup, setupBytes]]) {
    if (bytes.length === 0) {
      throw new Error(`Empty binary downloaded for ${name}`);
    }
    const actual = createHash('sha256').update(bytes).digest('hex');
    const want = expected.get(name);
    if (actual !== want) {
      throw new Error(`SHA-256 mismatch for ${name}: expected ${want}, got ${actual}`);
    }
  }

  rmSync(baseDir, { recursive: true, force: true });
  const targetDir = join(baseDir, `v${version}`);
  mkdirSync(targetDir, { recursive: true });
  writeFileSync(join(targetDir, sumsName), sumsBytes);
  writeFileSync(join(targetDir, portable), portableBytes);
  writeFileSync(join(targetDir, setup), setupBytes);

  return {
    version,
    targetDir,
    files: {
      [sumsName]: sumsBytes.length,
      [portable]: portableBytes.length,
      [setup]: setupBytes.length,
    },
  };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const result = await stageRelease();
  console.log(`Staged verified v${result.version} assets to ${result.targetDir}:`, result.files);
}
