# 2026-12-26 — Phase 3 Asymmetric Compute Budget: `SearchConfig::live_hard()` (`jtd=3`) vs `SearchConfig::fast_hard()` (`jtd=0`)

**Context (RFC #3236 / PR #3264 / [26-live-hard-jtd3.md](../../design/decisions/2026-12/26-live-hard-jtd3.md)):** Headless batch simulators (`legatum-sim`), CI tape pins, and training sweeps need maximum throughput and zero tape churn (`Fast` Hard), while human-facing games (browser WASM `Session`, online `Host`, native desktop/iOS `ClientSession`) have a 2.0 s per-turn Gate G4 budget and benefit from deeper fixed-rollout tactical search (`Live` Hard).

## What changed

1. **Named profiles & CLI presets (`crates/ai/src/search/mod.rs`):**
   - `SearchConfig::fast_hard()` — alias for `SearchConfig::experimental_full()` (`k=0,jt,vf,wp`, `jtd=0`, bit-identical to prior default Hard).
   - `SearchConfig::live_hard()` — `SearchConfig { joint_tactics_depth: SearchConfig::LIVE_HARD_JOINT_TACTICS_DEPTH, ..Self::experimental_full() }` with `LIVE_HARD_JOINT_TACTICS_DEPTH = 3` (`jtd=3`, LiveTactical v2 from PR #3317 + fortress/Peace/minimax fixes from PR #3321: pooled **`+3.27 pp`** [`+20.5%` rel, `+480/-346`, `p < 0.000004`, VP `+0.99 pp`, `-45` elims] over 4,096g 6p Hard FFA vs `jtd=0` in `ai-bench.yml` runs `51959069519` [`bf5792de`] + `51966857331` [`03aecd0d9`], plus `human_bench.py --mode all` **`Gate: PASS`** on PR #3321 [`126/224 -> 128/224`, `+2/-0`, zero run losses, `war-sparta-next-door-t101` `25% -> 93.8%`, `defense 100.0% 96/96`, `Proxy 16/16`, `0.0` replay drift]).
   - `SearchConfig::parse` now accepts leading preset shorthands `"fast"` and `"live"` (e.g. `fast`, `live`, `live,opr`, `fast,jtd=3`) while rejecting `=value`, duplicates (`live,live`), and non-leading positions (`k=3,live`).

2. **Human-facing vs headless call-site split (`crates/wasm/src/session.rs`, `crates/sim/`):**
   - **Live Hard (`SearchConfig::live_hard()`, `jtd=3`):** `Session::new`, `Session::try_new`, `Session::from_state`, `Session::from_save_json`, `Session::planned_from`, `make_brain`, and `make_tuned_brain` default non-training scripted Hard seats to `live_hard()`. This automatically covers browser WASM `Game`, online `Host`, and native desktop/iOS `ClientSession` with zero FFI drift (`nativeEngineDrift.test.ts`).
   - **Plain scripted Hard (unchanged):** `advisor_orders` / `advisor_brain` (instant on-demand UI advice & WASM bench stand-in), `Session::stand_in_orders` (absent online human seat), and Training seats (`setup.players[i].search == true`) remain plain `ScriptedBrain` with zero added search latency.
   - **Fast Hard (`SearchConfig::fast_hard()`, `jtd=0`):** Added explicit `Session::new_with_hard_search`, `Session::from_state_with_hard_search`, `make_brain_with_hard_search`, and `make_tuned_brain_with_hard_search`, and wired `crates/sim/src/runner.rs`, `crates/sim/src/scenario.rs`, `crates/sim/tests/sim_metrics.rs`, and the headless `crates/sim/examples/` harnesses (`g5_human_bench`, `op_opportunity_bench`, `sim_bench`, `core_ceiling`, `export_bc_shards`, `value_fn_data`) explicitly to `fast_hard()`. Headless trace tools (`p881_trace`, `playtest_ai_trace`) accept `--search <spec>` (default `live`) and print the active profile so both older `fast` tapes and new `live` games audit cleanly; `tools/scenarios/state_extract.rs` is deliberately unchanged because `tools/scenarios/extract-state.sh` compiles it inside a worktree checked out at each save's historical `engine_commit`, where the new API may not exist.
   - **Profile-checked adoption & reload contract:** `Brain::plan_profile()` encodes the full `SearchConfig` (including `joint_tactics_depth`), so `Session::adopt_planned` strictly rejects a `fast_hard()` (`jtd=0`) planner against a `live_hard()` (`jtd=3`) live session without mutating state. `set_hard_search_spec` overrides remain non-persistent across `save_json` / `from_save_json` (a reloaded save always runs `SearchConfig::live_hard()`).

## Verification

- **5-path active-theater Live Hard determinism (non-vacuous):** Warmed `seed 7_100_003` (4p, 40×26, all Hard) to Turn 60 on `fast_hard()`, then reloaded onto default `live_hard()` (`jtd=3`, 4-turn horizon) across all 5 execution paths:
  1. Synchronous `Session::ai_orders()`,
  2. Partial `Session::plan_ahead()` + `take_ai_orders()`,
  3. Off-thread `plan_source()` -> `Session::planned_from()` -> `adopt_planned()`,
  4. Mid-plan `save_json()` -> `Session::from_save_json()` -> `plan_all_seats()` -> `adopt_planned()` (**`6` active `jtd=3` events**),
  5. Online `Host::plan_ahead()` with a live human seat + 3 mid-war Hard AI seats (`crates/wasm/src/host/mod.rs`, **`sync=9, preplan=9` active `jtd=3` events**),
  plus `Game::set_hard_search_spec` mid-war replay (`crates/wasm/src/lib.rs`, **`4` active `jtd=3` events**). Every test explicitly asserts `joint_tactics` `SearchEvent`s with `horizon == 4` (`jtd=3`) fired on active theaters (`> 0`, matching identically across sync and preplanned paths).
- **Zero pinned-tape / headless drift:** `default_ai_tapes_are_pinned`, `scripted_hard_city_fire_tape_is_pinned` (`2/2`), `determinism` (`12/12`), `proxy` (`2/2`), `sim_metrics` (`7/7`), `hard_vs_human` (`4/4`), `live_latency_bench` (`4/4`), and `legatum-native` (`254/254`) all pass with zero changes to `crates/sim/tests/pins.json`.
- **Real `wasm-release` Gate G4 certification (no `--search-spec`, default Live Hard `jtd=3`):** `tools/sim/wasm_latency_bench.mjs --build --strict --seeds 3 --players 6,8 --max-turns 250` on code commit `7dcfac64150efc0e8c7d4f5e9134b57b64caaf22` (`verified=YES`, `WASM: 12.33 MiB`, `wasmSha256: 415ffc5db487486597a6f5961296115c63b5cf97c7189d486393b7a56f85ede2`, exit 0; follow-up docs commit has zero `crates/` or `app/` diff):
  - **6p (5 AI + active stand-in, 726t, 306 Late):** Early p95 `15.3 ms`, Mid p95 `44.7 ms`, Late p95 `178.8 ms` (p99 `264.4 ms`, max `338.2 ms`; **11.2× headroom** vs `2,000 ms`).
  - **8p (7 AI + active stand-in, 738t, 318 Late):** Early p95 `14.5 ms`, Mid p95 `57.9 ms`, Late p95 `184.8 ms` (p99 `252.6 ms`, max `329.1 ms`; **10.8× headroom** vs `2,000 ms`).
  - **Overall Gate G4 verdict:** **PASS** (worst phase p95 `184.8 ms <= 2,000 ms`).
