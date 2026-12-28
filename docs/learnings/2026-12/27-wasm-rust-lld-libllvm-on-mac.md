# 2026-12-27: the WASM build can fail on this Mac because `rust-lld` can't find `libLLVM`

`scripts/build-wasm.sh` stopped at the link step with dyld "Library not loaded … libLLVM.dylib" from
toolchain 1.98.1's `rust-lld`. The library is in the toolchain's `lib/`, but the linker's search path
points one level lower. A background task that ends in a pipe still reports exit 0, so check that
`app/src/wasm-pkg/legatum.js` exists.

Fix without touching the toolchain: point `CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER` at a small
script that sets `DYLD_FALLBACK_LIBRARY_PATH="$HOME/.rustup/toolchains/1.98.1-aarch64-apple-darwin/lib"`
and then `exec`s that toolchain's `lib/rustlib/aarch64-apple-darwin/bin/rust-lld "$@"`. Setting the
variable in the shell is not enough: macOS drops `DYLD_*` across the protected shells in the chain.
