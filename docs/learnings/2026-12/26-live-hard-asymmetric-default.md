# 2026-12-26 — Phase 3 Asymmetric Compute Budget: `SearchConfig::live_hard()` vs `SearchConfig::fast_hard()`

**Context (RFC #3236 / PR #3264):** Headless batch simulators (`legatum-sim`), CI tape pins, and training sweeps need maximum throughput and zero tape churn (`Fast` Hard), while human-facing games (browser WASM `Session`, online `Host`, native desktop/iOS `ClientSession`) have a 2.0 s per-turn Gate G4 budget and benefit from deeper fixed-rollout tactical search (`Live` Hard).

## What changed

1. **Named profiles & CLI presets (`crates/ai/src/search/mod.rs`):**
   - `SearchConfig::fast_hard()` — alias for `SearchConfig::experimental_full()` (`k=0,jt,vf,wp`, `jtd=0`, bit-identical to prior default Hard).
   - `SearchConfig::live_hard()` — `SearchConfig { joint_tactics_depth: SearchConfig::LIVE_HARD_JOINT_TACTICS_DEPTH, ..Self::experimental_full() }` (`jtd=2` today, `+3.125 pp` [`p = 0.000013`] over 4,096g 6p Hard FFA vs `jtd=0` in `ai-bench.yml` runs `51935231350` + `51937543254`; structured around a single constant so a future promotion to `jtd=3` is a one-line change).
   - `SearchConfig::parse` now accepts leading preset shorthands `"fast"` and `"live"` (e.g. `fast`, `live`, `live,opr`, `fast,jtd=2`) while rejecting `=value`, duplicates (`live,live`), and non-leading positions (`k=3,live`).

2. **Human-facing vs headless call-site split (`crates/wasm/src/session.rs`, `crates/sim/`):**
   - **Live Hard (`SearchConfig::live_hard()`, `jtd=2`):** `Session::new`, `Session::try_new`, `Session::from_state`, `Session::from_save_json`, `Session::planned_from`, `make_brain`, and `make_tuned_brain` default non-training scripted Hard seats to `live_hard()`. This automatically covers browser WASM `Game`, online `Host`, and native desktop/iOS `ClientSession` with zero FFI drift (`nativeEngineDrift.test.ts`).
   - **Plain scripted Hard (unchanged):** `advisor_orders` / `advisor_brain` (instant on-demand UI advice & WASM bench stand-in), `Session::stand_in_orders` (absent online human seat), and Training seats (`setup.players[i].search == true`) remain plain `ScriptedBrain` with zero added search latency.
   - **Fast Hard (`SearchConfig::fast_hard()`, `jtd=0`):** Added explicit `Session::new_with_hard_search`, `Session::from_state_with_hard_search`, `make_brain_with_hard_search`, and `make_tuned_brain_with_hard_search`, and wired `crates/sim/src/runner.rs`, `crates/sim/src/scenario.rs`, `crates/sim/tests/sim_metrics.rs`, and the headless `crates/sim/examples/` harnesses (`g5_human_bench`, `op_opportunity_bench`, `sim_bench`, `core_ceiling`, `export_bc_shards`, `value_fn_data`) explicitly to `fast_hard()`. Headless trace tools (`p881_trace`, `playtest_ai_trace`) accept `--search <spec>` (default `live`) and print the active profile so both older `fast` tapes and new `live` games audit cleanly; `tools/scenarios/state_extract.rs` is deliberately unchanged because `tools/scenarios/extract-state.sh` compiles it inside a worktree checked out at each save's historical `engine_commit`, where the new API may not exist.
   - **Profile-checked adoption & reload contract:** `Brain::plan_profile()` encodes the full `SearchConfig` (including `joint_tactics_depth`), so `Session::adopt_planned` strictly rejects a `fast_hard()` (`jtd=0`) planner against a `live_hard()` (`jtd=2`) live session without mutating state. `set_hard_search_spec` overrides remain non-persistent across `save_json` / `from_save_json` (a reloaded save always runs `SearchConfig::live_hard()`).

## Verification

- **5-path active-theater Live Hard determinism (non-vacuous):** Warmed `seed 7_100_003` (4p, 40×26, all Hard) to Turn 60 on `fast_hard()`, then reloaded onto default `live_hard()` (`jtd=2`) across all 5 execution paths:
  1. Synchronous `Session::ai_orders()`,
  2. Partial `Session::plan_ahead()` + `take_ai_orders()`,
  3. Off-thread `plan_source()` -> `Session::planned_from()` -> `adopt_planned()`,
  4. Mid-plan `save_json()` -> `Session::from_save_json()` -> `plan_all_seats()` -> `adopt_planned()`,
  5. Online `Host::plan_ahead()` with a live human seat + 3 mid-war Hard AI seats (`crates/wasm/src/host/mod.rs`),
  plus `Game::set_hard_search_spec` mid-war replay (`crates/wasm/src/lib.rs`). Every test explicitly asserts `joint_tactics` `SearchEvent`s with `horizon == 4` (`jtd=2`) fired on active theaters (`> 0`, matching identically across sync and preplanned paths).
- **Zero pinned-tape / headless drift:** `default_ai_tapes_are_pinned`, `scripted_hard_city_fire_tape_is_pinned`, `determinism` (`12/12`), and `sim_metrics` (`7/7`) all pass with zero changes to `crates/sim/tests/pins.json`.
- **Real `wasm-release` Gate G4 certification (no `--search-spec`, default Live Hard):** `tools/sim/wasm_latency_bench.mjs --build --strict --seeds 3 --players 6,8 --max-turns 250` on post-merge commit `8a6ce506d6` (`verified=YES`, `wasmSha256: db2c87caae1c7432ef017ba8ec2ebd260dd3a46c3f7d3a6aeb9301086c5f5639`, exit 0):
  - **6p (5 AI + active stand-in, 688t, 268 Late):** Early p95 `10.2 ms`, Mid p95 `28.3 ms`, Late p95 `67.1 ms` (29.8× headroom vs `2,000 ms`).
  - **8p (7 AI + active stand-in, 734t, 314 Late):** Early p95 `11.8 ms`, Mid p95 `40.7 ms`, Late p95 `69.0 ms` (29.0× headroom vs `2,000 ms`).
  - **Overall Gate G4 verdict:** **PASS** (worst phase p95 `69.0 ms <= 2,000 ms`).
