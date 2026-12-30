#!/usr/bin/env node
// Ed25519 cryptographic signing and verification for release SHA256SUMS.txt manifests.
// Uses only Node.js built-in crypto so it can run inside isolated zero-dependency CI jobs.
import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

export const RELEASE_SIGNING_PUBLIC_KEYS_HEX = Object.freeze([
  '39e0af8878ffd3b63757b70ed601b475d6aa957ea80a499d0fac014c585c9923',
]);
export const RELEASE_SIGNING_PUBLIC_KEY_HEX = RELEASE_SIGNING_PUBLIC_KEYS_HEX[0];

const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

export function buildSignedMessage(tag, sumsText) {
  if (typeof tag !== 'string' || !/^v\d+\.\d+\.\d+$/.test(tag)) {
    throw new Error(`Invalid release tag for signature: ${tag}`);
  }
  if (typeof sumsText !== 'string' || sumsText.length === 0 || sumsText.length > 8192) {
    throw new Error('Invalid SHA256SUMS.txt content for signature');
  }
  const normalized = sumsText.replaceAll('\r\n', '\n');
  return Buffer.from(`chatgpt-installer-release-v1\n${tag}\n${normalized}`, 'utf8');
}

export function formatSignatureFile(tag, sigHex) {
  if (!/^[0-9a-fA-F]{128}$/.test(sigHex)) {
    throw new Error('Invalid 64-byte Ed25519 signature hex');
  }
  return `untrusted comment: chatgpt-installer release signature ${tag}\ned25519:${sigHex.toLowerCase()}\n`;
}

export function parseSignatureHex(sigText) {
  if (typeof sigText !== 'string' || sigText.length === 0 || sigText.length > 2048) {
    return null;
  }
  let found = null;
  for (const rawLine of sigText.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('untrusted comment:')) continue;
    const match = line.match(/^ed25519:([0-9a-fA-F]{128})$/);
    if (!match || found !== null) return null;
    found = match[1].toLowerCase();
  }
  return found;
}

export function signChecksums({ tag, sumsText, privateKeyPem }) {
  const key = createPrivateKey(privateKeyPem);
  const message = buildSignedMessage(tag, sumsText);
  const sig = sign(null, message, key);
  return formatSignatureFile(tag, sig.toString('hex'));
}

export function verifyChecksumsSignature({
  tag,
  sumsText,
  sigText,
  publicKeyHex,
  publicKeysHex = RELEASE_SIGNING_PUBLIC_KEYS_HEX,
}) {
  const keys = publicKeyHex !== undefined ? [publicKeyHex] : publicKeysHex;
  if (!Array.isArray(keys) || keys.length === 0) return false;
  const sigHex = parseSignatureHex(sigText);
  if (!sigHex) return false;
  let message;
  try {
    message = buildSignedMessage(tag, sumsText);
  } catch {
    return false;
  }
  const sigBuf = Buffer.from(sigHex, 'hex');
  for (const hex of keys) {
    if (typeof hex !== 'string' || !/^[0-9a-fA-F]{64}$/.test(hex)) continue;
    try {
      const spki = Buffer.concat([ED25519_SPKI_PREFIX, Buffer.from(hex, 'hex')]);
      const pubKey = createPublicKey({ key: spki, format: 'der', type: 'spki' });
      if (verify(null, message, pubKey, sigBuf)) return true;
    } catch {
      // Try next trusted key in rotation list.
    }
  }
  return false;
}

export function generateEphemeralTestKeyPair() {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  const spki = publicKey.export({ type: 'spki', format: 'der' });
  return {
    publicKeyHex: spki.subarray(12).toString('hex'),
    privateKeyPem: privateKey.export({ type: 'pkcs8', format: 'pem' }),
  };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const args = process.argv.slice(2);
  const getFlag = (name, fallback = null) => {
    const idx = args.indexOf(name);
    return idx >= 0 && idx + 1 < args.length ? args[idx + 1] : fallback;
  };
  const tag = getFlag('--tag', process.env.RELEASE_TAG);
  const dir = getFlag('--dir', 'dist-release');
  const forceEphemeral = args.includes('--ephemeral');
  if (!tag || !/^v\d+\.\d+\.\d+$/.test(tag)) {
    throw new Error('Specify --tag vX.Y.Z (or set RELEASE_TAG)');
  }
  const sumsPath = join(dir, 'SHA256SUMS.txt');
  const sigPath = join(dir, 'SHA256SUMS.sig');
  const sumsText = readFileSync(sumsPath, 'utf8');

  let privateKeyPem;
  let verifyOpts;
  if (forceEphemeral) {
    const ephemeral = generateEphemeralTestKeyPair();
    privateKeyPem = ephemeral.privateKeyPem;
    verifyOpts = { publicKeyHex: ephemeral.publicKeyHex };
    console.log('Notice: non-tag CI run (--ephemeral); signed with disposable keypair.');
  } else {
    privateKeyPem = (process.env.UPDATER_SIGNING_KEY || '').trim();
    if (!privateKeyPem) {
      throw new Error('Missing UPDATER_SIGNING_KEY secret required to sign official release manifest.');
    }
    verifyOpts = { publicKeysHex: RELEASE_SIGNING_PUBLIC_KEYS_HEX };
  }

  const sigText = signChecksums({ tag, sumsText, privateKeyPem });
  if (!verifyChecksumsSignature({ tag, sumsText, sigText, ...verifyOpts })) {
    throw new Error('Ed25519 signature verification failed against expected public key (check UPDATER_SIGNING_KEY).');
  }
  writeFileSync(sigPath, sigText, 'utf8');
  console.log(`Signed ${sumsPath} -> ${sigPath} for ${tag}.`);
}
