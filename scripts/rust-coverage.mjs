// Instrument only the application test binary, not Tauri and its dependencies.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const cwd = fileURLToPath(new URL('../src-tauri/', import.meta.url));
const run = (command, args, env = {}) => execFileSync(command, args, {
  cwd, encoding: 'utf8', maxBuffer: 32 * 1024 ** 2, env: { ...process.env, ...env },
});
const host = run('rustc', ['-vV']).match(/^host: (.+)$/m)[1].trim();
const bin = join(run('rustc', ['--print', 'sysroot']).trim(), 'lib', 'rustlib', host, 'bin');
const llvm = name => join(bin, name + (process.platform === 'win32' ? '.exe' : ''));
const build = run('cargo', ['rustc', '--locked', '--profile', 'test', '--bin', 'chatgpt-installer',
  '--message-format=json', '--', '-C', 'instrument-coverage']);
const target = build.trim().split(/\r?\n/).map(line => JSON.parse(line))
  .find(item => item.executable && item.profile.test && item.target.name === 'chatgpt-installer');
if (!target) throw new Error('Missing coverage test binary');
const work = mkdtempSync(join(tmpdir(), 'installer-cov-'));
try {
  const raw = join(work, 'test.profraw');
  const profile = join(work, 'test.profdata');
  console.log(run(target.executable, [], { LLVM_PROFILE_FILE: raw }));
  run(llvm('llvm-profdata'), ['merge', '-sparse', raw, '-o', profile]);
  const report = run(llvm('llvm-cov'), ['report', target.executable, '-instr-profile=' + profile,
    '-ignore-filename-regex=([/\\\\]registry[/\\\\]|[/\\\\]target[/\\\\]|[/\\\\]rustc[/\\\\]|[/\\\\]tests\\.rs$)']);
  console.log(report);
  if (process.env.COVERAGE_OUTPUT) writeFileSync(process.env.COVERAGE_OUTPUT, report);
} finally {
  rmSync(work, { recursive: true });
}
