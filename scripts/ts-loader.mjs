import fs from 'node:fs';
import module from 'node:module';

module.registerHooks({
  resolve(specifier, context, nextResolve) {
    if ((specifier.startsWith('./') || specifier.startsWith('../')) && context.parentURL) {
      if (!/\.[a-z0-9]+$/i.test(specifier)) {
        const tsCandidate = new URL(`${specifier}.ts`, context.parentURL);
        if (fs.existsSync(tsCandidate)) {
          return nextResolve(tsCandidate.href, context);
        }
      }
    }
    return nextResolve(specifier, context);
  },
});
