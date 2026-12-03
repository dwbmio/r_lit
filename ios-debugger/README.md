# ios-debugger

Pure-Rust standalone CLI converging iOS signing asset inspection, Godot iOS export & IPA App Store release gating, Mach-O/staticlib checks, real-device `xcodebuild` + `devicectl` debugging, and iOS runtime log smoke checking into a single `crates/rlit_cli` v1 binary.

## Commands

| Command | Effects | Purpose |
|---|---|---|
| `inspect-signing` | `read-only` | Headless `.mobileprovision` XML plist parser (no `security cms`), `.cer` & `.p12` (with `-legacy` fallback) SHA-256 fingerprint validation, Bundle ID / Team ID / Sign in with Apple / UDID authorization check, and local macOS Keychain + Apple WWDR G3 inspection |
| `verify-export` | `read-only` | Full static & App Store compliance gate for Godot `.export/ios` directories and `.ipa` archives: `Info.plist` (ITMS-90683 empty privacy keys, `ITSAppUsesNonExemptEncryption=false`), Entitlements (`com.apple.developer.applesignin=['Default']`), `PrivacyInfo.xcprivacy`, `project.pbxproj` (Bundle ID, pure numeric `MARKETING_VERSION`, Universal `"1,2"`, `-framework AuthenticationServices`), 1024 AppIcon, embedded PCK `env/runtime.env` ATS/IPv6/prod rules, and `ARCRATE_PROD_CLEAN=1` / zero dev-tools markers |
| `verify-binary` | `read-only` | Verifies `.a` / Mach-O executable / `.app` / `.xcarchive` arm64 architecture (`lipo`/`file`), linked Apple frameworks (`otool -L`), `ARCRATE_PROD_CLEAN=1`, `ARCRATE_OFFLINE_ONLY=1`, and forbidden dev-tools symbols |
| `devices` | `read-only` | Inspects local Xcode version, iOS SDKs, installed iOS Platform Runtimes, and connected physical iOS devices (UDID, CoreDevice UUID, Developer Mode, optional `.mobileprovision` UDID authorization) |
| `device-debug` | `external` | Drives `xcodebuild` + `xcrun devicectl` (`build`, `install`, `launch`, `run`, with repeatable `--env KEY=VAL`) on connected physical iOS devices with Automatic/Manual signing and structured remediation tips |
| `smoke-check` | `read-only` | Evaluates captured iOS runtime log files against Godot/game boot markers and error budget |
| `profile` | `external` | Real-device `xcrun xctrace` profiling (`Time Profiler` + `Activity Monitor`) with structured CPU/hotspot/Footprint JSON report. **Godot Only gate**: `--touch-script` / `--skip-splash` / `--skip-menu` / `--autoplay-level` require a Godot `dev-tools` build (`DevTouchDriver`, `ARCRATE_DEV_TOOLS=1`) and are explicitly rejected on `ARCRATE_PROD_CLEAN=1` binaries; other engines/platforms expose their own debuggers separately |
| `upload-appstore` | `external` | Replaces GUI Transporter.app: runs local prod IPA gate + `xcrun altool` (`validate`, `upload`, `status`, `list-apps`, `dry-run`) via App Store Connect API Key (`.p8`) or Apple ID `@env:` password |

## Quick Start

```bash
cd ios-debugger && cargo build --release

# 1. Inspect & pin signing assets before CI upload
ios-debugger inspect-signing \
  --profile ./secrets/apple/anubischain-appstore.mobileprovision \
  --expected-bundle-id com.gamescilite.g.anubischain \
  --expected-team-id 2YEYYJX2ER \
  --expected-kind app-store \
  --require-apple-signin \
  --keychain --json

# 2. App Store release gate on Xcode export directory or .ipa
ios-debugger verify-export \
  --export-dir ./zuma/.export/ios \
  --proj zuma --stage prod \
  --expected-bundle-id com.gamescilite.g.anubischain \
  --require-apple-signin --expect-clean-marker --json

# 3. Inspect connected iPhone / Xcode SDKs / profile UDID authorization
ios-debugger devices --profile ./secrets/apple/anubischain.mobileprovision --json

# 4. Build, install, and launch directly on connected iPhone
ios-debugger device-debug \
  --action run \
  --project ./zuma/.export/ios/zuma.xcodeproj \
  --scheme zuma --configuration Release \
  --team-id 2YEYYJX2ER --bundle-id com.gamescilite.g.anubischain --json

# 5. Machine-call contract schema (for titan-wall auto-registration)
ios-debugger __schema
```
