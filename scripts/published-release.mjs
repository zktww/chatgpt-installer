import { readFileSync } from 'node:fs';

// Production metadata is advanced only after GitHub has the verified assets.
export const published = JSON.parse(readFileSync(new URL('./published-release.json', import.meta.url), 'utf8'));
const { version, signature } = published;
if (!/^\d+\.\d+\.\d+$/.test(version) || !['signed', 'unsigned', 'unknown'].includes(signature)) {
  throw new Error('Invalid published release metadata');
}

// Native Windows ARM64 binaries and Ed25519 SHA256SUMS.sig ship starting in v1.11.0.
export function releaseHasArm64(ver) {
  const match = String(ver || '').trim().replace(/^v/i, '').match(/^(\d+)\.(\d+)\.\d+$/);
  if (!match) return false;
  const maj = Number(match[1]);
  const min = Number(match[2]);
  return maj > 1 || (maj === 1 && min >= 11);
}

const countZh = releaseHasArm64(version) ? '四个' : '两个';
const countEn = releaseHasArm64(version) ? 'All four' : 'Both';
export const signing = {
  unsigned: { zh: `v${version} 的${countZh}助手 EXE 均未附带 Windows 发布者签名。`, en: `${countEn} v${version} helper EXEs are unsigned.` },
  signed: { zh: `v${version} 的${countZh}助手 EXE 均已签名，请核对发布者。`, en: `${countEn} v${version} helper EXEs are signed. Verify the publisher.` },
  unknown: { zh: `请查阅 v${version} 发布说明，核对助手 EXE 的签名状态。`, en: `Check the v${version} release notes for the signing status of the helper EXEs.` },
}[signature];

export const policySigning = {
  unsigned: {
    zh: `（证书签发配置中；当前 v${version} 产物尚未附带 Windows 发布者签名，可通过 SHA256SUMS.txt 与 GitHub 构建溯源证明核验）`,
    en: ` (pending certificate provisioning; v${version} binaries are unsigned and accompanied by SHA256SUMS.txt and GitHub Artifact Attestations)`,
  },
  signed: {
    zh: `（当前 v${version} 产物已附带 Windows 发布者签名，并同步提供 SHA256SUMS.txt 与 GitHub 构建溯源证明）`,
    en: ` (v${version} binaries are signed and accompanied by SHA256SUMS.txt and GitHub Artifact Attestations)`,
  },
  unknown: {
    zh: `（请查阅 v${version} 发布说明核对签名状态；产物同步提供 SHA256SUMS.txt 与 GitHub 构建溯源证明）`,
    en: ` (see the v${version} release notes for binary signing status; accompanied by SHA256SUMS.txt and GitHub Artifact Attestations)`,
  },
}[signature];

export function pinHome(html, lang) {
  const prefix = lang === 'zh'
    ? /(?:v[\d.]+ 的(?:两个|四个)助手 EXE [^。]+。|请查阅 v[\d.]+ 发布说明，核对助手 EXE 的签名状态。)(?=如遇 SmartScreen)/g
    : /(?:(?:Both|All four) v[\d.]+ helper EXEs are (?:unsigned\.|signed\. Verify the publisher\.)|Check the v[\d.]+ release notes for the signing status of (?:both|the) helper EXEs\.)(?= If SmartScreen)/g;
  const footerPolicy = lang === 'zh'
    ? /(?<=SignPath Foundation<\/a>)（[^）]*SHA256SUMS\.txt[^）]*）/g
    : /(?<=SignPath Foundation<\/a>) \([^)]*SHA256SUMS\.txt[^)]*\)/g;
  return html
    .replace(prefix, signing[lang])
    .replace(footerPolicy, policySigning[lang])
    .replace(/(\/dl\/[\w.-]+\?version=)\d+\.\d+\.\d+(?=")/g, `$1${version}`)
    .replace(/(data-github-portable href="[^"]+\/download\/v)\d+\.\d+\.\d+\//g, `$1${version}/`)
    .replace(/"softwareVersion":\s*"[\d.]+"/g, `"softwareVersion": "${version}"`)
    .replace(/(<span hidden data-release-tag>)v[\d.]+/g, `$1v${version}`);
}
