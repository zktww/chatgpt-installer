import module from 'node:module';
import { resolveExtensionlessTs, transpileTsUrl } from './ts-hooks.mjs';

if (typeof module.registerHooks === 'function') {
  module.registerHooks({
    resolve(specifier, context, nextResolve) {
      const candidate = resolveExtensionlessTs(specifier, context.parentURL);
      if (candidate) return candidate;
      const resolved = nextResolve(specifier, context);
      if (resolved.url.endsWith('.ts')) {
        return { ...resolved, format: 'module' };
      }
      return resolved;
    },
    load(url, context, nextLoad) {
      if (url.endsWith('.ts')) {
        return transpileTsUrl(url);
      }
      return nextLoad(url, context);
    },
  });
} else {
  module.register('./ts-hooks.mjs', import.meta.url);
}
