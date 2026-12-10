# Contributing Guide / 贡献指南

Thank you for your interest in improving `chatgpt-installer`! / 感谢参与改进 `chatgpt-installer`！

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
npm run build

# 2. Rust formatting, lints (-D warnings), and unit tests
cargo fmt --check --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --all-targets --manifest-path src-tauri/Cargo.toml -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml
```

If updating release version metadata across `package.json`, `Cargo.toml`, `tauri.conf.json`, `README*.md`, and `website/`, always run:

```powershell
node scripts/sync-version.mjs <x.y.z>
```

## License

By contributing to this repository, you agree that your contributions will be licensed under the [MIT License](LICENSE).
