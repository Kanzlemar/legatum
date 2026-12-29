# Late production passes can undo an earlier legality check

**Date:** 2026-12-29  
**Context:** #3918 / PR #3920 (`Hard AI | Respect mission stops and moves when choosing Great Deed and Wonder production`)

## What happened

In Hard AI planning, `choose_missions()` queues `Order::PursueMission` stops and moves before `plan_cities()` runs, leaving the start-of-turn `PlayerView` city option list (`d.options`) stale for world wonders and Great Deed buildings closed on the same turn. Even after gating `goal_chain`, `choose_item_inner`, `plan_buy`, `plan_victory`, `defend_op`, and `abandon_wonder`, two late post-routine passes — plus four early or in-pass fallback selectors inside `production.rs` — still read unfiltered `d.options`:

1. **Late passes after routine production that delete or replace an earlier `SetProduction`:**
   - **`fund_production_runway` (`funding.rs`):** `o.yields.total.gold` quotes the city's current per-turn Gold while building `o.item` (not the finished building's future yield). In the stopped-Wonder runway fixture, `GrandCanal` and `Farm` both quoted the same current city Gold (1 Gold) and 2 turns, so nearly-finished `GrandCanal` won on `-o.turns` / `Reverse(o.item)` tiebreak. Because `d.producing == Some(best)`, `fund_production_runway` deleted the legal fallback `SetProduction` order and emitted nothing — leaving core's end-of-turn `prepare_city_production_with_planning` to drop the build with `"can no longer produce"`.
   - **`score_race::finish_for_score` (`score_race.rs`):** originally assumed unreachable because Blitz disabled missions, until `#3891` enabled missions in Blitz/score games. Near the turn limit, `scoring_build`'s `in_time` filter saw a nearly-finished closed Wonder (`turns = 1 <= left`), deleted `plan_cities`'s legal non-scoring fallback, and emitted nothing — again causing an end-of-turn `"can no longer produce"` drop.
2. **Early and in-pass fallback selectors that choose items directly from stale `d.options`:**
   - **`fund_campaign_clock` (`production.rs:1277`):** runs at the start of `plan_cities()` (before routine production) and adds an `Order::SetProduction` from `d.options` via `gold_swap_allows`.
   - **Exposed-Settler income swap (`plan_emergency_production`) and India reserved-Diwan / unfunded-troop fallback (`choose_item`):** also select non-unit items from `d.options` via `gold_swap_allows`.
   - **Egypt food-override fallback (`choose_item`, `production.rs`):** filtered out `ProductionItem::Building`, which still left `ProductionItem::Wonder` options open to selection.

## Takeaways

1. **Audit every `d.options` selector — both late post-routine rewrite passes and early/fallback selectors.** Late passes that delete or replace an earlier `Order::SetProduction` (`fund_production_runway`, `score_race::finish_for_score`) can undo an earlier legality filter (and feature changes like `#3891` can turn previously unreachable passes live); early and in-pass selectors (`fund_campaign_clock`, emergency income swaps, India reserve/unfunded-troop and Egypt food-override fallbacks) can also pick a closed item directly from stale `d.options`.
2. **Put legality checks in shared option-eligibility predicates.** Gating `gold_swap_allows(city, item)` with `!self.mission_closed(city, item)` covers all four Gold-swap/fallback callers in one place instead of duplicating checks.
3. **Assert both `validate_orders` and `resolve_turn` `OrderFailed` events.** Deleting a legal fallback order leaves `validate_orders` clean while still causing an end-of-turn `"can no longer produce"` drop during resolution. Even with `abandon_wonder` widened to reconsider closed ongoing builds, do not assume every ongoing drop has a surviving replacement without checking the actual batch (archived rules-185 same-state replays cleared 19/20 drops with Industry and 17/20 with missions alone, leaving 4 unchanged drops under investigation).
4. **Verify each guard kills its mutation independently.** Calling `plan_cities()` alone let `plan_faction_goal` (`goal_chain`) mask `plan_buy`'s routine loop until `plan_buy` was exercised directly, and `fund_campaign_clock` needed banked progress (`turns = 1` vs `Farm`'s 2) so `GrandCanal` actually won `-o.turns` without the guard.
