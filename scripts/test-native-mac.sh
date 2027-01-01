#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/macos/Core/target}"
target="$CARGO_TARGET_DIR/debug"
cargo build --locked --manifest-path macos/Core/Cargo.toml
swift=(xcrun --sdk macosx swiftc -swift-version 5 -parse-as-library -import-objc-header macos/Core.h)
"${swift[@]}" -typecheck macos/DaoWave/*.swift
"${swift[@]}" macos/DaoWave/{Media,Study,LibraryCache,Recording,BackupSettings,Karaoke,Spectrum,MusicSession,DesktopPolicy,Bridge,Lyrics,MusicIndex,PlaybackOptions,Listening,VaultCredential}.swift tests/swift/{NativeTests,VaultCredentialTests}.swift \
  -L "$target" -ldao_core -Xlinker -rpath -Xlinker "$target" -o "$target/dao-native-tests"
DYLD_LIBRARY_PATH="$target" "$target/dao-native-tests"
