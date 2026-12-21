#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const pkgPath = path.join(root, 'package.json');
const pkg = JSON.parse(fs.readFileSync(pkgPath, 'utf8'));
// The site may deploy before the release job finishes. Only pin the fallback
// after publication, independently of the normal version bump.
const published = process.argv[2] === '--published';
const nextVer = ((published ? pkg.version : process.argv[2]) || pkg.version).trim().replace(/^v/i, '');

if (!/^\d+\.\d+\.\d+$/.test(nextVer)) {
  console.error(`Invalid version "${nextVer}" (expected x.y.z)`);
  process.exit(1);
}

if (published) {
  for (const rel of ['website/index.html', 'website/en/index.html']) {
    const file = path.join(root, rel);
    const html = fs.readFileSync(file, 'utf8')
      .replace(/(\/dl\/[\w.-]+\?version=)\d+\.\d+\.\d+(?=")/g, `$1${nextVer}`)
      .replace(/(data-github-portable href="[^"]+\/download\/v)\d+\.\d+\.\d+\//g, `$1${nextVer}/`);
    fs.writeFileSync(file, html);
  }
  console.log(`Pinned fallback downloads to published v${nextVer}`);
  process.exit(0);
}

// 1. package.json & package-lock.json
if (pkg.version !== nextVer) {
  pkg.version = nextVer;
  fs.writeFileSync(pkgPath, `${JSON.stringify(pkg, null, 2)}\n`);
}
const pkgLockPath = path.join(root, 'package-lock.json');
if (fs.existsSync(pkgLockPath)) {
  const pkgLock = JSON.parse(fs.readFileSync(pkgLockPath, 'utf8'));
  pkgLock.version = nextVer;
  if (pkgLock.packages && pkgLock.packages['']) {
    pkgLock.packages[''].version = nextVer;
  }
  fs.writeFileSync(pkgLockPath, `${JSON.stringify(pkgLock, null, 2)}\n`);
}

// 2. src-tauri/tauri.conf.json
const tauriConfPath = path.join(root, 'src-tauri/tauri.conf.json');
const tauriConf = JSON.parse(fs.readFileSync(tauriConfPath, 'utf8'));
tauriConf.version = nextVer;
fs.writeFileSync(tauriConfPath, `${JSON.stringify(tauriConf, null, 2)}\n`);

// 3. src-tauri/Cargo.toml & src-tauri/Cargo.lock
const cargoPath = path.join(root, 'src-tauri/Cargo.toml');
const cargo = fs.readFileSync(cargoPath, 'utf8').replace(
  /^version\s*=\s*"[0-9]+\.[0-9]+\.[0-9]+"/m,
  `version = "${nextVer}"`
);
fs.writeFileSync(cargoPath, cargo);

const cargoLockPath = path.join(root, 'src-tauri/Cargo.lock');
if (fs.existsSync(cargoLockPath)) {
  const cargoLock = fs.readFileSync(cargoLockPath, 'utf8').replace(
    /(\[\[package\]\]\r?\nname = "chatgpt-installer"\r?\nversion = ")[0-9]+\.[0-9]+\.[0-9]+(")/,
    `$1${nextVer}$2`
  );
  fs.writeFileSync(cargoLockPath, cargoLock);
}

// 4. website/index.html, website/en/index.html, website/llms.txt
for (const rel of ['website/index.html', 'website/en/index.html']) {
  const p = path.join(root, rel);
  let html = fs.readFileSync(p, 'utf8');
  html = html.replace(/"softwareVersion":\s*"[0-9]+\.[0-9]+\.[0-9]+"/g, `"softwareVersion": "${nextVer}"`);
  html = html.replace(/(<b[^>]*data-release-tag[^>]*>)v[0-9]+\.[0-9]+\.[0-9]+(<\/b>)/g, `$1v${nextVer}$2`);
  html = html.replace(/(<span[^>]*data-release-tag[^>]*>)v[0-9]+\.[0-9]+\.[0-9]+(<\/span>)/g, `$1v${nextVer}$2`);
  fs.writeFileSync(p, html);
}

const llmsPath = path.join(root, 'website/llms.txt');
const llms = fs.readFileSync(llmsPath, 'utf8').replace(
  /^- Current Version:\s*v[0-9]+\.[0-9]+\.[0-9]+/m,
  `- Current Version: v${nextVer}`
);
fs.writeFileSync(llmsPath, llms);

for (const docName of ['README.md', 'README_EN.md']) {
  const docPath = path.join(root, docName);
  if (fs.existsSync(docPath)) {
    const doc = fs.readFileSync(docPath, 'utf8').replace(
      /https:\/\/img\.shields\.io\/badge\/release-v[0-9]+\.[0-9]+\.[0-9]+-0f8f6e/g,
      `https://img.shields.io/badge/release-v${nextVer}-0f8f6e`
    );
    fs.writeFileSync(docPath, doc);
  }
}

const secPath = path.join(root, 'SECURITY.md');
if (fs.existsSync(secPath)) {
  const [maj, min] = nextVer.split('.');
  let sec = fs.readFileSync(secPath, 'utf8');
  sec = sec.replace(/\| `[0-9]+\.[0-9]+\.x`/g, `| \`${maj}.${min}.x\``);
  sec = sec.replace(/\| `< [0-9]+\.[0-9]+\.0`/g, `| \`< ${maj}.${min}.0\``);
  fs.writeFileSync(secPath, sec);
}

console.log(`Synced version v${nextVer} across package.json, lockfiles, tauri.conf.json, Cargo.toml, docs, and website/`);
