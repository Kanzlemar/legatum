# `rust-lld` dies with SIGABRT: it can't find `libLLVM.dylib`

2026-12-27. On the maintainer's Mac, toolchain 1.98.1, the WASM build failed at the link step with
"linking with `rust-lld` failed: signal: 6 (SIGABRT)". It looks like a crash under load, but it is dyld:
`rustlib/<host>/bin/rust-lld` (and `rust-objcopy`) look for `libLLVM.dylib` in `rustlib/<host>/lib`, and it
sits in `<sysroot>/lib`. Running `rust-lld -flavor wasm --version` shows the real message.

Workaround without touching the toolchain: point `RUSTC_WRAPPER` at a two-line `/bin/bash` script that exports
`DYLD_FALLBACK_LIBRARY_PATH="$(rustc --print sysroot)/lib"` and runs `exec "$@"`. Setting the variable in the
calling shell is not enough: macOS drops `DYLD_*` when a script starts through `/bin/bash`.
