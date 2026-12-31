import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import test from 'node:test';
import { publish, verifyBundle } from '../scripts/publish-release.mjs';
import {
  RELEASE_SIGNING_PUBLIC_KEYS_HEX,
  RELEASE_SIGNING_PUBLIC_KEY_HEX,
  generateEphemeralTestKeyPair,
  signChecksums,
  verifyChecksumsSignature,
} from '../scripts/sign-release.mjs';

const tag = 'v1.2.3';
const repo = 'owner/project';
const portableArm64 = 'chatgpt-installer-arm64.exe';
const portable = 'chatgpt-installer.exe';
const setupArm64 = 'chatgpt-installer_1.2.3_arm64-setup.exe';
const setup = 'chatgpt-installer_1.2.3_x64-setup.exe';
const sums = 'SHA256SUMS.txt';
const sig = 'SHA256SUMS.sig';
const binaries = [portableArm64, portable, setupArm64, setup];
const names = [...binaries, sums, sig];
const testKeys = generateEphemeralTestKeyPair();

function fixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'publish test '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const dir = join(root, 'dist-release');
  mkdirSync(dir);
  const get = name => readFileSync(join(dir, name));
  const put = (name, data) => writeFileSync(join(dir, name), data);
  put(portableArm64, Buffer.from([0xaa, 0x64, 1]));
  put(portable, Buffer.from([0, 0xff, 42]));
  put(setupArm64, 'fake arm64 setup');
  put(setup, 'fake setup');
  const rows = binaries.map(name => createHash('sha256').update(get(name)).digest('hex') + '  ' + name);
  const sumsContent = rows.join('\n') + '\n';
  put(sums, sumsContent);
  put(sig, signChecksums({ tag, sumsText: sumsContent, privateKeyPem: testKeys.privateKeyPem }));
  const writes = [];
  const remote = new Map(names.map(name => [name, get(name)]));
  const release = { tag_name: tag, draft: false, prerelease: false };
  const gh = (command, arg, ...args) => {
    if (command === 'api') {
      assert.equal(arg, 'repos/' + repo + '/releases?per_page=100');
      assert.deepEqual(args, ['--paginate', '--slurp']);
      const assets = [...remote.keys()].map(name => ({ name, state: 'uploaded' }));
      const page = remote.size ? [{ assets, ...release }] : [];
      return Buffer.from(JSON.stringify([[{ tag_name: 'v0.0.1' }], page]));
    }
    assert.equal(command, 'release');
    assert.equal(args[0], tag);
    assert.deepEqual(args.slice(-2), ['--repo', repo]);
    assert.ok(!args.includes('--clobber'));
    if (arg === 'download') {
      const name = args[2];
      assert.deepEqual(args.slice(1, -2), ['--pattern', name, '--output', '-']);
      return remote.get(name);
    }
    assert.ok(['upload', 'create'].includes(arg));
    writes.push([arg, ...args]);
    for (const file of args.slice(1, arg === 'create' ? 1 + names.length : 2)) {
      assert.ok(!remote.has(basename(file)), 'must never upload over an existing file');
      remote.set(basename(file), readFileSync(file));
    }
  };
  return {
    root,
    dir,
    put,
    remote,
    writes,
    rows,
    release,
    gh,
    run: (runGh = gh) => publish({ tag, repo, root, gh: runGh, publicKeyHex: testKeys.publicKeyHex }),
  };
}

test('new release verifies the tag and uses release notes or generated notes', t => {
  for (const withNotes of [true, false]) {
    const f = fixture(t);
    f.remote.clear();
    if (withNotes) {
      mkdirSync(join(f.root, 'docs'));
      writeFileSync(join(f.root, 'docs', 'release-notes-v1.2.3.md'), 'Release notes');
    }
    assert.equal(f.run(), 'created');
    assert.deepEqual([...f.remote.keys()], names);
    assert.equal(f.writes.length, 1);
    assert.ok(f.writes[0].includes('--verify-tag'));
    assert.ok(f.writes[0].includes(withNotes ? '--notes-file' : '--generate-notes'));
    assert.equal(f.run(), 'unchanged');
    assert.equal(f.writes.length, 1);
  }
});

test('repair adds missing files only and writes checksums last', t => {
  const f = fixture(t);
  f.remote.delete(sums);
  f.remote.delete(portable);
  f.remote.set('extra.txt', Buffer.from('unrelated asset'));
  assert.equal(f.run(), 'repaired');
  assert.deepEqual(f.writes.map(w => [w[0], basename(w[2])]), [['upload', portable], ['upload', sums]]);
  assert.equal(f.run(), 'unchanged');
  assert.equal(f.writes.length, 2);
});

test('a changed binary or checksum aborts before any missing file is uploaded', t => {
  for (const name of names) {
    const f = fixture(t);
    f.remote.delete(name === portable ? setup : portable);
    f.remote.set(name, Buffer.from('not the same'));
    assert.throws(() => f.run(), /different bytes/);
    assert.deepEqual(f.writes, []);
  }
});

test('local mismatches, malformed lists, forged signatures and duplicate entries abort before contacting GitHub', t => {
  for (const fault of ['mismatch', 'extra', 'duplicate', 'empty', 'bad-sig', 'wrong-key']) {
    const f = fixture(t);
    if (fault === 'mismatch') f.put(setup, 'changed');
    if (fault === 'extra') f.put('other.exe', 'unexpected');
    if (fault === 'duplicate') f.put(sums, f.rows[0] + '\n' + f.rows[0] + '\n' + f.rows[2] + '\n' + f.rows[3]);
    if (fault === 'empty') f.put(sums, '');
    if (fault === 'bad-sig') f.put(sig, 'untrusted comment: forged\ned25519:' + '0'.repeat(128) + '\n');
    if (fault === 'wrong-key') {
      assert.equal(RELEASE_SIGNING_PUBLIC_KEY_HEX.length, 64);
      assert.throws(() => verifyBundle(f.dir, tag), /Ed25519 signature/);
      continue;
    }
    assert.throws(() => f.run(() => assert.fail('unexpected call')), /SHA256SUMS|Expected portable/);
  }
  const sumsText = 'a'.repeat(64) + '  chatgpt-installer.exe\n';
  const signed = signChecksums({ tag: 'v1.11.0', sumsText, privateKeyPem: testKeys.privateKeyPem });
  assert.equal(verifyChecksumsSignature({ tag: 'v1.11.0', sumsText, sigText: signed, publicKeyHex: testKeys.publicKeyHex }), true);
  assert.equal(verifyChecksumsSignature({ tag: 'v1.11.1', sumsText, sigText: signed, publicKeyHex: testKeys.publicKeyHex }), false);
  const rotatedKeys = generateEphemeralTestKeyPair();
  assert.equal(verifyChecksumsSignature({
    tag: 'v1.11.0',
    sumsText,
    sigText: signed,
    publicKeysHex: [rotatedKeys.publicKeyHex, testKeys.publicKeyHex],
  }), true);
});

test('Rust self-updater, JS release signer and SECURITY.md keep identical Ed25519 public keys', () => {
  const rustSrc = readFileSync(new URL('../src-tauri/src/self_update.rs', import.meta.url), 'utf8');
  const block = rustSrc.match(/const RELEASE_SIGNING_PUBLIC_KEYS_HEX:\s*&\[&str\]\s*=\s*&\[([\s\S]*?)\];/);
  assert.ok(block, 'Missing RELEASE_SIGNING_PUBLIC_KEYS_HEX in src-tauri/src/self_update.rs');
  const rustKeys = [...block[1].matchAll(/"([0-9a-f]{64})"/g)].map(m => m[1]);
  assert.ok(rustKeys.length >= 1);
  assert.deepEqual(rustKeys, [...RELEASE_SIGNING_PUBLIC_KEYS_HEX]);
  const securityDoc = readFileSync(new URL('../SECURITY.md', import.meta.url), 'utf8');
  assert.ok(securityDoc.includes(RELEASE_SIGNING_PUBLIC_KEY_HEX), 'Document active public key in SECURITY.md');
});

test('network errors and ambiguous release state never trigger writes', t => {
  for (const issue of ['list', 'download', 'broken', 'draft', 'prerelease', 'incomplete']) {
    const f = fixture(t);
    f.remote.delete(portable);
    if (issue === 'draft' || issue === 'prerelease') f.release[issue] = true;
    if (issue === 'incomplete') f.release.assets = [{ name: setup, state: 'starter' }];
    assert.throws(() => f.run((cmd, ...args) => {
      if (issue === 'broken') return '[]';
      if ((issue === 'list' && cmd === 'api') || (issue === 'download' && args[0] === 'download')) {
        throw new Error('network failure');
      }
      return f.gh(cmd, ...args);
    }), /network failure|listing|published stable|incomplete/);
    assert.deepEqual(f.writes, []);
  }
});

test('a silent upload failure is detected on recheck', t => {
  const f = fixture(t);
  f.remote.delete(setup);
  assert.throws(() => f.run((...args) => args[1] === 'upload' ? undefined : f.gh(...args)), /verify all/);
});

test('verification entry point never publishes and checks the build version', t => {
  const f = fixture(t);
  const script = fileURLToPath(new URL('../scripts/publish-release.mjs', import.meta.url));
  const run = (...args) => spawnSync(process.execPath, [script, ...args], {
    cwd: f.root, encoding: 'utf8', env: { ...process.env, GH_TOKEN: '', GH_REPO: '', RELEASE_TAG: '' },
  });
  writeFileSync(join(f.root, 'package.json'), JSON.stringify({ version: '1.2.3' }));
  assert.equal(run('--verify-checksums-only').status, 0);
  // --verify-only requires the production public key, so ephemeral test keys must be rejected!
  assert.notEqual(run('--verify-only').status, 0);
  assert.match(run().stderr, /Specify --verify-only/);
  assert.match(run('--typo').stderr, /Specify --verify-only/);
  writeFileSync(join(f.root, 'package.json'), JSON.stringify({ version: '1.2.4' }));
  assert.match(run('--verify-checksums-only').stderr, /matching setup/);
});

test('a version bump leaves published metadata alone until the verified release is pinned', t => {
  const root = mkdtempSync(join(tmpdir(), 'published links '));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const pages = ['website/index.html', 'website/en/index.html'];
  mkdirSync(join(root, 'scripts'));
  mkdirSync(join(root, 'website/en'), { recursive: true });
  mkdirSync(join(root, 'src-tauri'));
  for (const path of ['scripts/sync-version.mjs', 'scripts/build-guides.mjs', 'scripts/guide-content.mjs',
    'scripts/published-release.json', 'scripts/published-release.mjs', 'website/llms.txt', 'src-tauri/tauri.conf.json',
    'src-tauri/Cargo.toml', 'package.json', ...pages]) {
    writeFileSync(join(root, path), readFileSync(new URL('../' + path, import.meta.url)));
  }
  const run = (...args) => {
    const result = spawnSync(process.execPath, ['scripts/sync-version.mjs', ...args], { cwd: root, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
  };
  const read = path => readFileSync(join(root, path), 'utf8');
  const stable = [...pages, 'website/llms.txt', 'scripts/published-release.json'];
  const before = stable.map(read);
  run('12.3.4');
  assert.deepEqual(stable.map(read), before);
  run('--published');
  assert.ok(read('website/llms.txt').includes('Current Version: v12.3.4'));
  assert.ok(read('website/en/guides/install/index.html').includes('Check the v12.3.4 release notes'));
  run('--published', '--signed');
  assert.ok(read('website/en/guides/smartscreen/index.html').includes('All four v12.3.4 helper EXEs are signed.'));
  run('--published', '--unsigned');
  assert.ok(read('website/guides/install/index.html').includes('v12.3.4 的四个助手 EXE 均未附带'));
  assert.ok(read('website/en/index.html').includes('All four v12.3.4 helper EXEs are unsigned.'));
  for (const page of pages) {
    const html = readFileSync(join(root, page), 'utf8');
    const links = [...html.matchAll(/(?:href="|data-copy="https:\/\/installer\.zktww\.cn)\/dl\/([^"]+)"/g)];
    assert.ok(links.length >= 8);
    assert.ok(links.every(([, path]) => path.endsWith('?version=12.3.4')));
    assert.ok(html.includes('/releases/download/v12.3.4/chatgpt-installer.exe'));
    assert.ok(html.includes('data-release-tag>v12.3.4'));
    assert.ok(html.includes('"softwareVersion": "12.3.4"'));
  }
});
