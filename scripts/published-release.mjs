import { readFileSync } from 'node:fs';

// Production metadata is advanced only after GitHub has the verified assets.
export const published = JSON.parse(readFileSync(new URL('./published-release.json', import.meta.url), 'utf8'));
const { version, signature } = published;
if (!/^\d+\.\d+\.\d+$/.test(version) || !['signed', 'unsigned', 'unknown'].includes(signature)) {
  throw new Error('Invalid published release metadata');
}

export const signing = {
  unsigned: { zh: `v${version} 的两个助手 EXE 均未附带 Windows 发布者签名。`, en: `Both v${version} helper EXEs are unsigned.` },
  signed: { zh: `v${version} 的两个助手 EXE 均已签名，请核对发布者。`, en: `Both v${version} helper EXEs are signed. Verify the publisher.` },
  unknown: { zh: `请查阅 v${version} 发布说明，核对助手 EXE 的签名状态。`, en: `Check the v${version} release notes for the signing status of both helper EXEs.` },
}[signature];

export function pinHome(html, lang) {
  const prefix = lang === 'zh'
    ? /(?:v[\d.]+ 的两个助手 EXE [^。]+。|请查阅 v[\d.]+ 发布说明，核对助手 EXE 的签名状态。)(?=如遇 SmartScreen)/g
    : /(?:Both v[\d.]+ helper EXEs are (?:unsigned\.|signed\. Verify the publisher\.)|Check the v[\d.]+ release notes for the signing status of both helper EXEs\.)(?= If SmartScreen)/g;
  return html
    .replace(prefix, signing[lang])
    .replace(/(\/dl\/[\w.-]+\?version=)\d+\.\d+\.\d+(?=")/g, `$1${version}`)
    .replace(/(data-github-portable href="[^"]+\/download\/v)\d+\.\d+\.\d+\//g, `$1${version}/`)
    .replace(/"softwareVersion":\s*"[\d.]+"/g, `"softwareVersion": "${version}"`)
    .replace(/(<span hidden data-release-tag>)v[\d.]+/g, `$1v${version}`);
}
