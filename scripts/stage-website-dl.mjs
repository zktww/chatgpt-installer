#!/usr/bin/env node
// Stage the verified published release assets into website/_dl/ during Vercel builds
// so pinned /dl/*?version=<published> downloads are served directly from Vercel Static
// Edge CDN with zero Serverless cold start, zero GitHub proxy latency, and native Range support.
import { createHash } from 'node:crypto';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { published } from './published-release.mjs';
import { verifyChecksumsSignature } from './sign-release.mjs';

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
  publicKeyHex,
} = {}) {
  if (!/^\d+\.\d+\.\d+$/.test(version)) {
    throw new Error(`Invalid release version: ${version}`);
  }
  const portable = 'chatgpt-installer.exe';
  const arm64Portable = 'chatgpt-installer-arm64.exe';
  const setup = `chatgpt-installer_${version}_x64-setup.exe`;
  const arm64Setup = `chatgpt-installer_${version}_arm64-setup.exe`;
  const sumsName = 'SHA256SUMS.txt';
  const sigName = 'SHA256SUMS.sig';
  const baseUrl = `https://github.com/${repo}/releases/download/v${version}`;

  const sumsBytes = await fetchWithRetry(`${baseUrl}/${sumsName}`, fetchImpl, 3, retryDelayMs);
  const sumsText = sumsBytes.toString('utf8');
  const initial = parseChecksums(sumsText, [portable, setup]);
  const hasArm64 = initial.has(arm64Portable) || initial.has(arm64Setup);
  const binaries = hasArm64 ? [portable, arm64Portable, setup, arm64Setup] : [portable, setup];
  const expected = hasArm64 ? parseChecksums(sumsText, binaries) : initial;

  const sigPromise = hasArm64
    ? fetchWithRetry(`${baseUrl}/${sigName}`, fetchImpl, 3, retryDelayMs)
    : Promise.resolve(null);
  const [downloadedBinaries, sigBytes] = await Promise.all([
    Promise.all(binaries.map((name) => fetchWithRetry(`${baseUrl}/${name}`, fetchImpl, 3, retryDelayMs))),
    sigPromise,
  ]);

  if (sigBytes !== null) {
    const sigText = sigBytes.toString('utf8');
    if (!verifyChecksumsSignature({ tag: `v${version}`, sumsText, sigText, publicKeyHex })) {
      throw new Error(`Invalid Ed25519 signature in ${sigName} for v${version}`);
    }
  }

  const verifiedEntries = binaries.map((name, idx) => [name, downloadedBinaries[idx]]);
  for (const [name, bytes] of verifiedEntries) {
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
  const files = { [sumsName]: sumsBytes.length };
  writeFileSync(join(targetDir, sumsName), sumsBytes);
  if (sigBytes !== null) {
    writeFileSync(join(targetDir, sigName), sigBytes);
    files[sigName] = sigBytes.length;
  }
  for (const [name, bytes] of verifiedEntries) {
    writeFileSync(join(targetDir, name), bytes);
    files[name] = bytes.length;
  }

  return {
    version,
    targetDir,
    files,
  };
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const result = await stageRelease();
  console.log(`Staged verified v${result.version} assets to ${result.targetDir}:`, result.files);
}
