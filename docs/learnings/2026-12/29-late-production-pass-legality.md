# Late production passes can undo an earlier legality check

**Date:** 2026-12-29  
**Context:** #3918 / PR #3920 (`Hard AI | Respect mission stops and moves when choosing Great Deed and Wonder production`)

## What happened

In Hard AI planning, `choose_missions()` queues `Order::PursueMission` stops and moves before `plan_cities()` runs, leaving the start-of-turn `PlayerView` city option list (`d.options`) stale for world wonders and Great Deed buildings closed on the same turn. Even after gating `goal_chain`, `choose_item_inner`, `plan_buy`, `plan_victory`, `defend_op`, and `abandon_wonder`, two late post-selection passes that run *after* routine production — plus fallback option filters inside `production.rs` — still iterated the unfiltered `d.options`:

1. **`fund_production_runway` (`funding.rs`) and `fund_campaign_clock` (`production.rs`), plus two other `gold_swap_allows` callers:** `o.yields.total.gold` quotes the city's current per-turn Gold while building `o.item` (not the finished building's future yield). In the stopped-Wonder runway fixture, `GrandCanal` and `Farm` both quoted the same current city Gold (1 Gold) and 2 turns, so nearly-finished `GrandCanal` won on `-o.turns` / `Reverse(o.item)` tiebreak. Because `d.producing == Some(best)`, `fund_production_runway` deleted the legal fallback `SetProduction` order and emitted nothing — leaving core's end-of-turn `prepare_city_production_with_planning` to drop the build with `"can no longer produce"`.
2. **`score_race::finish_for_score` (`score_race.rs`):** originally assumed unreachable because Blitz disabled missions, until `#3891` enabled missions in Blitz/score games. Near the turn limit, `scoring_build`'s `in_time` filter saw a nearly-finished closed Wonder (`turns = 1 <= left`), deleted `plan_cities`'s legal non-scoring fallback, and emitted nothing — again causing an end-of-turn `"can no longer produce"` drop.
3. **Egypt food-override fallback (`production.rs`):** filtered out `ProductionItem::Building`, which still left `ProductionItem::Wonder` options open to selection.

## Takeaways

1. **Audit every post-selection rewrite pass, not just primary selectors.** Any pass that deletes or replaces an earlier `Order::SetProduction` from `d.options` (`fund_production_runway`, `fund_campaign_clock`, `score_race::finish_for_score`, emergency income swaps, faction reserve/food fallbacks) can undo an earlier legality filter — and feature changes like `#3891` can turn previously unreachable passes live.
2. **Put legality checks in shared option-eligibility predicates.** Gating `gold_swap_allows(city, item)` with `!self.mission_closed(city, item)` covers all four Gold-swap/fallback callers in one place instead of duplicating checks.
3. **Assert both `validate_orders` and `resolve_turn` `OrderFailed` events.** Deleting a legal fallback order leaves `validate_orders` clean while still causing an end-of-turn `"can no longer produce"` drop during resolution. Even with `abandon_wonder` widened to reconsider closed ongoing builds, do not assume every ongoing drop has a surviving replacement without checking the actual batch (archived rules-185 same-state replays cleared 19/20 drops with Industry and 17/20 with missions alone, leaving 4 unchanged drops under investigation).
4. **Verify each guard kills its mutation independently.** Calling `plan_cities()` alone let `plan_faction_goal` (`goal_chain`) mask `plan_buy`'s routine loop until `plan_buy` was exercised directly, and `fund_campaign_clock` needed banked progress (`turns = 1` vs `Farm`'s 2) so `GrandCanal` actually won `-o.turns` without the guard.
