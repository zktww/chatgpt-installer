# Contributing Guide / 贡献指南

Thank you for your interest in improving `chatgpt-installer`! / 感谢参与改进 `chatgpt-installer`！

The [product roadmap and release checklist](docs/product-roadmap.md) covers user journeys and verification criteria. To review the simulated installation screens visually, set `GUI_SNAPSHOT_DIR` to a local output folder before running `npm run test:gui`.

## Core Design Principles / 核心原则

1. **Official Untouched Packages Only**: Never bundle, mirror, modify, or repackage OpenAI's MSIX binaries. All installs must verify OpenAI + Microsoft Authenticode signatures locally.
2. **Zero Telemetry & Minimal Privileges**: Keep the app 100% client-side with zero tracking. Default to standard-user execution and request UAC elevation only when Windows deployment policies or disabled services require it.
3. **Bilingual Consistency (`zh` / `en`)**: All user-facing strings in both the React UI (`src/i18n.ts`) and Rust backend (`src-tauri/src/i18n.rs`, `errors.rs`, `env_check.rs`, `install.rs`) must provide natural Simplified Chinese and English messages.
4. **Lightweight Footprint**: Avoid heavy C/C++ native crate dependencies when Windows built-in Win32 APIs (`windows-sys`) or SChannel (`native-tls`) suffice.

## Local Development / 本地开发

### Prerequisites
- Windows 10 (build 19041+) or Windows 11 (`x64` or `ARM64`) for full Tauri native builds
- Node.js 22+ / 24 LTS
- Rust `stable` toolchain (`rustfmt`, `clippy`) + MSVC C++ Build Tools + WebView2 Runtime

*(Note: Frontend UI preview mode also works on macOS/Linux via `npm run dev` at `http://127.0.0.1:1420` using the mock backend in `src/demo.ts`.)*

### Setup & Commands

```powershell
# Install frontend dependencies
npm ci

# Run frontend browser demo mode (mock backend)
npm run dev

# Run full native Tauri app in development (Windows)
npm run tauri dev
```

## Pre-PR Verification Checklist / 提交前检查

Every pull request runs `.github/workflows/build-windows.yml` on `windows-latest`. Before opening a PR, make sure all checks pass:

```powershell
# 1. Frontend unit tests, TypeScript strict check, and Vite production bundle
npm test
npm run test:coverage
npm run build
npm run test:gui  # Installed Chrome, Vite preview and simulated backend


# 2. Rust formatting, lints (-D warnings), and unit tests
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --all-targets --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
rustup component add llvm-tools-preview
npm run coverage:rust
rustup target add aarch64-pc-windows-msvc
cargo clippy --locked --all-targets --target aarch64-pc-windows-msvc --manifest-path src-tauri/Cargo.toml -- -D warnings

# 3. Windows PowerShell 5.1, synthetic offline bundles only
powershell.exe -NoProfile -File scripts/test-deploy.ps1
powershell.exe -NoProfile -File scripts/test-portable-update.ps1
powershell.exe -NoProfile -File scripts/test-windows-readiness.ps1
```

Node coverage reports loaded modules. Rust coverage instruments the application unit-test binary for the host platform. Windows integration tests run separately. Tag and manual builds run `scripts/windows-smoke.ps1` on the staged portable executable with isolated preferences, verify WebView2 startup, Fluent styles and busy status, and report startup time, process working set and file size.

To run a candidate build without publishing, include `[windows-acceptance]` in the head commit message of a push to `main`. The read-only build job runs in parallel with checks. It exercises the portable helper, the UI readiness event, NSIS installation, the installed helper, and removal on a disposable Windows runner. This path has no signing step or release upload. See the [Windows acceptance guide](docs/windows-acceptance.md) for user-session and hardware checks.

After the signing stage, a separate read-only job on a disposable Windows runner verifies the two hashes, opens the final portable build, installs the helper via NSIS, checks the installed version and GUI, then removes the helper. The job does not run in the signing or release environment.

`node scripts/publish-release.mjs --verify-only` verifies the two EXEs in `dist-release` against `SHA256SUMS.txt` and the version in `package.json` without contacting GitHub. The isolated tag release job checks existing assets before writing. Identical files are skipped, missing files are uploaded and verified, and a mismatch requires a new version. A draft, prerelease, incomplete asset or failed query stops publication for review. Use `npm test` to run the offline release fixtures.

Before a release, use disposable Windows 10/11 machines to exercise both architectures, standard user and cross-account elevation, policy blocks, interrupted downloads, offline provisioning, and the signed portable upgrade and backup path. CI smoke tests do not install ChatGPT.

If updating release version metadata across `package.json`, `Cargo.toml`, `tauri.conf.json`, `README*.md`, and `website/`, always run:

```powershell
node scripts/sync-version.mjs <x.y.z>
```

Update the bilingual release notes and both README summaries, including download sizes and signing status. Run `npm run docs:screenshots` with Chrome installed. It builds the frontend, checks the displayed installer version, and captures the home screen and diagnostics using local demo data. It also renders the two social previews and updates the website image URLs to refresh cached copies. No Windows package is downloaded or installed.

Review both languages, then run `npm test` and `npm run test:gui`. Include the generated images from `docs/` and `website/assets/` with the HTML and Markdown updates.

Run `npm run check:release` before tagging. CI runs these offline tests on every push. They compare build versions, lockfiles, bilingual release links, README summaries, screenshots, public metadata and fallback URLs. A normal version bump leaves the website's public version and downloads at the last published release.

After verifying both EXEs, their signing status and the checksum list on the published stable release, run `npm run sync-version -- --published --unsigned` or `npm run sync-version -- --published --signed` from the matching version on main. Omitting the signing flag for a new release uses neutral wording. This command only updates local metadata and generated pages. Review `scripts/published-release.json`, both home pages, the guides and `llms.txt` together. Rerun `npm run check:release` before pushing.

## Website guides and mobile links

Edit both translations in `scripts/guide-content.mjs`. Run `npm run guides` and commit the static pages, both home directories of guide links, sitemaps and `llms.txt` together. Run `npm test` to check for drift, broken anchors, missing translations and incorrect canonical URLs. The website deploys the committed HTML directly. Guide URLs must work without JavaScript.

In GA4, compare `mobile_link_open` and `mobile_link_download` for desktop devices in the same period. Filter for the shared source `mobile` and split by `copy`, `message` or `share`. Count users who triggered each event separately. A tagged click also fires `download_installer`, so never add the two counts. A share sheet resolving does not establish message delivery. Shared links can be reopened or forwarded. These events cannot identify a person across devices or confirm installation.

Compare guide landing pages and `guide_click` with search impressions and clicks in Search Console. For a new page, verify the public URL and sitemap entry before interpreting an absence of traffic.

### IndexNow

Run `node scripts/indexnow.mjs` to preview all URLs offline. Set `BEFORE_SHA` to the full previous commit SHA to preview the changes up to HEAD. On pushes to main, the IndexNow workflow checks the live key file, XML sitemap and changed HTML before notifying Bing. Removed URLs must return 404 or 410. A production mismatch stops submission. If the deployment was delayed, rerun the failed job once it is live.

Use **Actions → IndexNow → Run workflow** on main for initial submission of the entire sitemap. HTTP 200 confirms receipt and 202 means key validation is pending. Check indexing separately in the webmaster tools. Google discovers the pages through the submitted XML sitemap.

Keep the random 32-character lowercase hex key in the repository Actions secret `INDEXNOW_KEY`. To rotate, compute the SHA-256 digest of the key without a trailing newline, update the digest in `website/api/indexnow.mjs` and replace the secret at deployment. The root rewrite serves the verification text only for the matching filename. Keep the key and filename out of commits and logs.

## License

By contributing to this repository, you agree that your contributions will be licensed under the [MIT License](LICENSE).
