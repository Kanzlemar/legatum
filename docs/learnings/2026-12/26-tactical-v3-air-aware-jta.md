# Tactical v3 Pillar 3b (`jta`): Lightweight Air-Aware `joint_tactics::Arena`

**Date:** 2026-12-26  
**Refs:** #3332, #3236

## Empirical Opportunity Census (100 6p `jtd=3` Games)
Before expanding `joint_tactics`, an offline 100-game 6p `jtd=3` census (`seeds 40001..=40100`, `68,038` active combat theater-turns) measured four candidate Tactical v3 pillars from `PlayerView`:
- **Pillar 3a (In-Combat Gold `BuyItem`/`UpgradeUnit` inside `joint_tactics`, `jtg`):** `21.96%` BuyItem / `16.67%` UpgradeUnit opportunity. Prototyped and falsified on paired 2,048g 6p `ai-bench.yml` (`51994790510`, `jtd=3+jtg` vs `jtd=3`): `+0.24 pp` (`369 -> 374/2048`, `+203/-198`, `p = 0.8417`, `0` panics; 10-game adoption telemetry confirmed `jtg` fired cleanly with `204` Stage-1 Gold wins and zero gold drain, lifting theater adoption `56.5% -> 60.2%`). Killed cleanly below the `+0.5 pp` RFC gate.
- **Pillar 3b (Air Warfare inside `joint_tactics`, `jta`):** `42.71%` (`29,060`) of combat theaters had own or visible enemy aircraft in range, and `8.95%` (`6,089`) had active own `AirStrike`s hitting the exact arena `joint_tactics` previously searched blind.
- **>3-Theater / Cross-Theater Cap:** Only `0.54%` of turns hit `> 3` simultaneous combat theaters (upfront kill confirmed).

## Design (`jta`, strictly opt-in behind `SearchConfig::joint_tactics_air`)
- **Zero drift when off:** Strictly opt-in (`default = false`, requires `jt` and `jtd>=1` in `SearchConfig::parse`, reset to `false` in `RolloutContinuation`). `jtd=0..=3` without `jta` remain 100% bit-identical to `origin/master`; zero `crates/core` edits (`play_tactical_turn` already executes `air::resolve_ranged_phase`).
- **Fog-safe `Arena::enrich_for_air` (`crates/ai/src/search/joint_tactics.rs`):** Copies own non-protected unused aircraft in range + visible enemy `view.air_sightings` (strictly `PlayerView`-only, never hidden hangars) + `has_air_defence`, attaches off-window base cities at shifted coords for exact range/guard validation, excludes planes whose `scripted_air` strikes outside `arena.window` before inserting into `arena.state.aircraft` (preventing phantom idle Fighter CAP), replays already-committed earlier-theater `jta` strikes whose targets fall inside later theater windows, and gates ranged attacks under `profile.air` on `view.tile(real_target).visible` (`shot_ok_for`) so `AirRecon` radius-2 sight cannot expose fogged `observed_threats`.
- **Bounded 5-policy theater air knob (priced by minimax rollouts, NOT passivity clamps):** Evaluates up to 5 deduplicated policies as a single trailing search coordinate:
  1. `air_scripted` (full `air.rs` conservative baseline)
  2. `air_bombers` (Bombers/non-guard aircraft strike city or top threat while all Fighters stay on CAP guard)
  3. `air_city` (all eligible planes focus enemy city while `hp > 0` or garrisoned; never empty `0-HP` cities)
  4. `air_threat` (all eligible planes focus highest-threat / killable live enemy units, spillover-aware)
  5. `air_guard` (hold Fighters/Bombers)
  Models visible enemy air strikes in the 4-mode foe response and Turn 2..H continuations; Fighter interception, Air Defence loss, and wounded HP trade-offs are priced directly by `jtd=3`'s 4-turn minimax simulation rather than pre-clamping with `air.rs` passivity filters.
- **Clean coordination with `air.rs` / `coverage::rebase`:** `choose_with_air` pins chosen strikes (including slot 0 `air_scripted` when ground orders change) and records explicitly held planes in ephemeral `ScriptedBrain::jta_held_planes`; `air::air_orders_with_offense_floor_and_held` and `coverage::rebase` / `front_rebase` exclude both pre-ordered and held planes from `committed`, `spilled`, `drawing` follower counts, and hangar-slot planning, track Air Defence `drawn_by` by lowest aircraft ID (matching core resolution order), and pass chained `ground_orders + orders` into `prize_guard_value`.

## Empirical Ablation & Verification (`jta` remains opt-in)
- **Unrestricted minimax-priced policies (`10968a55120b`, `0` panics):**
  - **4,096g 6p `ai-bench.yml` on top of `jtd=3`:** **`+4.66 pp` (`p < 10^-11`, Block 1 `52000364231`: `403 -> 501/2048` `+4.79 pp`, `+24.3%` rel, `+239/-141`, `z = 5.03`, VP `+1.19 pp`, avg rank `3.18 -> 3.08`, 12/13 factions up, `avg 6.0 -> 6.1 ms`, `p95 30 -> 30 ms`, elims `346 -> 390` [+44])**.
  - **1,664g 8p `ai-bench.yml` on top of `jtd=3`:** **`+5.35 pp` (`p < 10^-8`)**.
  - **2,048g 6p `ai-bench.yml` vs Fast Hard `jtd=0` (`52002143894`):** **`341/2048 (16.65%) -> 483/2048 (23.58%)` = `+6.93 pp` (`+41.6%` rel, `+293/-151`, `p = 0.0000`, `z = 6.74`, VP `+1.89 pp`, avg rank `3.29 -> 3.12`, elims `397 -> 396`, 13/13 factions up in VP, 0/13 down in WR)**.
  - **Real `wasm-release` Gate G4 latency (`tools/sim/wasm_latency_bench.mjs`, `10968a5512`, `verified=YES`, Apple M3 Max, `k=0,jt,jtd=3,jta,vf,wp`):** **PASS** — 6p Early p95 `12.1 ms`, Mid `50.1 ms`, Late `125.2 ms` (max `261.4 ms`); 8p Early p95 `14.4 ms`, Mid `67.4 ms`, Late `146.1 ms` (max `279.0 ms`) vs `<= 2,000 ms` (**13.7x headroom**).
  - **`human_bench.py --mode all` (`jtd=3` vs `jtd=3+jta`, `10968a5512`):** **`Gate: PASS`** — Proxy `16/16 -> 16/16` (`0/0` panics, avg turns `270.6 -> 256.5` [`-14.1` turns], median Hard win `T256 -> T253.5`, VP holds broken **`0/20 (0.0%) -> 7/27 (25.9%)`**, comebacks **`0 -> 3`**); Checkpoints `123/224 -> 123/224` (`+0.0 pp`, `held_out 32/48 -> 32/48`, `defense 96.9% -> 96.9%`, `war-german-air-early` rival attack score `-43.8` against defender); Replay `+0.0` across all 35 rows.
- **Controlled Passivity-Clamp Ablation (`3ddf6cb34`, clamping `air_city`/`air_threat` with `air.rs`'s `air_front_hold`/`bomber_avoid_cover`/`REST_BELOW_HP`/`captor_near`):**
  - **2,048g 6p on top of `jtd=3` (`52005349142`):** collapsed **`+4.66 pp -> -0.44 pp`** (and eliminations remained `+39`!).
  - **2,048g 6p vs Fast Hard `jtd=0` (`52005355873`):** collapsed **`+6.93 pp -> +1.71 pp`**.
  - **Takeaway:** Pre-clamping `jta`'s candidate policies with `air.rs`'s conservative passivity filters erased ~5.1 pp of combined-arms win rate without curing eliminations; letting `jtd=3`'s 4-turn minimax rollouts price air trade-offs directly (while offering `air_bombers` for CAP-preserving Bomber strikes and keeping all correctness/parity/fog fixes) is essential.
- **Post-fix solo real `wasm-release` Gate G4 latency (`c8ea0982b5e4`, `tools/sim/wasm_latency_bench.mjs`, Apple M3 Max, `profile=wasm-release`, `verified=YES`, `12.38 MiB`, `WASM SHA-256: 28e00783a10e75823ac6d8710448b4fd2a8c76319d855aca659fb51d0edcded9`, `k=0,jt,jtd=3,jta,vf,wp`):**
  - **6p Lobby (5 AI seats):** Late (T141–T250) p95 **`126.9 ms`** (**15.8x headroom** vs `<= 2,000 ms`, mean `45.4 ms`, p99 `165.9 ms`, max `185.2 ms`) -> **PASS**.
  - **8p Lobby (7 AI seats):** Late (T141–T250) p95 **`118.0 ms`** (**16.9x headroom** vs `<= 2,000 ms`, mean `46.1 ms`, p99 `180.0 ms`, max `248.8 ms`) -> **PASS**.
- **In-flight post-fix `c8ea0982b5e4` `ai-bench.yml` confirmation runs:** `52008042133`, `52008046191`, and `52008050895` are in flight (final numbers will be recorded in a docs-only follow-up commit upon completion).
- Non-vacuous unit & regression tests cover `jta` parsing/rollout reset, 0-HP overkill avoidance, Fighter CAP guard vs visible enemy Bomber, fog safety (`air_sightings`), `air_bombers` CAP policy + slot-0 pinning + cross-theater replay, `air.rs`/`coverage::rebase` (both `front_rebase` and main Bomber `rebase` loop) exclusion across `committed`/`drawing` (level-2 `JetBomber` with nothing-held control)/`drawn_by` (aircraft-id order)/hangar slots, `prize_guard_value` chaining, `RocketArtillery` range-3 `shot_ok_for` visibility gate, and save/reload `OpponentMemory` determinism.
