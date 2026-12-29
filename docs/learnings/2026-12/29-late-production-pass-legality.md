# Late production passes can undo an earlier legality check

**Date:** 2026-12-29  
**Context:** #3918 / PR #3920 (`Hard AI | Respect mission stops and moves when choosing Great Deed and Wonder production`)

## What happened

In Hard AI planning, `choose_missions()` queues `Order::PursueMission` stops and moves before `plan_cities()` runs, leaving the start-of-turn `PlayerView` city option list (`d.options`) stale for world wonders and Great Deed buildings closed on the same turn. Even after gating `goal_chain`, `choose_item_inner`, `plan_buy`, `plan_victory`, `defend_op`, and `abandon_wonder`, late Gold-swap fallbacks that run *after* routine production — specifically `fund_production_runway` (`funding.rs`) and `fund_campaign_clock` (`production.rs`), plus two other `gold_swap_allows` callers — still iterated the unfiltered `d.options`.

When `fund_production_runway` paused an unfunded troop fallback in a city that was *already* building a nearly-finished closed world wonder (`GrandCanal`, `+2` Gold), it picked the closed wonder as the highest-Gold non-unit option, saw `d.producing == Some(best)`, deleted the legal fallback `SetProduction` order, and emitted nothing — leaving core's end-of-turn `prepare_city_production_with_planning` to drop the build with `"can no longer produce"`.

## Takeaways

1. **Audit every post-selection rewrite pass, not just primary selectors.** Any pass that deletes or replaces an earlier `Order::SetProduction` from `d.options` (runway pauses, campaign clock funding, emergency income swaps, India reserve fallbacks) can undo an earlier legality filter.
2. **Put legality checks in shared option-eligibility predicates.** Gating `gold_swap_allows(city, item)` with `!self.mission_closed(city, item)` covers all four Gold-swap/fallback callers in one place instead of duplicating checks.
3. **Assert both `validate_orders` and `resolve_turn` `OrderFailed` events.** Deleting a legal fallback order leaves `validate_orders` clean while still causing an end-of-turn `"can no longer produce"` drop during resolution.
4. **Verify each guard fails first without masking.** Calling `plan_cities()` alone let `plan_faction_goal` (`goal_chain`) mask `plan_buy`'s routine loop until earlier passes were proven silent on the test item.
