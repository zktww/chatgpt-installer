import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

export function resolveExtensionlessTs(specifier, parentURL) {
  if ((specifier.startsWith('./') || specifier.startsWith('../')) && parentURL) {
    if (!/\.[a-z0-9]+$/i.test(specifier)) {
      const tsCandidate = new URL(`${specifier}.ts`, parentURL);
      if (fs.existsSync(tsCandidate)) {
        return {
          url: tsCandidate.href,
          format: 'module',
          shortCircuit: true,
        };
      }
    }
  }
  return null;
}

export function transpileTsUrl(url) {
  const raw = fs.readFileSync(new URL(url), 'utf8');
  const { outputText } = ts.transpileModule(raw, {
    fileName: fileURLToPath(url),
    compilerOptions: {
      module: ts.ModuleKind.ESNext,
      target: ts.ScriptTarget.ES2022,
    },
  });
  return {
    format: 'module',
    shortCircuit: true,
    source: outputText,
  };
}

export async function resolve(specifier, context, nextResolve) {
  const candidate = resolveExtensionlessTs(specifier, context.parentURL);
  if (candidate) return candidate;
  const resolved = await nextResolve(specifier, context);
  if (resolved.url.endsWith('.ts')) {
    return { ...resolved, format: 'module' };
  }
  return resolved;
}

export async function load(url, context, nextLoad) {
  if (url.endsWith('.ts')) {
    return transpileTsUrl(url);
  }
  return nextLoad(url, context);
}
