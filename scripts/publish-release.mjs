// Run in the isolated release job with Node built-ins and gh only. Never run the EXEs.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, lstatSync, readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { RELEASE_SIGNING_PUBLIC_KEY_HEX, verifyChecksumsSignature } from './sign-release.mjs';

const manifest = 'SHA256SUMS.txt';
const signatureFile = 'SHA256SUMS.sig';
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');

export function verifyBundle(
  dir,
  tag,
  { publicKeyHex = RELEASE_SIGNING_PUBLIC_KEY_HEX, requireSignature = true } = {},
) {
  if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error('Expected vX.Y.Z');
  const ver = tag.slice(1);
  const binaries = [
    'chatgpt-installer-arm64.exe',
    'chatgpt-installer.exe',
    'chatgpt-installer_' + ver + '_arm64-setup.exe',
    'chatgpt-installer_' + ver + '_x64-setup.exe',
  ];
  const files = [...binaries, manifest, signatureFile];
  const entries = readdirSync(dir);
  if (entries.length !== files.length || !files.every(name => entries.includes(name))) {
    throw new Error('Expected portable, matching setup and checksums for ' + tag);
  }
  const hashes = new Map();
  let sumsText = '';
  let sigText = '';
  let lines;
  for (const name of files) {
    const path = join(dir, name);
    const info = lstatSync(path);
    if (!info.isFile() || !info.size) throw new Error('Missing regular non-empty file: ' + name);
    const bytes = readFileSync(path);
    hashes.set(name, sha256(bytes));
    if (name === manifest) {
      sumsText = bytes.toString('utf8');
      lines = sumsText.replace(/\r?\n$/, '').split(/\r?\n/);
    } else if (name === signatureFile) {
      sigText = bytes.toString('utf8');
    }
  }
  if (lines.length !== binaries.length ||
      !binaries.every(name => lines.includes(hashes.get(name) + '  ' + name))) {
    throw new Error('SHA256SUMS.txt must match all 4 installer binaries exactly');
  }
  if (requireSignature && !verifyChecksumsSignature({ tag, sumsText, sigText, publicKeyHex })) {
    throw new Error('SHA256SUMS.sig Ed25519 signature verification failed for ' + tag);
  }
  return hashes;
}

export function publish({ tag, repo, root = '.', gh, publicKeyHex = RELEASE_SIGNING_PUBLIC_KEY_HEX }) {
  if (!/^[\w.-]+\/[\w.-]+$/.test(repo)) {
    throw new Error('Expected owner/repository');
  }
  const dir = join(root, 'dist-release');
  const hashes = verifyBundle(dir, tag, { publicKeyHex, requireSignature: true });
  const release = (verb, ...args) => gh('release', verb, tag, ...args, '--repo', repo);

  function inspect() {
    // Only a successful, complete listing can establish absence. API failures must propagate.
    const pages = JSON.parse(gh('api', 'repos/' + repo + '/releases?per_page=100', '--paginate', '--slurp'));
    if (!Array.isArray(pages) || !pages.length || !pages.every(Array.isArray) ||
        pages.flat().some(r => typeof r?.tag_name !== 'string')) {
      throw new Error('Invalid GitHub release listing');
    }
    const matches = pages.flat().filter(r => r.tag_name === tag);
    if (!matches.length) return null;
    const [current] = matches;
    if (matches.length !== 1 || current.draft !== false || current.prerelease !== false ||
        !Array.isArray(current.assets) || current.assets.some(a => typeof a?.name !== 'string')) {
      throw new Error('Expected one published stable release for ' + tag);
    }
    const missing = [];
    for (const [name, expected] of hashes) {
      const assets = current.assets.filter(a => a.name.toLowerCase() === name.toLowerCase());
      if (!assets.length) {
        missing.push(join(dir, name));
        continue;
      }
      if (assets.length !== 1 || assets[0].name !== name || assets[0].state !== 'uploaded') {
        throw new Error('Ambiguous or incomplete release asset: ' + name);
      }
      const bytes = release('download', '--pattern', name, '--output', '-');
      if (sha256(bytes) !== expected) {
        throw new Error(tag + ' already contains different bytes for ' + name + '. Publish a new version.');
      }
    }
    return missing;
  }

  const missing = inspect();
  if (!missing) {
    const notes = join(root, 'docs', 'release-notes-' + tag + '.md');
    const info = existsSync(notes) ? lstatSync(notes) : undefined;
    if (info && !info.isFile()) throw new Error('Release notes must be a regular file');
    const flags = info?.size ? ['--notes-file', notes] : ['--generate-notes'];
    release('create', ...Array.from(hashes.keys(), name => join(dir, name)),
      '--verify-tag', '--title', tag, ...flags);
  } else if (missing.length) {
    // Check every collision before writing. Upload the manifest last and never overwrite.
    for (const file of missing) release('upload', file);
  } else {
    return 'unchanged';
  }
  if (inspect()?.length !== 0) throw new Error('Could not verify all published files for ' + tag);
  return missing ? 'repaired' : 'created';
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3 ||
      !['--verify-only', '--verify-checksums-only', '--publish'].includes(process.argv[2])) {
    throw new Error('Specify --verify-only or --publish');
  }
  if (process.argv[2] === '--verify-only' || process.argv[2] === '--verify-checksums-only') {
    const { version } = JSON.parse(readFileSync('package.json', 'utf8'));
    verifyBundle('dist-release', 'v' + version, {
      requireSignature: process.argv[2] === '--verify-only',
    });
    console.log('Verified checksums and release bundle for v' + version + '.');
    process.exit(0);
  }
  const gh = (...args) => execFileSync('gh', args, { maxBuffer: 32 * 1024 ** 2, timeout: 120_000 });
  const tag = process.env.RELEASE_TAG;
  console.log(tag, publish({ tag, repo: process.env.GH_REPO, gh }));
}
