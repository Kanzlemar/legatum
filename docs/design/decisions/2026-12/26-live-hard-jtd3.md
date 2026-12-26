# Promote Live Hard default (`SearchConfig::live_hard()`) to `jtd=3` (LiveTactical v2)

**Date:** 2026-12-26 (Gate G4 promotion under RFC [#3236](https://github.com/samcorcos/legatum/issues/3236) / [26-hard-ai-asymmetric-compute-and-operations.md](26-hard-ai-asymmetric-compute-and-operations.md))

**Decision.**
- Human-facing Hard AI (`SearchConfig::live_hard()`, default in browser WASM `Session`/`Game`, online `Host`, and native desktop/iOS `ClientSession`) ships with `SearchConfig::LIVE_HARD_JOINT_TACTICS_DEPTH = 3` (`k=0,jt,jtd=3,vf,wp`: LiveTactical v2 4-mode minimax & beam search from PR #3317 plus the fortress/Peace/minimax fixes from PR #3321).
- Headless simulations (`legatum-sim`), CI tape pins, scenarios, and training sweeps remain on `SearchConfig::fast_hard()` (`experimental_full()`, `jtd=0`) so batch throughput stays at 100% baseline and pinned tapes (`default_ai_tapes`, `scripted_hard_city_fire_tape`, `determinism`) keep zero drift.
- `advisor_orders` (`advisor_brain`), online `stand_in_orders`, and Training seats (`setup.players[i].search == true`) remain plain `ScriptedBrain` with no search overhead.
- CLI and benchmark tooling accept leading preset shorthands `fast` (`jtd=0`) and `live` (`jtd=3`) via `SearchConfig::parse` and `Game::set_hard_search_spec`.

**Evidence (Gate G4 met across strength, human gate, determinism, and real WASM latency).**
- **Strength (+2.5 pp bar cleared):** Pooled 4,096-game 6p Hard FFA paired `ai-bench.yml` (`jtd=3-fixed` vs Fast Hard `k=0,jt,vf,wp`, 0 panics):
  - Block 1 (`51959069519`, `bf5792de`, seeds `79001..81048`): `+1.95 pp` (`+233/-193`, `p = 0.0587`, VP `+0.59 pp`, `-17` eliminations).
  - Block 2 (`51966857331`, `03aecd0d9`, seeds `86001..88048`): `+4.59 pp` (`+33.1%` rel, `+247/-153`, `p = 0.0000`, VP `+1.39 pp`, `-28` eliminations).
  - Pooled: **`+3.27 pp` (`+20.5%` rel, `+480/-346`, `p < 0.000004`, VP `+0.99 pp`, `-45` eliminations)** — well above Gate G4's `+2.5 pp` threshold with 95% CI strictly above 0.
- **Public human gate (`tools/sim/human_bench.py --mode all`, `5eaacb81b` vs `master`, PR #3321):** **`Gate: PASS`** (`126/224 -> 128/224`, `+2/-0` flips, zero individual run losses across all 224 runs; `war-sparta-next-door-t101` `25% -> 93.8%` exact parity; `defense 100.0% [96/96]`; `Proxy-vs-Hard 16/16`; `0.0` replay drift).
- **5-path active-theater determinism:** Warmed `seed 7_100_003` (4p, 40×26, all Hard) to Turn 60 on `fast_hard()` and verified bit-exact parity on `live_hard()` (`jtd=3`, 4-turn horizon) across synchronous `ai_orders`, partial `plan_ahead`, off-thread `plan_source`/`planned_from`/`adopt_planned`, mid-plan `save_json`/`from_save_json`/`adopt_planned` (`6` active `jtd=3` events), online `Host::plan_ahead` (`sync=9, preplan=9`), and `Game::set_hard_search_spec` (`4` active `jtd=3` events). `Session::adopt_planned` strictly rejects `fast_hard()` (`jtd=0`) planners against `live_hard()` (`jtd=3`) sessions.
- **Real `wasm-release` Gate G4 latency (<= 2,000 ms bar cleared with >10× headroom):** Measured alone on Apple M3 Max (`Node v26.15.0`, `darwin/arm64`) with `node tools/sim/wasm_latency_bench.mjs --build --strict --seeds 3 --players 6,8 --max-turns 250` (default Live Hard, no `--search-spec`) on code commit `7dcfac64150efc0e8c7d4f5e9134b57b64caaf22` (`verified=YES`, `WASM: 12.33 MiB`, `.wasm` SHA-256 `415ffc5db487486597a6f5961296115c63b5cf97c7189d486393b7a56f85ede2`; the follow-up docs commit has zero `crates/` or `app/` diff):
  - **6p (5 AI + active stand-in, 726 turns, 306 Late):** Early p95 `15.3 ms`, Mid p95 `44.7 ms`, Late p95 `178.8 ms` (p99 `264.4 ms`, max `338.2 ms`; **11.2× headroom**).
  - **8p (7 AI + active stand-in, 738 turns, 318 Late):** Early p95 `14.5 ms`, Mid p95 `57.9 ms`, Late p95 `184.8 ms` (p99 `252.6 ms`, max `329.1 ms`; **10.8× headroom**).
  - **Overall Gate G4 verdict:** **`PASS`** (worst phase p95 `184.8 ms <= 2,000 ms`).

**Why.**
- `jtd=3` (LiveTactical v2 + `#3321` fortress/Peace/minimax fixes) beats Fast Hard (`jtd=0`) by `+3.27 pp` over 4,096 games with `Gate: PASS` on `human_bench.py` and zero individual checkpoint regressions, while staying under 185 ms p95 (~11× below the 2.0 s Gate G4 ceiling) in real optimized WASM with fixed deterministic rollout counts.
- Keeping `legatum-sim` and CI pins on `fast_hard()` (`jtd=0`) preserves 100% batch simulation throughput and zero tape churn while human players immediately face the stronger Live Hard tactical search.

**What we give up.** Live Hard turns take ~179–185 ms p95 in late-game 6p/8p WASM (~110 ms higher than `jtd=2`, still 10.8× under the 2.0 s ceiling and hidden behind background preplanning). Replaying a live human save in headless trace tools (`p881_trace`, `playtest_ai_trace`) defaults to `--search live` while older Fast tapes require `--search fast`.
