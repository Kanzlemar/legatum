//! Step 1 diagnostic test fixtures for issue #4050 (part of #3894):
//! measuring overcommitted and missed Steel when planning Siege under Industry (revalidated at
//! rules 192 after #3959 and #3916).
//!
//! Temporary test-only fixtures on scratch branch `gemini/bench-4050-fixtures192` (base
//! `62201089904dda7ae6b2ef2d21e17e62d29863b9`, rules 192). No production logic changes, no
//! observer, no simulation games. Every fixture constructs a real `GameState` with six distinct
//! random civilizations drawn from the full 13-faction roster (`Faction::ALL`) with no pins,
//! replacements, exclusions, or seed shopping, derives real `PlayerView`s through core, exercises
//! the actual planner forecasts/purchases and `supply::within_budget`, and validates/resolves real
//! order batches through `legatum_core::validate_orders` and `legatum_core::resolve_turn`.

use crate::campaign::{Campaign, CampaignEnd};
use crate::scripted::Planner;
use crate::siege_buy::CoverUse;
use crate::supply::{spare_after_with_machines, within_budget};
use crate::supply_value::industry_building_reserve_after;
use crate::{Knobs, ScriptedBrain};
use legatum_core::diplomacy::RelationState;
use legatum_core::game::{blank_game, spawn_unit};
use legatum_core::industry::{self, ManufacturedGood};
use legatum_core::resources::{self, Resource, SupplyUser};
use legatum_core::rng::{Rng, purpose};
use legatum_core::rules::cities::found_city;
use legatum_core::state::{Aircraft, GameSetup, GameState, Map};
use legatum_core::view::{PlayerView, player_view, public_view, tactical_view};
use legatum_core::{
    AiDifficulty, BuildingKind, CityId, Event, Faction, Hex, Order, PlayerId, ProductionItem,
    TeamId, TechId, Terrain, UnitId, UnitKind, data, resolve_turn, validate_orders, visibility,
};
use std::collections::{BTreeMap, BTreeSet};

/// First seed of #4050's preregistered range (`1531001..=1531096`). Used directly without seed
/// search or rerolling for single-draw war/supply fixtures.
const BASE_SEED: u64 = 1_531_001;

/// Fixed predeclared small block (`1531001..=1531012`, 12 consecutive draws in order, 72 seats
/// total) used for unbiased peace-buyer assertions with zero seed search, rerolling, or roster
/// filtering. Every draw keeps all six distinct random civilizations from `Faction::ALL`.
const PEACE_SEED_BLOCK: std::ops::RangeInclusive<u64> = 1_531_001..=1_531_012;

fn at(col: i32, row: i32) -> Hex {
    Hex::from_offset(col, row)
}

/// Unbiased Fisher-Yates shuffle of the full 13-faction roster (`Faction::ALL`), matching
/// `crates/sim/src/runner.rs::shuffle_factions` (stream 9), to draw six distinct random
/// civilizations with no pins, replacements, exclusions, or seed shopping.
fn six_random_factions(seed: u64) -> [Faction; 6] {
    let mut pool = Faction::ALL;
    let mut rng = Rng::derive(seed, &[purpose::SETUP, 9]);
    for i in (1..pool.len()).rev() {
        let j = rng.range(0, i as i64) as usize;
        pool.swap(i, j);
    }
    let roster: [Faction; 6] = std::array::from_fn(|i| pool[i]);
    let distinct: BTreeSet<Faction> = roster.into_iter().collect();
    assert_eq!(distinct.len(), 6, "six distinct civilizations required");
    roster
}

fn explore_all(state: &mut GameState) {
    for p in &mut state.players {
        for i in 0..state.map.len() {
            p.explored.set(i);
        }
    }
}

fn found_city_at(state: &mut GameState, owner: PlayerId, pos: Hex) -> CityId {
    let settler = spawn_unit(state, owner, UnitKind::Settler, pos);
    found_city(state, settler, &mut Vec::new()).expect("found city")
}

/// Build a real 6-player `GameState` with six distinct random civilizations from `Faction::ALL`,
/// Hard AI on every seat, deals enabled, and Industry set to `industry`.
///
/// Seat `me` gets its capital at `(4, 8)`; `enemy` gets a walled city at `(12, 8)` (distance 8,
/// within `SIEGE_RADIUS + 5`); the remaining four civilizations sit on the right half of the map
/// so all six empires are alive and met without interfering with the test frontline.
fn new_six_civ_state(
    seed: u64,
    me: PlayerId,
    enemy: PlayerId,
    industry_on: bool,
    at_war: bool,
) -> (GameState, CityId, CityId) {
    assert_ne!(me, enemy);
    let roster = six_random_factions(seed);
    let mut setup = GameSetup::all_ai(seed);
    setup.width = 40;
    setup.height = 24;
    setup.players.truncate(6);
    setup.deals = true;
    setup.barbarians = false;
    setup.industry = industry_on;
    for (i, (&faction, ps)) in roster.iter().zip(&mut setup.players).enumerate() {
        ps.faction = faction;
        ps.team = TeamId(i as u8);
        ps.difficulty = AiDifficulty::Hard;
    }
    let setup = industry::apply(&setup);
    assert_eq!(setup.players.len(), 6);
    assert_eq!(setup.rule_experiments.industry, industry_on);

    let mut state = blank_game(&setup, Map::new(40, 24, Terrain::Grassland));
    state.turn = 60;

    // Place capitals for all 6 seats. `me` is at (4, 8), `enemy` at (12, 8), others far away.
    let mut other_sites = [at(24, 4), at(32, 4), at(24, 18), at(32, 18)].into_iter();
    let mut me_cap = CityId(0);
    let mut enemy_city = CityId(0);
    for seat in 0..6u8 {
        let pid = PlayerId(seat);
        let pos = if pid == me {
            at(4, 8)
        } else if pid == enemy {
            at(12, 8)
        } else {
            other_sites.next().expect("other capital site")
        };
        let cid = found_city_at(&mut state, pid, pos);
        if pid == me {
            me_cap = cid;
        } else if pid == enemy {
            enemy_city = cid;
        }
    }

    // Grant baseline siege + Iron techs to `me`.
    {
        let p = state.player_mut(me);
        p.gold = 2000;
        for tech in [
            TechId::BronzeWorking,
            TechId::IronWorking,
            TechId::Masonry,
            TechId::Mathematics,
        ] {
            p.techs.insert(tech);
        }
    }

    // Wall the enemy target city and garrison it with one Spearman.
    {
        let c = state.cities.get_mut(&enemy_city).expect("enemy city");
        c.buildings.insert(BuildingKind::Walls);
        c.walls_level = 1;
        let epos = c.pos;
        spawn_unit(&mut state, enemy, UnitKind::Spearman, epos);
    }

    // Meet all teams and optionally set war between `me` and `enemy`.
    let teams = state.teams();
    if let Some(d) = state.diplomacy.as_mut() {
        d.meet_all(&teams);
        if at_war
            && let Some(rel) = d
                .relations
                .iter_mut()
                .find(|r| r.between(TeamId(me.0), TeamId(enemy.0)))
        {
            rel.state = RelationState::War;
            rel.effective_turn = 1;
        }
    }

    // Expand `me`'s home territory around (4, 8) out to col 8 so frontline units stand in own land.
    for col in 1..=8 {
        for row in 4..=12 {
            let h = at(col, row);
            if let Some(t) = state.map.get_mut(h)
                && t.owner.is_none()
            {
                t.owner = Some(me);
                t.city = Some(me_cap);
            }
        }
    }

    visibility::update_explored(&mut state);
    explore_all(&mut state);
    resources::update_supply(&mut state, &mut Vec::new());
    (state, me_cap, enemy_city)
}

/// Add extra cities for `me` on the far left/bottom-left (well away from the frontline) so each
/// Forge/Factory lives in a real city with Workshop + Forge (and optional Factory).
fn add_industrial_city(
    state: &mut GameState,
    me: PlayerId,
    pos: Hex,
    with_forge: bool,
    with_factory: bool,
) -> CityId {
    let cid = found_city_at(state, me, pos);
    let c = state.cities.get_mut(&cid).expect("industrial city");
    c.population = 6;
    c.buildings.insert(BuildingKind::Workshop);
    if with_forge || with_factory {
        c.buildings.insert(BuildingKind::Forge);
    }
    if with_factory {
        c.buildings.insert(BuildingKind::Factory);
    }
    cid
}

/// Place real Iron deposits on `me`'s own land tiles (away from cities and frontline unit slots).
fn place_own_resource(
    state: &mut GameState,
    me: PlayerId,
    resource: Resource,
    improved: bool,
    hex: Hex,
) {
    let owner_city = state
        .cities_of(me)
        .next()
        .expect("player must own at least one city")
        .id;
    let t = state.map.get_mut(hex).expect("deposit hex in bounds");
    t.owner = Some(me);
    t.city = Some(owner_city);
    t.resource = Some(resource);
    t.improved = improved;
    t.terrain_improvement = None;
    t.pillaged = false;
}

/// Configure exact real-core `(iron_spare, steel_spare)` under Industry mode for ANY drawn
/// faction in `me` (accounting for Germany's `2x` deposit supply without faking supply!).
///
/// Extra Forges live in real rear cities; any Steel-holding units used to balance Germany's even
/// deposit totals (or to create `steel_spare <= 0`) are real `Knight`s placed far from the
/// frontline so they never enter `plan_siege_buys`'s force radius (`SIEGE_RADIUS + 5 = 14`).
fn configure_industry_iron_and_steel(
    state: &mut GameState,
    me: PlayerId,
    me_cap: CityId,
    target_iron_spare: i32,
    target_steel_spare: i32,
) {
    let is_germany = state.player(me).faction == Faction::Germany;
    let deposit_slots = [at(1, 2), at(2, 2), at(3, 2), at(1, 3), at(2, 3), at(3, 3)];
    let rear_city_slots = [at(4, 15), at(4, 21), at(12, 21), at(18, 21)];
    let rear_knight_slots = [at(1, 22), at(2, 22), at(3, 22), at(1, 21)];

    // Choose real deposits, real Forges, and real rear Steel users (Knights) matching core rules:
    // unmined Iron = 2 (4 for Germany), mined Iron = 3 (6 for Germany), Forge = -1 Iron / +1 Steel.
    let (unmined_iron, mined_iron, forges, rear_knights): (usize, usize, usize, usize) =
        match (target_iron_spare, target_steel_spare, is_germany) {
            // 0 Iron / 2 Steel
            (0, 2, false) => (1, 0, 2, 0), // 2 Iron - 2 Forges = 0 Iron; 2 Steel - 0 = 2 Steel
            (0, 2, true) => (1, 0, 4, 2),  // 4 Iron - 4 Forges = 0 Iron; 4 Steel - 2 Knights = 2
            // 2 Iron / 1 Steel
            (2, 1, false) => (0, 1, 1, 0), // 3 Iron - 1 Forge = 2 Iron; 1 Steel - 0 = 1 Steel
            (2, 1, true) => (1, 0, 2, 1),  // 4 Iron - 2 Forges = 2 Iron; 2 Steel - 1 Knight = 1
            // 6 Iron / 1 Steel (Claude 8181238311 6-unit overcommitment escalation)
            (6, 1, false) => (2, 1, 1, 0), // 7 Iron - 1 Forge = 6 Iron; 1 Steel - 0 = 1 Steel
            (6, 1, true) => (2, 0, 2, 1),  // 8 Iron - 2 Forges = 6 Iron; 2 Steel - 1 Knight = 1
            // 2 Iron / 0 Steel (1 Forge whose Steel is used by 1 Knight)
            (2, 0, false) => (0, 1, 1, 1), // 3 Iron - 1 Forge = 2 Iron; 1 Steel - 1 Knight = 0
            (2, 0, true) => (1, 0, 2, 2),  // 4 Iron - 2 Forges = 2 Iron; 2 Steel - 2 Knights = 0
            // 3 Iron / 0 Steel (no Forge at all -> steel_supply = 0)
            (3, 0, false) => (0, 1, 0, 0), // 3 Iron - 0 Forges = 3 Iron; 0 Steel
            (3, 0, true) => (0, 1, 3, 3),  // 6 Iron - 3 Forges = 3 Iron; 3 Steel - 3 Knights = 0
            // 2 Iron / -1 Steel (negative Steel balance)
            (2, -1, false) => (0, 1, 1, 2), // 3 Iron - 1 Forge = 2 Iron; 1 Steel - 2 Knights = -1
            (2, -1, true) => (1, 0, 2, 3),  // 4 Iron - 2 Forges = 2 Iron; 2 Steel - 3 Knights = -1
            // 1 Iron / 1 Steel (Rome pending-Forge rebuild)
            (1, 1, false) => (1, 0, 1, 0), // 2 Iron - 1 Forge = 1 Iron; 1 Steel
            (1, 1, true) => (1, 0, 3, 2),  // 4 Iron - 3 Forges = 1 Iron; 3 Steel - 2 Knights = 1
            // 3 Iron / 1 Steel (Rome waiting-Forge over-promise)
            (3, 1, false) => (2, 0, 1, 0), // 4 Iron - 1 Forge = 3 Iron; 1 Steel
            (3, 1, true) => (0, 1, 3, 2),  // 6 Iron - 3 Forges = 3 Iron; 3 Steel - 2 Knights = 1
            other => panic!("unsupported (iron_spare, steel_spare, is_germany) tuple: {other:?}"),
        };

    let mut d_idx = 0;
    for _ in 0..unmined_iron {
        place_own_resource(state, me, Resource::Iron, false, deposit_slots[d_idx]);
        d_idx += 1;
    }
    for _ in 0..mined_iron {
        place_own_resource(state, me, Resource::Iron, true, deposit_slots[d_idx]);
        d_idx += 1;
    }

    if forges >= 1 {
        let cap = state.cities.get_mut(&me_cap).expect("me cap");
        cap.population = 6;
        cap.buildings.insert(BuildingKind::Workshop);
        cap.buildings.insert(BuildingKind::Forge);
    }
    for slot in rear_city_slots.iter().take(forges.saturating_sub(1)) {
        add_industrial_city(state, me, *slot, true, false);
    }
    for slot in rear_knight_slots.iter().take(rear_knights) {
        let t = state.map.get_mut(*slot).expect("rear knight tile");
        t.owner = Some(me);
        t.city = Some(me_cap);
        spawn_unit(state, me, UnitKind::Knight, *slot);
    }

    visibility::update_explored(state);
    explore_all(state);
    resources::update_supply(state, &mut Vec::new());

    let view = player_view(state, me);
    assert_eq!(
        iron_spare(&view),
        target_iron_spare,
        "core iron_spare mismatch for faction {:?}",
        state.player(me).faction
    );
    assert_eq!(
        steel_spare(&view),
        Some(target_steel_spare),
        "core steel_spare mismatch for faction {:?}",
        state.player(me).faction
    );
}

fn iron_spare(view: &PlayerView) -> i32 {
    view.supply
        .iter()
        .find(|s| s.resource == Resource::Iron)
        .map_or(0, |s| s.spare)
}

fn steel_spare(view: &PlayerView) -> Option<i32> {
    view.industry.as_ref().map(|ind| ind.steel_spare())
}

/// Spawn `n` (2 or 6) uncovered Spearmen in `me`'s own territory at cols 7..=8, rows 7..=9
/// (distance 4–5 from enemy walled city at `(12, 8)` and off every own city tile).
fn spawn_frontline_spearmen(state: &mut GameState, me: PlayerId, n: usize) -> Vec<UnitId> {
    let slots = [at(8, 8), at(8, 7), at(8, 9), at(7, 8), at(7, 7), at(7, 9)];
    assert!(n <= slots.len());
    slots
        .into_iter()
        .take(n)
        .map(|pos| spawn_unit(state, me, UnitKind::Spearman, pos))
        .collect()
}

fn hard_planner<'a>(view: &'a PlayerView, war_target: Option<CityId>) -> Planner<'a> {
    let faction = view.faction_of(view.me);
    let mut p = Planner::new(view, Knobs::for_faction(faction), faction, 7);
    p.difficulty = AiDifficulty::Hard;
    p.decisions.refit_before_siege = 0;
    if let Some(target) = war_target {
        p.campaigns.active = Some(Campaign {
            target,
            start_turn: 1,
            committed: Vec::new(),
            deadline: None,
            expected_value: 0,
            target_was_unwalled: false,
            target_owner: None,
        });
    }
    p
}

fn siege_order_units(orders: &[Order]) -> Vec<UnitId> {
    orders
        .iter()
        .filter_map(|o| match o {
            Order::UpgradeSiege { unit } => Some(*unit),
            _ => None,
        })
        .collect()
}

fn assert_valid_and_resolve(
    state: &GameState,
    player: PlayerId,
    orders: Vec<Order>,
) -> (GameState, Vec<Event>) {
    let errors = validate_orders(state, player, &orders);
    assert!(
        errors.is_empty(),
        "expected valid batch, got core errors: {errors:?}\norders: {orders:?}"
    );
    let (next, events) = resolve_turn(state, &BTreeMap::from([(player, orders)]));
    let failed: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e, Event::OrderFailed { player: p, .. } if *p == player))
        .collect();
    assert!(
        failed.is_empty(),
        "expected clean resolution, got OrderFailed events: {failed:?}"
    );
    (next, events)
}

// ================================================================================================
// 1. Miscount A: 0 Iron / 2 Steel (underestimation / hidden legal cover) — forces of 2 and 6
// ================================================================================================

#[test]
fn miscount_zero_iron_two_steel_force_of_two_and_six() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    // --- Force of 2 ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 0, 2);
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        // Core checks each offer independently against spare Steel (2): both are legal at 0 Gold.
        assert_eq!(iron_spare(&view), 0);
        assert_eq!(steel_spare(&view), Some(2));
        for &uid in &force {
            let offer = view
                .units
                .iter()
                .find(|u| u.id == uid)
                .unwrap()
                .siege_offer
                .as_ref()
                .expect("core Siege offer");
            assert!(offer.blocker.is_none(), "unit {uid:?} should be unblocked");
            assert_eq!(offer.price.total, 0);
        }

        // Current behavior (reads raw Iron = 0): hides legal cover in forecasts and buys 0 Siege.
        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(
            !p.walls_are_a_price(),
            "current: walls_are_a_price reads Iron=0 -> false (fail-before expectation: true)"
        );
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 0,
                gold: 0
            },
            "current: add_siege_cover(allow_planned=true) reads Iron=0 -> 0 (fail-before expectation: planned=2)"
        );
        let mut sim_owned = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim_owned, target, &force, false),
            CoverUse::default(),
            "city_assault path (allow_planned=false) counts owned Siege only -> unchanged"
        );
        p.plan_siege_buys();
        assert!(
            siege_order_units(&p.orders).is_empty(),
            "current: plan_siege_buys reads Iron=0 -> 0 orders (fail-before expectation: 2 orders)"
        );

        // Fail-before expectation verified in core + budget: buying Siege for both units is legal.
        let expected_batch: Vec<Order> = force
            .iter()
            .map(|&unit| Order::UpgradeSiege { unit })
            .collect();
        assert_eq!(within_budget(&view, expected_batch.clone()), expected_batch);
        let (next, _) = assert_valid_and_resolve(&state, me, expected_batch);
        assert!(force.iter().all(|id| next.units[id].siege));
        let next_view = player_view(&next, me);
        assert_eq!(iron_spare(&next_view), 0);
        assert_eq!(steel_spare(&next_view), Some(0));
    }

    // --- Force of 6 ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 0, 2);
        let force = spawn_frontline_spearmen(&mut state, me, 6);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        // Current: walls_are_a_price=false (fail-before expectation: true, since 2 Steel covers 2).
        assert!(!p.walls_are_a_price());
        // Limitation (Claude 8181238311): even AFTER fixing add_siege_cover to read Steel=2,
        // an uncovered force of 6 STILL returns planned=0 because of all-or-nothing (0 + 2 < 6).
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default()
        );
        // Current: plan_siege_buys buys 0 (fail-before expectation: buys 2 of the 6).
        p.plan_siege_buys();
        assert!(siege_order_units(&p.orders).is_empty());

        // Core proof: 2 UpgradeSiege orders succeed, while a 3rd fails Steel validation.
        let two: Vec<Order> = force[..2]
            .iter()
            .map(|&unit| Order::UpgradeSiege { unit })
            .collect();
        assert_eq!(within_budget(&view, two.clone()), two);
        let (next, _) = assert_valid_and_resolve(&state, me, two);
        assert!(next.units[&force[0]].siege && next.units[&force[1]].siege);
        assert!(!next.units[&force[2]].siege);

        let three: Vec<Order> = force[..3]
            .iter()
            .map(|&unit| Order::UpgradeSiege { unit })
            .collect();
        let errs = validate_orders(&state, me, &three);
        assert_eq!(errs.len(), 1, "3rd UpgradeSiege exceeds 2 Steel: {errs:?}");
        assert_eq!(errs[0].index, 2);
    }
}

// ================================================================================================
// 2. Miscount B: 2 Iron / 1 Steel (overcommitment / double-promised Steel) — forces of 2 and 6,
//    plus 6 Iron / 1 Steel escalation on force of 6
// ================================================================================================

#[test]
fn miscount_two_iron_one_steel_force_of_two_and_six_plus_six_iron_escalation() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    // --- Force of 2 with 2 Iron / 1 Steel ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        assert_eq!(iron_spare(&view), 2);
        assert_eq!(steel_spare(&view), Some(1));
        // Core checks each offer alone -> BOTH offers are unblocked even though only 1 Steel exists.
        for &uid in &force {
            assert!(
                view.units
                    .iter()
                    .find(|u| u.id == uid)
                    .unwrap()
                    .siege_offer
                    .as_ref()
                    .unwrap()
                    .blocker
                    .is_none()
            );
        }

        // Current behavior (reads Iron=2): over-promises 2 Siege in forecasts and purchases.
        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(
            p.walls_are_a_price(),
            "current: walls_are_a_price reads Iron=2 -> true (fail-before expectation: false with 1 Steel)"
        );
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 2,
                gold: 0
            },
            "current: add_siege_cover double-promises the single Steel (fail-before expectation: planned=0)"
        );
        p.plan_siege_buys();
        let planned = siege_order_units(&p.orders);
        assert_eq!(
            planned.len(),
            2,
            "current: plan_siege_buys emits 2 UpgradeSiege orders (fail-before expectation: 1)"
        );
        // Both units are marked acted in the planner before within_budget runs!
        assert!(p.has_acted(planned[0]) && p.has_acted(planned[1]));

        // Unbudgeted batch fails core validation on index 1; within_budget drops index 1.
        let unbudgeted_errs = validate_orders(&state, me, &p.orders);
        assert_eq!(unbudgeted_errs.len(), 1, "{unbudgeted_errs:?}");
        assert_eq!(unbudgeted_errs[0].index, 1);

        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&planned[0]].siege);
        assert!(!next.units[&planned[1]].siege);
    }

    // --- Force of 6 with 2 Iron / 1 Steel ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let force = spawn_frontline_spearmen(&mut state, me, 6);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(
            p.walls_are_a_price(),
            "current: over-promises walls_are_a_price=true (fail-before expectation: false)"
        );
        // With 2 Iron < 6 wanted, all-or-nothing already returns planned=0 on a 6-unit force.
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default()
        );
        p.plan_siege_buys();
        let planned = siege_order_units(&p.orders);
        assert_eq!(planned.len(), 2, "current: over-commits 2 of 6");
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&planned[0]].siege);
        assert!(!next.units[&planned[1]].siege);
    }

    // --- Force of 6 escalation with 6 Iron / 1 Steel (Claude 8181238311) ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 6, 1);
        let force = spawn_frontline_spearmen(&mut state, me, 6);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(p.walls_are_a_price());
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 6,
                gold: 0
            },
            "current: 1 spare Steel with 6 spare Iron promises cover to ALL 6 units (fail-before expectation: 0)"
        );
        p.plan_siege_buys();
        let planned = siege_order_units(&p.orders);
        assert_eq!(planned.len(), 6, "current: emits 6 UpgradeSiege orders");
        assert!(planned.iter().all(|&id| p.has_acted(id)));

        let errs = validate_orders(&state, me, &p.orders);
        let err_indices: Vec<usize> = errs.iter().map(|e| e.index).collect();
        assert_eq!(err_indices, vec![1, 2, 3, 4, 5]);

        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&planned[0]].siege);
        assert!(planned[1..].iter().all(|id| !next.units[id].siege));
    }
}

// ================================================================================================
// 3. Existing cover (4 of 6 covered; 1 of 2 covered) + city_assault unchanged
// ================================================================================================

#[test]
fn existing_cover_changes_both_directions_and_leaves_city_assault_unchanged() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    // --- A: 0 Iron / 2 Steel on force of 6 where 4 already have built-in Siege (Riflemen) ---
    // Riflemen have built-in Siege and use Munitions (Niter + Coal), consuming neither Iron nor
    // Steel, so adding four Riflemen preserves the exact 0 Iron / 2 Steel balance.
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 0, 2);
        let slots = [at(8, 8), at(8, 7), at(8, 9), at(7, 8), at(7, 7), at(7, 9)];
        let mut force = Vec::new();
        for &pos in &slots[..4] {
            force.push(spawn_unit(&mut state, me, UnitKind::Rifleman, pos));
        }
        for &pos in &slots[4..] {
            force.push(spawn_unit(&mut state, me, UnitKind::Spearman, pos));
        }
        resources::update_supply(&mut state, &mut Vec::new());
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();
        assert_eq!(iron_spare(&view), 0);
        assert_eq!(steel_spare(&view), Some(2));

        let mut p = hard_planner(&view, Some(enemy_city));
        // Because own_siege() is non-empty, walls_are_a_price() is ALREADY true (Claude 8181238311).
        assert!(p.walls_are_a_price());
        // Current: add_siege_cover sees 4 real + 0 planned (reads Iron=0; fail-before expectation: real=4, planned=2).
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 4,
                planned: 0,
                gold: 0
            }
        );
        // city_assault path (allow_planned=false): real=4, planned=0 unchanged.
        let mut sim_assault = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim_assault, target, &force, false),
            CoverUse {
                real: 4,
                planned: 0,
                gold: 0
            }
        );
        // Current: plan_siege_buys buys 0 (fail-before expectation: buys 2 for the 2 uncovered Spearmen).
        p.plan_siege_buys();
        assert!(siege_order_units(&p.orders).is_empty());

        let expected = vec![
            Order::UpgradeSiege { unit: force[4] },
            Order::UpgradeSiege { unit: force[5] },
        ];
        let (next, _) = assert_valid_and_resolve(&state, me, expected);
        assert!(next.units[&force[4]].siege && next.units[&force[5]].siege);
    }

    // --- B: 2 Iron / 1 Steel on force of 6 where 4 already have built-in Siege and 2 lack it ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let slots = [at(8, 8), at(8, 7), at(8, 9), at(7, 8), at(7, 7), at(7, 9)];
        let mut force = Vec::new();
        for &pos in &slots[..4] {
            force.push(spawn_unit(&mut state, me, UnitKind::Rifleman, pos));
        }
        for &pos in &slots[4..] {
            force.push(spawn_unit(&mut state, me, UnitKind::Spearman, pos));
        }
        resources::update_supply(&mut state, &mut Vec::new());
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(p.walls_are_a_price());
        // Current: reads Iron=2 -> over-promises real=4, planned=2 (fail-before expectation: planned=0 because 4+1<6).
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 4,
                planned: 2,
                gold: 0
            }
        );
        p.plan_siege_buys();
        let planned = siege_order_units(&p.orders);
        assert_eq!(planned.len(), 2);
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&planned[0]].siege);
        assert!(!next.units[&planned[1]].siege);
    }

    // --- C: 2 Iron / 1 Steel on force of 2 where 1 already has built-in Siege and 1 lacks it ---
    // Only 1 Siege needed and 1 Steel spare -> no divergence!
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let covered = spawn_unit(&mut state, me, UnitKind::Rifleman, at(8, 8));
        let uncovered = spawn_unit(&mut state, me, UnitKind::Spearman, at(8, 7));
        resources::update_supply(&mut state, &mut Vec::new());
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &[covered, uncovered], true),
            CoverUse {
                real: 1,
                planned: 1,
                gold: 0
            }
        );
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders), vec![uncovered]);
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(budgeted, p.orders);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&uncovered].siege);
    }
}

// ================================================================================================
// 4. No Steel (0 spare Steel even with plentiful Iron)
// ================================================================================================

#[test]
fn no_steel_blocks_all_offers_even_with_plentiful_iron() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    for (iron_target, label) in [(3, "no Forges at all"), (2, "1 Forge used by 1 Knight")] {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, iron_target, 0);
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        assert_eq!(iron_spare(&view), iron_target, "{label}");
        assert_eq!(steel_spare(&view), Some(0), "{label}");
        for &uid in &force {
            let offer = view
                .units
                .iter()
                .find(|u| u.id == uid)
                .unwrap()
                .siege_offer
                .as_ref()
                .expect("offer present");
            assert!(
                offer.blocker.is_some(),
                "{label}: core must block Siege offer when steel_spare == 0"
            );
            assert!(!offer.waits_for_gold);
        }

        // Current AI does not over-commit because core blocked every offer.
        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(!p.walls_are_a_price(), "{label}");
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default(),
            "{label}"
        );
        p.plan_siege_buys();
        assert!(p.orders.is_empty(), "{label}");

        // Direct UpgradeSiege is dropped by within_budget and rejected by core.
        let illegal = vec![Order::UpgradeSiege { unit: force[0] }];
        assert!(within_budget(&view, illegal.clone()).is_empty(), "{label}");
        assert_eq!(validate_orders(&state, me, &illegal).len(), 1, "{label}");
        let (next, events) = resolve_turn(&state, &BTreeMap::from([(me, illegal)]));
        assert!(!next.units[&force[0]].siege, "{label}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::OrderFailed { player, .. } if *player == me)),
            "{label}: core must report OrderFailed"
        );
    }
}

// ================================================================================================
// 5. Location blocks and Gold block (non-reproducible under rules 186: SIEGE_BASE_GOLD == 0)
// ================================================================================================

#[test]
fn location_blocks_and_gold_block_not_reproducible_under_rules_186() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);
    let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
    configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
    // Set player gold to literally 0 to verify rules-186 Gold behavior.
    state.player_mut(me).gold = 0;

    // Unit 1: in own land (off any city tile) -> legal even at 0 Gold.
    let home_unit = spawn_unit(&mut state, me, UnitKind::Spearman, at(8, 8));
    // Unit 2: outside own territory (neutral tile between armies) -> location-blocked by core.
    let neutral_pos = at(10, 8);
    assert!(state.map.get(neutral_pos).unwrap().owner.is_none());
    let abroad_unit = spawn_unit(&mut state, me, UnitKind::Spearman, neutral_pos);
    // Unit 3: sole military unit on `me_cap` -> legal in core, skipped by plan_siege_buys garrison guard.
    let cap_pos = state.cities[&me_cap].pos;
    let solo_garrison = spawn_unit(&mut state, me, UnitKind::Spearman, cap_pos);

    let view = player_view(&state, me);
    let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

    // --- Gold block check (not reproducible in core rules 186) ---
    assert_eq!(data::SIEGE_BASE_GOLD, 0);
    for kind in UnitKind::ALL {
        if data::can_have_siege(kind) {
            assert_eq!(
                data::siege_gold(kind),
                0,
                "rules 186 has 0 Gold Siege price for {kind:?}"
            );
        }
    }
    let home_offer = view
        .units
        .iter()
        .find(|u| u.id == home_unit)
        .unwrap()
        .siege_offer
        .as_ref()
        .unwrap();
    assert_eq!(home_offer.price.total, 0);
    assert!(home_offer.blocker.is_none());
    assert!(
        !home_offer.waits_for_gold,
        "core rules 186 cannot produce a Gold-blocked SiegeOffer even at 0 Gold"
    );

    // --- Location block (outside own territory) ---
    let abroad_offer = view
        .units
        .iter()
        .find(|u| u.id == abroad_unit)
        .unwrap()
        .siege_offer
        .as_ref()
        .unwrap();
    assert!(
        abroad_offer
            .blocker
            .as_deref()
            .is_some_and(|b| b.contains("own territory")),
        "expected own-territory blocker, got {:?}",
        abroad_offer.blocker
    );
    assert!(!abroad_offer.waits_for_gold);
    assert_eq!(
        validate_orders(&state, me, &[Order::UpgradeSiege { unit: abroad_unit }]).len(),
        1
    );
    let (next_abroad, events_abroad) = resolve_turn(
        &state,
        &BTreeMap::from([(me, vec![Order::UpgradeSiege { unit: abroad_unit }])]),
    );
    assert!(!next_abroad.units[&abroad_unit].siege);
    assert!(
        events_abroad
            .iter()
            .any(|e| matches!(e, Event::OrderFailed { player, .. } if *player == me))
    );

    // Forecast on [home_unit, abroad_unit]: abroad_unit is blocked -> all-or-nothing returns 0!
    let p = hard_planner(&view, Some(enemy_city));
    let mut sim = view.clone();
    assert_eq!(
        p.add_siege_cover(&mut sim, target, &[home_unit, abroad_unit], true),
        CoverUse::default()
    );

    // --- Solo city garrison AI block vs core legality ---
    let garrison_offer = view
        .units
        .iter()
        .find(|u| u.id == solo_garrison)
        .unwrap()
        .siege_offer
        .as_ref()
        .unwrap();
    assert!(
        garrison_offer.blocker.is_none(),
        "core allows Siege on a solo garrison at 0 Gold"
    );
    // Note: walls_are_a_price counts [home_unit, solo_garrison] = 2 (over-promising on 2 Iron / 1 Steel),
    // while plan_siege_buys refuses to strip the city's last military unit and only buys home_unit!
    let mut p = hard_planner(&view, Some(enemy_city));
    assert!(p.walls_are_a_price());
    p.plan_siege_buys();
    assert_eq!(
        siege_order_units(&p.orders),
        vec![home_unit],
        "plan_siege_buys skips abroad_unit (core location block) and solo_garrison (AI garrison guard)"
    );
    let (next, _) = assert_valid_and_resolve(&state, me, p.orders);
    assert!(next.units[&home_unit].siege);
    assert!(!next.units[&abroad_unit].siege);
    assert!(!next.units[&solo_garrison].siege);
}

// ================================================================================================
// 6. Earlier Knight build ordered before Siege (BuyItem, SetProduction, and already-producing)
// ================================================================================================

#[test]
fn earlier_knight_build_before_siege_evicted_by_budget_and_forecast_exposure() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);
    let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
    state.player_mut(me).techs.insert(TechId::Horsemanship);
    state.player_mut(me).techs.insert(TechId::Chivalry);
    state.player_mut(me).gold = 5000;
    configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
    let force = spawn_frontline_spearmen(&mut state, me, 2);
    let view = player_view(&state, me);
    let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();
    let knight_item = ProductionItem::Unit {
        unit: UnitKind::Knight,
    };

    // --- Sub-case A: Earlier BuyItem { Knight } already accepted in p.orders ---
    {
        let buy_knight = Order::BuyItem {
            city: me_cap,
            item: knight_item,
        };
        assert_eq!(
            within_budget(&view, vec![buy_knight.clone()]),
            vec![buy_knight.clone()]
        );
        // After the earlier BuyItem Knight, Steel left in supply::budget is 0 (Machines spare <= 0
        // and adding any UpgradeSiege would displace BuyItem Knight).
        let (next_knight, _) = assert_valid_and_resolve(&state, me, vec![buy_knight.clone()]);
        assert!(
            next_knight
                .units
                .values()
                .any(|u| u.owner == me && u.kind == UnitKind::Knight),
            "earlier BuyItem Knight is valid alone"
        );

        let mut p = hard_planner(&view, Some(enemy_city));
        p.orders.push(buy_knight.clone());

        // Exposure recorded per Claude 8181238311 item 1: view.industry.steel_spare() is STILL 1
        // because BuyItem Knight lives in p.orders, not in the start-of-turn view.
        assert_eq!(steel_spare(&view), Some(1));
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 2,
                gold: 0
            },
            "current forecast reads Iron=2 and ignores earlier BuyItem Knight"
        );

        // Current plan_siege_buys ignores earlier p.orders and Iron=2 appends 2 UpgradeSiege orders.
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders).len(), 2);

        // Final within_budget runs UpgradeSiege BEFORE city BuyItem -> keeps 1 Siege, EVICTS Knight!
        let budgeted = within_budget(&view, p.orders.clone());
        assert!(
            !budgeted.contains(&buy_knight),
            "current: within_budget drops earlier BuyItem Knight in favor of UpgradeSiege: {budgeted:?}"
        );
        assert_eq!(siege_order_units(&budgeted).len(), 1);
        let (next_evicted, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(
            !next_evicted
                .units
                .values()
                .any(|u| u.owner == me && u.kind == UnitKind::Knight),
            "Knight was evicted before core resolution"
        );

        // Core proof on unbudgeted [BuyItem Knight, UpgradeSiege]: core resolves unit orders before
        // city orders, so index 1 (UpgradeSiege) passes and index 0 (BuyItem Knight) fails!
        let unbudgeted_pair = vec![buy_knight.clone(), Order::UpgradeSiege { unit: force[0] }];
        let errs = validate_orders(&state, me, &unbudgeted_pair);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(errs[0].index, 0, "BuyItem Knight fails after UpgradeSiege");
    }

    // --- Sub-case B: Earlier SetProduction { Knight } already accepted in p.orders ---
    {
        let train_knight = Order::SetProduction {
            city: me_cap,
            item: knight_item,
        };
        assert_eq!(
            within_budget(&view, vec![train_knight.clone()]),
            vec![train_knight.clone()]
        );
        let (next_train, _) = assert_valid_and_resolve(&state, me, vec![train_knight.clone()]);
        assert_eq!(next_train.cities[&me_cap].producing, Some(knight_item));

        let mut p = hard_planner(&view, Some(enemy_city));
        p.orders.push(train_knight.clone());
        p.plan_siege_buys();
        let budgeted = within_budget(&view, p.orders.clone());
        assert!(
            !budgeted.contains(&train_knight),
            "current: within_budget drops earlier SetProduction Knight: {budgeted:?}"
        );
        assert_eq!(siege_order_units(&budgeted).len(), 1);
    }

    // --- Sub-case C: Knight ALREADY producing at turn start (steel_reserved == 1 -> steel_spare == 0) ---
    {
        let mut reserved_state = state.clone();
        reserved_state.cities.get_mut(&me_cap).unwrap().producing = Some(knight_item);
        let reserved_view = player_view(&reserved_state, me);
        assert_eq!(iron_spare(&reserved_view), 2);
        assert_eq!(reserved_view.industry.as_ref().unwrap().steel_reserved, 1);
        assert_eq!(steel_spare(&reserved_view), Some(0));
        for &uid in &force {
            assert!(
                reserved_view
                    .units
                    .iter()
                    .find(|u| u.id == uid)
                    .unwrap()
                    .siege_offer
                    .as_ref()
                    .unwrap()
                    .blocker
                    .is_some(),
                "turn-start Knight build reserves the sole Steel and blocks Siege offers in core"
            );
        }
    }
}

// ================================================================================================
// 7. Later UpgradeUnit evicts accepted Siege + AI upgrade priority vs core list order
// ================================================================================================

#[test]
fn later_upgrade_evicts_siege_and_ai_priority_differs_from_core_list_order() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);
    let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
    state.player_mut(me).techs.insert(TechId::Horsemanship);
    state.player_mut(me).techs.insert(TechId::Chivalry);
    state.player_mut(me).gold = 5000;
    configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);

    // Unit A (Spearman near walled target): eligible for UpgradeSiege (1 Steel).
    let siege_unit = spawn_unit(&mut state, me, UnitKind::Spearman, at(8, 8));
    // Unit B (Cataphract in own territory, outside plan_siege_buys radius > 14 from enemy at (12,8)):
    // its single next upgrade step is Knight (1 Steel; no free intermediate step).
    let rear_pos = at(1, 20);
    {
        let t = state.map.get_mut(rear_pos).unwrap();
        t.owner = Some(me);
        t.city = Some(me_cap);
    }
    let upgrade_unit = spawn_unit(&mut state, me, UnitKind::Cataphract, rear_pos);
    assert!(
        rear_pos.distance(state.cities[&enemy_city].pos) > 14,
        "Cataphract sits outside plan_siege_buys force radius"
    );

    let view = player_view(&state, me);
    assert_eq!(iron_spare(&view), 2);
    assert_eq!(steel_spare(&view), Some(1));
    assert_eq!(
        view.units
            .iter()
            .find(|u| u.id == upgrade_unit)
            .unwrap()
            .upgrade_to,
        Some(UnitKind::Knight)
    );

    // Run actual planner passes in live order (scripted.rs:703-704):
    // 1) plan_siege_buys runs FIRST -> emits UpgradeSiege { siege_unit }, marks siege_unit acted.
    let mut p = hard_planner(&view, Some(enemy_city));
    p.plan_siege_buys();
    assert_eq!(
        p.orders,
        vec![Order::UpgradeSiege { unit: siege_unit }],
        "plan_siege_buys emits Siege first (would STILL emit it even with exact Steel=1!)"
    );
    assert!(p.has_acted(siege_unit));

    // 2) plan_modernization runs LATER (inside plan_cities): checks within_budget([Siege, Upgrade])
    //    contains Upgrade -> TRUE, because AI within_budget prioritizes UpgradeUnit over UpgradeSiege!
    p.plan_modernization();
    let siege_order = Order::UpgradeSiege { unit: siege_unit };
    let upgrade_order = Order::UpgradeUnit { unit: upgrade_unit };
    assert_eq!(
        p.orders,
        vec![siege_order.clone(), upgrade_order.clone()],
        "p.orders holds Siege at index 0 and later UpgradeUnit at index 1"
    );

    // --- Distinction 1: AI within_budget puts UpgradeUnit ahead of UpgradeSiege regardless of order ---
    let ai_budgeted = within_budget(&view, p.orders.clone());
    assert_eq!(
        ai_budgeted,
        vec![upgrade_order.clone()],
        "AI within_budget evicts earlier UpgradeSiege in favor of later UpgradeUnit"
    );

    // --- Distinction 2: Core validates and resolves unit orders in EXACT LIST ORDER ---
    // List order [Siege, Upgrade]: index 0 (Siege) SUCCEEDS, index 1 (Cataphract -> Knight) FAILS!
    let core_errs_siege_first = validate_orders(&state, me, &p.orders);
    assert_eq!(core_errs_siege_first.len(), 1, "{core_errs_siege_first:?}");
    assert_eq!(
        core_errs_siege_first[0].index, 1,
        "core list order: Siege at index 0 wins, Cataphract->Knight at index 1 fails"
    );
    let (next_siege_first, ev_sf) = resolve_turn(&state, &BTreeMap::from([(me, p.orders.clone())]));
    assert!(next_siege_first.units[&siege_unit].siege);
    assert_eq!(
        next_siege_first.units[&upgrade_unit].kind,
        UnitKind::Cataphract
    );
    assert!(
        ev_sf
            .iter()
            .any(|e| matches!(e, Event::OrderFailed { player, .. } if *player == me))
    );

    // Reversed list order [Upgrade, Siege]: index 0 (Upgrade) SUCCEEDS, index 1 (Siege) FAILS!
    let reversed = vec![upgrade_order.clone(), siege_order.clone()];
    let core_errs_upgrade_first = validate_orders(&state, me, &reversed);
    assert_eq!(
        core_errs_upgrade_first.len(),
        1,
        "{core_errs_upgrade_first:?}"
    );
    assert_eq!(
        core_errs_upgrade_first[0].index, 1,
        "core list order: UpgradeUnit at index 0 wins, Siege at index 1 fails"
    );
    let (next_upgrade_first, ev_uf) = resolve_turn(&state, &BTreeMap::from([(me, reversed)]));
    assert_eq!(
        next_upgrade_first.units[&upgrade_unit].kind,
        UnitKind::Knight
    );
    assert!(!next_upgrade_first.units[&siege_unit].siege);
    assert!(
        ev_uf
            .iter()
            .any(|e| matches!(e, Event::OrderFailed { player, .. } if *player == me))
    );

    // AI's final budgeted batch [UpgradeUnit] is valid and resolves cleanly (Siege was evicted,
    // leaving siege_unit with no order despite p.has_acted(siege_unit) == true).
    let (next_budgeted, _) = assert_valid_and_resolve(&state, me, ai_budgeted);
    assert_eq!(next_budgeted.units[&upgrade_unit].kind, UnitKind::Knight);
    assert!(!next_budgeted.units[&siege_unit].siege);

    // Bonus multi-step observation: with a Horseman (Horseman -> free Cataphract -> 1-Steel Knight),
    // core list order [UpgradeSiege, UpgradeUnit(Horseman)] succeeds for BOTH orders by falling
    // back Horseman to Cataphract (0 Steel), whereas AI within_budget evicts Siege so Horseman
    // jumps straight to Knight!
    let mut multi_state = state.clone();
    multi_state.units.get_mut(&upgrade_unit).unwrap().kind = UnitKind::Horseman;
    let multi_view = player_view(&multi_state, me);
    assert_eq!(
        within_budget(
            &multi_view,
            vec![siege_order.clone(), upgrade_order.clone()]
        ),
        vec![upgrade_order.clone()]
    );
    let (next_multi, _) =
        assert_valid_and_resolve(&multi_state, me, vec![siege_order, upgrade_order]);
    assert!(next_multi.units[&siege_unit].siege);
    assert_eq!(
        next_multi.units[&upgrade_unit].kind,
        UnitKind::Cataphract,
        "core list order stepped Horseman down to free Cataphract after earlier Siege took Steel"
    );
}

// ================================================================================================
// 8. Stored destination movement vs planner `acted` + resting heal + OrderTrace
// ================================================================================================

#[test]
fn dropped_siege_acted_unit_vs_stored_destination_movement_and_actual_resolution() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    // --- Sub-case A: Dropped unit has a real stored destination (`goto`) from prior-turn MoveUnit ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);

        // Unit A starts at (8, 8) (distance 4 from enemy city at (12, 8) -> ordered first by plan_siege_buys).
        // Unit B starts at (5, 7) and marches toward (8, 7) (3 tiles away): Turn T moves B to (6, 7)
        // with stored goto = Some((8, 7)), still inside own territory!
        let unit_a = spawn_unit(&mut state, me, UnitKind::Spearman, at(8, 8));
        let unit_b = spawn_unit(&mut state, me, UnitKind::Spearman, at(5, 7));
        let dest = at(8, 7);
        let (state_t1, _) = assert_valid_and_resolve(
            &state,
            me,
            vec![Order::MoveUnit {
                unit: unit_b,
                to: dest,
            }],
        );
        let b_pos_t1 = state_t1.units[&unit_b].pos;
        assert_ne!(
            b_pos_t1,
            at(5, 7),
            "Turn T moved unit_b one step toward dest"
        );
        assert_ne!(b_pos_t1, dest, "unit_b has not yet arrived at dest");
        assert_eq!(
            state_t1.units[&unit_b].goto,
            Some(dest),
            "core retained unit_b's stored destination for Turn T+1"
        );
        assert_eq!(state_t1.map.get(b_pos_t1).unwrap().owner, Some(me));

        // Turn T+1: plan_siege_buys over-commits both A and B (2 Iron / 1 Steel) and marks BOTH acted.
        let view_t1 = player_view(&state_t1, me);
        assert_eq!(iron_spare(&view_t1), 2);
        assert_eq!(steel_spare(&view_t1), Some(1));
        let mut p = hard_planner(&view_t1, Some(enemy_city));
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders), vec![unit_a, unit_b]);
        assert!(p.has_acted(unit_a) && p.has_acted(unit_b));

        // plan_military does NOT replan unit_b because p.has_acted(unit_b) == true.
        p.plan_military();
        let b_orders_before_budget: Vec<&Order> = p
            .orders
            .iter()
            .filter(|o| legatum_core::rules::units::order_unit(o) == Some(unit_b))
            .collect();
        assert_eq!(
            b_orders_before_budget,
            vec![&Order::UpgradeSiege { unit: unit_b }]
        );

        // Final budget drops unit_b's UpgradeSiege -> final batch has NO order at all for unit_b!
        let budgeted = within_budget(&view_t1, p.orders.clone());
        assert!(
            budgeted
                .iter()
                .all(|o| legatum_core::rules::units::order_unit(o) != Some(unit_b)),
            "unit_b receives no order after within_budget drops its UpgradeSiege"
        );

        // Core resolution: unit_b DOES NOT STAND STILL — it advances along its stored goto!
        let (state_t2, _) = assert_valid_and_resolve(&state_t1, me, budgeted);
        assert!(state_t2.units[&unit_a].siege);
        assert!(!state_t2.units[&unit_b].siege);
        assert_ne!(
            state_t2.units[&unit_b].pos, b_pos_t1,
            "stored-destination unit moved despite being marked acted and having its Siege dropped"
        );
    }

    // --- Sub-case B & C: No stored destination (goto == None) -> stays put vs heals when damaged ---
    for (start_hp, expect_heal) in [(data::UNIT_HP, false), (60, true)] {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let unit_a = spawn_unit(&mut state, me, UnitKind::Spearman, at(8, 8));
        let unit_b = spawn_unit(&mut state, me, UnitKind::Spearman, at(7, 7));
        state.units.get_mut(&unit_b).unwrap().hp = start_hp;
        assert_eq!(state.units[&unit_b].goto, None);

        let view = player_view(&state, me);
        let mut p = hard_planner(&view, Some(enemy_city));
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders), vec![unit_a, unit_b]);
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted), vec![unit_a]);

        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(next.units[&unit_a].siege);
        assert!(!next.units[&unit_b].siege);
        assert_eq!(
            next.units[&unit_b].pos,
            at(7, 7),
            "without stored goto, dropped unit stays put"
        );
        if expect_heal {
            assert!(
                next.units[&unit_b].hp > start_hp,
                "damaged dropped unit in own territory healed ({} -> {})",
                start_hp,
                next.units[&unit_b].hp
            );
        } else {
            assert_eq!(next.units[&unit_b].hp, data::UNIT_HP);
        }
    }

    // --- Sub-case D: Full ScriptedBrain::order_diagnosis pipeline (plain Hard, search off) ---
    // Explicitly distinguishes direct `Planner` pass calls (Sub-cases A-C) from the full
    // plain scripted Hard `ScriptedBrain::order_diagnosis` pipeline (`search: None`, not
    // `SearchConfig::live_hard()`) on the exact same `BASE_SEED = 1_531_001`:
    //   D1) Minimal 2-Spearman border force: asserts the exact plain-Hard strategic-plan refusal
    //       (`CampaignEnd::PlanChanged` -> 0 Siege proposed).
    //   D2) 5-unit assault force (3 supplied Riflemen + 2 uncovered Pikemen) on a 3-city empire
    //       (`2 Iron / 1 Steel`, fresh unseeded plain-Hard `ScriptedBrain`, search off): requires
    //       BOTH `UpgradeSiege` orders in `trace.proposed`, EXACTLY ONE rejected at stage
    //       `"budget"`, and the OTHER surviving in the final executed batch.
    {
        // D1: 2-Spearman minimal border force -> plain scripted Hard (search off) refuses the campaign.
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        let _force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let mut brain =
            ScriptedBrain::with_difficulty(state.player(me).faction, 7, me, AiDifficulty::Hard);
        brain.campaigns.active = Some(Campaign {
            target: enemy_city,
            start_turn: 1,
            committed: Vec::new(),
            deadline: None,
            expected_value: 0,
            target_was_unwalled: false,
            target_owner: None,
        });
        let (orders, trace) = brain.order_diagnosis(&view);
        assert_eq!(trace.executed, orders);
        assert!(
            siege_order_units(&trace.proposed).is_empty(),
            "D1: plain scripted Hard (search off) drops the 2-Spearman campaign before Siege buys"
        );
        assert!(brain.campaigns.active.is_none());
        assert!(
            brain
                .campaigns
                .events
                .iter()
                .any(|e| e.target == enemy_city && e.end == Some(CampaignEnd::PlanChanged)),
            "D1: expected explicit CampaignEnd::PlanChanged refusal, got {:?}",
            brain.campaigns.events
        );
        assert_valid_and_resolve(&state, me, orders);
    }
    {
        // D2: Real 5-unit assault force (3 supplied Riflemen with built-in Siege + 2 uncovered
        // Pikemen) on the exact same unconditioned `BASE_SEED = 1_531_001` with `2 Iron / 1 Steel`
        // and a fresh unseeded plain scripted Hard `ScriptedBrain` (`search: None`).
        // `enemy` leads with 3 developed cities (damaged pop-8 walled capital at (12, 8) with 25 HP,
        // Great Library, and Iron/Oil deposits, plus two pop-10 rear cities) while `me` stages at
        // col 10 (distance 2). `Rifling` is omitted so Pikemen do not have a built-in-Siege refit
        // (`wall_proof_refits` is empty). Under the resulting `Campaign` plan, `plan_siege_buys`
        // reads raw Iron=2 and proposes BOTH `UpgradeSiege` orders in `trace.proposed`, stage
        // `"budget"` drops EXACTLY ONE, and the OTHER survives in the final executed batch.
        // Note: this exercises the purchase over-commitment on the full plain-Hard pipeline and
        // does not claim that the forecast Iron/Steel mismatch caused `Campaign` to be chosen.
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        let shared_techs = [
            TechId::BronzeWorking,
            TechId::IronWorking,
            TechId::Masonry,
            TechId::Mathematics,
            TechId::Machinery,
            TechId::Feudalism,
            TechId::Gunpowder,
            TechId::Industrialization,
        ];
        for p in &mut state.players {
            for tech in shared_techs {
                p.techs.insert(tech);
            }
        }
        // Complete Ancient/Classical foundation techs for `me` so `v.research.era` is not stuck
        // at era 0 behind rivals (`era deficit` penalty in `plan.rs`).
        for tech in [
            TechId::Irrigation,
            TechId::Sailing,
            TechId::Currency,
            TechId::Writing,
            TechId::Engineering,
            TechId::Horsemanship,
            TechId::CodeOfLaws,
            TechId::Philosophy,
        ] {
            state.player_mut(me).techs.insert(tech);
        }
        // Make `enemy` the rival leader (3 developed cities, damaged pop-8 walled capital at
        // (12, 8) holding a Wonder + Oil/Iron deposits so capture is fast, low-loss, and +EV).
        {
            let ec = state.cities.get_mut(&enemy_city).unwrap();
            ec.population = 8;
            ec.hp = 25;
            for b in [
                BuildingKind::Granary,
                BuildingKind::Workshop,
                BuildingKind::Market,
                BuildingKind::Library,
                BuildingKind::University,
                BuildingKind::GreatLibrary,
            ] {
                ec.buildings.insert(b);
            }
            place_own_resource(&mut state, enemy, Resource::Iron, true, at(12, 7));
            place_own_resource(&mut state, enemy, Resource::Oil, true, at(12, 9));
            for pos in [at(18, 4), at(18, 12)] {
                let extra = found_city_at(&mut state, enemy, pos);
                let c = state.cities.get_mut(&extra).unwrap();
                c.population = 10;
                for b in [
                    BuildingKind::Granary,
                    BuildingKind::Workshop,
                    BuildingKind::Market,
                    BuildingKind::Library,
                ] {
                    c.buildings.insert(b);
                }
            }
        }
        for seat in 0..6u8 {
            let pid = PlayerId(seat);
            if pid == me || pid == enemy {
                continue;
            }
            for c in state.cities.values_mut().filter(|c| c.owner == pid) {
                c.population = 8;
            }
        }
        // Extend `me`'s border up to col 10 (distance 2 from enemy_city at (12, 8)).
        for col in 9..=10 {
            for row in 6..=10 {
                if let Some(t) = state.map.get_mut(at(col, row))
                    && t.owner.is_none()
                {
                    t.owner = Some(me);
                    t.city = Some(me_cap);
                }
            }
        }
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
        place_own_resource(&mut state, me, Resource::Niter, true, at(1, 5));
        place_own_resource(&mut state, me, Resource::Coal, true, at(1, 6));
        // Under rules 192 (#3959), each working Munitions Works has capacity 2, so 2 working
        // Munitions Works (`me_cap` + `second_city`, capacity 4) + 3 Niter + 3 Coal supply all 3
        // Riflemen without touching Iron or Steel. Keep the 3rd city for the 3-city empire layout.
        let second_city = add_industrial_city(&mut state, me, at(4, 15), false, false);
        let _third_city = add_industrial_city(&mut state, me, at(4, 21), false, false);
        for cid in [me_cap, second_city] {
            state
                .cities
                .get_mut(&cid)
                .unwrap()
                .buildings
                .insert(BuildingKind::MunitionsWorks);
        }
        let slots = [at(10, 8), at(10, 7), at(10, 9), at(9, 8), at(9, 7)];
        let mut force = Vec::new();
        for &pos in &slots[..3] {
            force.push(spawn_unit(&mut state, me, UnitKind::Rifleman, pos));
        }
        for &pos in &slots[3..] {
            force.push(spawn_unit(&mut state, me, UnitKind::Pikeman, pos));
        }
        visibility::update_explored(&mut state);
        explore_all(&mut state);
        resources::update_supply(&mut state, &mut Vec::new());

        let view = player_view(&state, me);
        // Verify rules 192 (#3959 Munitions/Coal/Works + #3916 always-on missions) invariants:
        assert_eq!(legatum_core::RULES_VERSION, 192);
        assert_eq!(industry::MUNITIONS_PER_WORKS, 2);
        assert_eq!(
            resources::revealed_by(state.setup.rule_experiments, Resource::Coal),
            Some(TechId::Machinery)
        );
        assert!(
            view.missions.iter().any(|m| m.player == me),
            "D2: #3916 always-on missions must be present on player_view"
        );
        assert_eq!(iron_spare(&view), 2);
        assert_eq!(steel_spare(&view), Some(1));
        for res in [Resource::Niter, Resource::Coal] {
            let row = view
                .supply
                .iter()
                .find(|s| s.resource == res)
                .unwrap_or_else(|| panic!("D2: missing {res:?} supply row"));
            assert!(row.revealed, "D2: {res:?} must be revealed");
            assert!(
                row.supplied.total >= 3,
                "D2: expected >= 3 {res:?}, got {}",
                row.supplied.total
            );
        }
        let ind = view.industry.as_ref().expect("D2: IndustryView present");
        assert_eq!(ind.munitions_cities.len(), 2);
        assert_eq!(
            ind.munitions_cities.len() as i32 * industry::MUNITIONS_PER_WORKS,
            4
        );
        assert!(ind.coal_available >= 3);
        assert!(ind.niter_for_munitions >= 3);
        assert!(ind.munitions_supply >= 3);
        assert_eq!(ind.munitions_used, 3);
        assert_eq!(ind.munitions_idle, 0);
        // Verify all 3 Riflemen are actually supplied in both PlayerView and core records.
        for &rifle_id in &force[..3] {
            let uv = view
                .units
                .iter()
                .find(|u| u.id == rifle_id)
                .expect("Rifleman in view");
            assert!(uv.unsupplied.is_none());
            assert!(uv.unsupplied_manufactured.is_none());
            assert!(!uv.unsupplied_steel);
            let rec = state
                .player(me)
                .industry_supply
                .iter()
                .find(|r| {
                    r.user == SupplyUser::Unit { unit: rifle_id }
                        && r.material == ManufacturedGood::Munitions
                })
                .expect("active Munitions core supply record for Rifleman");
            assert!(!rec.idle, "Rifleman {rifle_id:?} must not be idle");
            assert!(
                rec.bottleneck.is_none(),
                "Rifleman {rifle_id:?} must have no supply bottleneck"
            );
        }
        // Verify both uncovered Pikemen carry real unblocked 0-Gold Siege offers.
        for &pike_id in &force[3..] {
            let offer = view
                .units
                .iter()
                .find(|u| u.id == pike_id)
                .expect("Pikeman in view")
                .siege_offer
                .as_ref()
                .expect("Siege offer present for Pikeman");
            assert!(offer.blocker.is_none());
            assert_eq!(offer.price.total, 0);
            assert!(!offer.waits_for_gold);
        }
        let mut brain =
            ScriptedBrain::with_difficulty(state.player(me).faction, 7, me, AiDifficulty::Hard);
        let (orders, trace) = brain.order_diagnosis(&view);
        assert_eq!(trace.executed, orders);

        let proposed_siege = siege_order_units(&trace.proposed);
        let executed_siege = siege_order_units(&orders);
        let budget_stage = trace
            .stages
            .iter()
            .find(|s| s.name == "budget")
            .expect("budget stage recorded in OrderTrace");
        let dropped_siege: Vec<(UnitId, &str)> = budget_stage
            .rejected
            .iter()
            .filter_map(|r| match r.order {
                Order::UpgradeSiege { unit } => Some((unit, r.reason)),
                _ => None,
            })
            .collect();

        eprintln!(
            "[4050 full order_diagnosis D2] seed={BASE_SEED} faction={:?} target={enemy_city:?} force={force:?} proposed_siege={proposed_siege:?} dropped_siege={dropped_siege:?} executed_siege={executed_siege:?} plan={:?} campaign_active={:?}",
            state.player(me).faction,
            brain.campaigns.plan.active.as_ref().map(|p| &p.kind),
            brain.campaigns.active.as_ref().map(|c| c.target),
        );

        assert_eq!(
            brain.campaigns.active.as_ref().map(|c| c.target),
            Some(enemy_city),
            "D2: fresh plain scripted Hard (search off) must commit to the campaign against enemy_city"
        );

        assert_eq!(
            proposed_siege.len(),
            2,
            "D2: full order_diagnosis must propose BOTH UpgradeSiege orders; proposed={proposed_siege:?} plan={:?} campaign_active={:?} events={:?}",
            brain.campaigns.plan.active,
            brain.campaigns.active,
            brain.campaigns.events
        );
        assert_eq!(
            dropped_siege.len(),
            1,
            "D2: stage 'budget' must reject EXACTLY ONE UpgradeSiege; got {dropped_siege:?}"
        );
        assert!(
            dropped_siege[0].1.contains("supply::within_budget"),
            "unexpected budget rejection reason: {:?}",
            dropped_siege[0]
        );
        assert_eq!(
            executed_siege.len(),
            1,
            "D2: the other UpgradeSiege must survive in the final executed batch; got {executed_siege:?}"
        );
        let kept_unit = executed_siege[0];
        let dropped_unit = dropped_siege[0].0;
        assert_ne!(kept_unit, dropped_unit);
        assert_eq!(
            BTreeSet::from([kept_unit, dropped_unit]),
            proposed_siege.into_iter().collect::<BTreeSet<_>>()
        );

        let (next, _) = assert_valid_and_resolve(&state, me, orders);
        assert!(next.units[&kept_unit].siege);
        assert!(!next.units[&dropped_unit].siege);
    }
}

// ================================================================================================
// 9. Machines user holding Steel & negative Steel balance
// ================================================================================================

#[test]
fn machines_user_holding_steel_and_negative_steel_balance() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    // --- Sub-case A: Aircraft Machines user (Biplane) holds 1 of 2 Steel -> 2 Iron / 1 Steel ---
    // Note: Biplane holds 1 Machines (= 1 Steel + 1 Oil) WITHOUT built-in land Siege, so
    // `own_siege()` is empty and `walls_are_a_price()` is directly exposed to the miscount.
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        for tech in [TechId::Industrialization, TechId::Combustion] {
            state.player_mut(me).techs.insert(tech);
        }
        // Build 2 working Forges (one upgraded to a working Factory) + Oil + Iron giving 2 spare Iron.
        // Non-Germany: 2 unmined Iron (4 Iron) - 2 Forges = 2 spare Iron, 2 Steel supply.
        // Germany: 1 unmined Iron (4 Iron) - 2 Forges = 2 spare Iron, 2 Steel supply!
        let is_germany = state.player(me).faction == Faction::Germany;
        place_own_resource(&mut state, me, Resource::Iron, false, at(1, 2));
        if !is_germany {
            place_own_resource(&mut state, me, Resource::Iron, false, at(2, 2));
        }
        place_own_resource(&mut state, me, Resource::Oil, false, at(3, 2));
        {
            let cap = state.cities.get_mut(&me_cap).unwrap();
            cap.population = 6;
            cap.buildings.insert(BuildingKind::Workshop);
            cap.buildings.insert(BuildingKind::Forge);
            cap.buildings.insert(BuildingKind::Factory);
        }
        add_industrial_city(&mut state, me, at(4, 15), true, false);
        let plane_id = UnitId(state.next_unit_id);
        state.next_unit_id += 1;
        state.aircraft.push(Aircraft {
            id: plane_id,
            kind: UnitKind::Biplane,
            city: me_cap,
            hp: data::UNIT_HP,
            xp: 0,
            promotions: Vec::new(),
            name: None,
            record: Default::default(),
        });
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        visibility::update_explored(&mut state);
        explore_all(&mut state);
        resources::update_supply(&mut state, &mut Vec::new());

        let view = player_view(&state, me);
        let ind = view.industry.as_ref().expect("IndustryView");
        assert_eq!(iron_spare(&view), 2);
        assert_eq!(ind.steel_supply, 2);
        assert_eq!(ind.steel_direct_used, 0);
        assert_eq!(ind.machines_used, 1);
        assert_eq!(ind.steel_spare(), 1);

        // Current behavior: reads Iron=2 -> over-promises 2 Siege in forecasts & purchases.
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();
        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(
            p.walls_are_a_price(),
            "current: over-promises walls_are_a_price=true (fail-before expectation: false)"
        );
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 2,
                gold: 0
            }
        );
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders).len(), 2);

        // within_budget subtracts machines_used -> drops the 2nd Siege; core validates & resolves 1.
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(siege_order_units(&budgeted).len(), 1);
        assert_eq!(validate_orders(&state, me, &p.orders).len(), 1);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        let next_ind = player_view(&next, me).industry.unwrap();
        assert_eq!(next_ind.steel_spare(), 0);
        assert_eq!(next_ind.machines_used, 1);
    }

    // --- Sub-case B: Machines user holds the ONLY Steel -> 2 Iron / 0 Steel ---
    // Tested for BOTH Biplane (no built-in land Siege -> walls_are_a_price() == false) and
    // EarlyTank (land Machines user with built-in Siege -> own_siege() non-empty so
    // walls_are_a_price() is true, while all Siege offers are still blocked by 0 Steel).
    for use_ground_tank in [false, true] {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        for tech in [TechId::Industrialization, TechId::Combustion] {
            state.player_mut(me).techs.insert(tech);
        }
        let is_germany = state.player(me).faction == Faction::Germany;
        if is_germany {
            place_own_resource(&mut state, me, Resource::Iron, false, at(1, 2));
            add_industrial_city(&mut state, me, at(4, 15), true, false);
            let kpos = at(2, 20);
            state.map.get_mut(kpos).unwrap().owner = Some(me);
            spawn_unit(&mut state, me, UnitKind::Knight, kpos);
        } else {
            place_own_resource(&mut state, me, Resource::Iron, true, at(1, 2));
        }
        place_own_resource(&mut state, me, Resource::Oil, false, at(3, 2));
        {
            let cap = state.cities.get_mut(&me_cap).unwrap();
            cap.population = 6;
            cap.buildings.insert(BuildingKind::Workshop);
            cap.buildings.insert(BuildingKind::Forge);
            cap.buildings.insert(BuildingKind::Factory);
        }
        if use_ground_tank {
            let tank_pos = at(1, 20);
            state.map.get_mut(tank_pos).unwrap().owner = Some(me);
            spawn_unit(&mut state, me, UnitKind::EarlyTank, tank_pos);
        } else {
            let plane_id = UnitId(state.next_unit_id);
            state.next_unit_id += 1;
            state.aircraft.push(Aircraft {
                id: plane_id,
                kind: UnitKind::Biplane,
                city: me_cap,
                hp: data::UNIT_HP,
                xp: 0,
                promotions: Vec::new(),
                name: None,
                record: Default::default(),
            });
        }
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        visibility::update_explored(&mut state);
        explore_all(&mut state);
        resources::update_supply(&mut state, &mut Vec::new());

        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();
        assert_eq!(iron_spare(&view), 2);
        assert_eq!(steel_spare(&view), Some(0));
        assert!(force.iter().all(|id| {
            view.units
                .iter()
                .find(|u| u.id == *id)
                .unwrap()
                .siege_offer
                .as_ref()
                .unwrap()
                .blocker
                .is_some()
        }));
        let mut p = hard_planner(&view, Some(enemy_city));
        assert_eq!(
            p.walls_are_a_price(),
            use_ground_tank,
            "EarlyTank has built-in land Siege (own_siege non-empty); Biplane does not"
        );
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default()
        );
        p.plan_siege_buys();
        assert!(p.orders.is_empty());
    }

    // --- Sub-case C: Negative Steel balance (2 Iron / -1 Steel) ---
    {
        let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
        configure_industry_iron_and_steel(&mut state, me, me_cap, 2, -1);
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        assert_eq!(iron_spare(&view), 2);
        assert_eq!(steel_spare(&view), Some(-1));
        assert!(
            view.units
                .iter()
                .any(|u| u.owner == me && u.unsupplied_steel),
            "at least one existing Steel user is marked unsupplied_steel at -1 balance"
        );
        for &uid in &force {
            assert!(
                view.units
                    .iter()
                    .find(|u| u.id == uid)
                    .unwrap()
                    .siege_offer
                    .as_ref()
                    .unwrap()
                    .blocker
                    .is_some()
            );
        }

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(!p.walls_are_a_price());
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default()
        );
        p.plan_siege_buys();
        assert!(p.orders.is_empty());

        // Direct UpgradeSiege rejected by within_budget and core.
        let direct = vec![Order::UpgradeSiege { unit: force[0] }];
        assert!(within_budget(&view, direct.clone()).is_empty());
        assert_eq!(validate_orders(&state, me, &direct).len(), 1);

        // Even removing Siege from an existing Siege unit when balance is -1 only brings Steel
        // to 0 (< 1), so [RemoveSiege, UpgradeSiege] still cannot fund a new Siege!
        let mut neg_with_siege = state.clone();
        let existing_siege = spawn_unit(&mut neg_with_siege, me, UnitKind::Spearman, at(7, 9));
        neg_with_siege.units.get_mut(&existing_siege).unwrap().siege = true;
        // Remove one rear Knight so steel_spare stays at -1 (1 existing Siege + 1 Knight vs 1 Forge).
        let rear_knight = neg_with_siege
            .units
            .values()
            .find(|u| u.owner == me && u.kind == UnitKind::Knight)
            .unwrap()
            .id;
        neg_with_siege.units.remove(&rear_knight);
        resources::update_supply(&mut neg_with_siege, &mut Vec::new());
        let neg_view = player_view(&neg_with_siege, me);
        assert_eq!(steel_spare(&neg_view), Some(-1));

        let swap = vec![
            Order::RemoveSiege {
                unit: existing_siege,
            },
            Order::UpgradeSiege { unit: force[0] },
        ];
        assert_eq!(
            within_budget(&neg_view, swap.clone()),
            vec![Order::RemoveSiege {
                unit: existing_siege
            }]
        );
        let errs = validate_orders(&neg_with_siege, me, &swap);
        assert_eq!(errs.len(), 1, "{errs:?}");
        assert_eq!(errs[0].index, 1);
    }
}

// ================================================================================================
// 10. Peace buyer across fixed block 1531001..=1531012 (all 6 seats per draw; Rome-specific
//     with/without waiting/pending Forge assertions only where Rome appears naturally)
// ================================================================================================

#[test]
fn rome_peace_siege_with_and_without_waiting_forge_from_real_player_view() {
    let mut draws_checked = 0usize;
    let mut seats_checked = 0usize;
    let mut rome_draws = 0usize;
    let mut rome_seats = 0usize;
    let mut non_rome_seats = 0usize;
    let mut rome_occurrences: Vec<(u64, u8)> = Vec::new();

    for seed in PEACE_SEED_BLOCK {
        draws_checked += 1;
        let roster = six_random_factions(seed);
        let mut saw_rome_in_draw = false;

        for seat in 0..6u8 {
            seats_checked += 1;
            let me = PlayerId(seat);
            let other = PlayerId((seat + 1) % 6);
            let faction = roster[seat as usize];

            if faction != Faction::Rome {
                non_rome_seats += 1;

                // Non-Rome seats: exercise the real peace buyer on both waiting-Forge (3 Iron /
                // 1 Steel) and no-waiting-Forge (2 Iron / 1 Steel) states and assert 0 Rome-only
                // peacetime Siege purchases.
                for (iron_target, with_waiting_forge) in [(3, true), (2, false)] {
                    let (mut state, cap, _other_city) =
                        new_six_civ_state(seed, me, other, true, false);
                    assert_eq!(state.player(me).faction, faction);
                    configure_industry_iron_and_steel(&mut state, me, cap, iron_target, 1);
                    if with_waiting_forge {
                        // Distinct from `rear_city_slots` used by `configure_industry_iron_and_steel`
                        // (which uses (4,15) and (4,21) for Germany's 3-Forge layout).
                        add_industrial_city(&mut state, me, at(12, 15), false, false);
                    }
                    let _units = spawn_frontline_spearmen(&mut state, me, 2);
                    let view = player_view(&state, me);
                    let mut p = hard_planner(&view, None);
                    p.plan_rome_peace_siege_buys();
                    assert!(
                        p.orders.is_empty(),
                        "non-Rome seat {seat} ({faction:?}, seed {seed}) must not emit Rome-only peace Siege: {:?}",
                        p.orders
                    );
                }
                continue;
            }

            saw_rome_in_draw = true;
            rome_seats += 1;
            rome_occurrences.push((seed, seat));
            let rome = me;

            // --- A: Rome WITH waiting Forge + 3 spare Iron / 1 spare Steel (over-promise today!) ---
            {
                let (mut state, rome_cap, _other_city) =
                    new_six_civ_state(seed, rome, other, true, false);
                assert_eq!(state.player(rome).faction, Faction::Rome);
                configure_industry_iron_and_steel(&mut state, rome, rome_cap, 3, 1);
                // Add a second pop-6 Workshop city with NO Forge yet -> waiting Forge (industry_floor = 1).
                add_industrial_city(&mut state, rome, at(4, 15), false, false);
                let _units = spawn_frontline_spearmen(&mut state, rome, 2);
                let view = player_view(&state, rome);

                assert_eq!(iron_spare(&view), 3);
                assert_eq!(steel_spare(&view), Some(1));
                assert_eq!(
                    industry_building_reserve_after(&view, &[], Resource::Iron),
                    1,
                    "seed {seed} seat {seat}: pop-6 Workshop city waiting for Forge sets Iron reserve to 1"
                );

                // Current behavior: iron=3, reserve=1 -> Iron allowance=2 > Steel=1 -> emits 2 Siege!
                let mut p = hard_planner(&view, None);
                p.plan_rome_peace_siege_buys();
                let planned = siege_order_units(&p.orders);
                assert_eq!(
                    planned.len(),
                    2,
                    "seed {seed} seat {seat}: current Rome Iron allowance (3 - 1 = 2) over-promises 1 Steel (fail-before expectation: min(2, 1) = 1)"
                );
                assert_eq!(validate_orders(&state, rome, &p.orders).len(), 1);
                let budgeted = within_budget(&view, p.orders.clone());
                assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
                let (next, _) = assert_valid_and_resolve(&state, rome, budgeted);
                assert!(next.units[&planned[0]].siege && !next.units[&planned[1]].siege);
            }

            // --- B: Rome WITH waiting Forge + 0 spare Iron / 2 spare Steel ---
            {
                let (mut state, rome_cap, _other_city) =
                    new_six_civ_state(seed, rome, other, true, false);
                configure_industry_iron_and_steel(&mut state, rome, rome_cap, 0, 2);
                // 2 cities already have Forges (target core is 3), add a 3rd pop-6 Workshop city waiting for Forge.
                add_industrial_city(&mut state, rome, at(4, 21), false, false);
                let units = spawn_frontline_spearmen(&mut state, rome, 2);
                let view = player_view(&state, rome);

                assert_eq!(iron_spare(&view), 0);
                assert_eq!(steel_spare(&view), Some(2));
                assert_eq!(
                    industry_building_reserve_after(&view, &[], Resource::Iron),
                    1
                );

                // Current: iron=0 -> buys 0. Adopted plan: min(iron_allowance=0, steel=2) = 0 (adds NO purchases!).
                let mut p = hard_planner(&view, None);
                p.plan_rome_peace_siege_buys();
                assert!(
                    siege_order_units(&p.orders).is_empty(),
                    "seed {seed} seat {seat}: both current and adopted plan (min(iron_allowance, steel)) buy 0 here"
                );
                // Contrast: in core, both UpgradeSiege orders WOULD be legal (naive Steel-only swap would buy 2!).
                let legal_in_core: Vec<Order> = units
                    .iter()
                    .map(|&unit| Order::UpgradeSiege { unit })
                    .collect();
                assert_valid_and_resolve(&state, rome, legal_in_core);
            }

            // --- C: Rome WITH pending Forge already ordered in p.orders + 1 Iron / 1 Steel ---
            // Real core + real player_view rebuild of `industry_rome_peace_siege_does_not_displace_forge`.
            {
                let (mut state, rome_cap, _other_city) =
                    new_six_civ_state(seed, rome, other, true, false);
                configure_industry_iron_and_steel(&mut state, rome, rome_cap, 1, 1);
                let waiting_city = add_industrial_city(&mut state, rome, at(4, 15), false, false);
                let units = spawn_frontline_spearmen(&mut state, rome, 2);
                let view = player_view(&state, rome);

                assert_eq!(iron_spare(&view), 1);
                assert_eq!(steel_spare(&view), Some(1));
                assert!(
                    view.industry.is_some(),
                    "real player_view carries IndustryView"
                );

                let forge_order = Order::SetProduction {
                    city: waiting_city,
                    item: ProductionItem::Building {
                        building: BuildingKind::Forge,
                    },
                };
                let mut p = hard_planner(&view, None);
                p.orders.push(forge_order.clone());
                p.plan_rome_peace_siege_buys();
                // Current & adopted-plan cap: remaining Iron after Forge is 0 -> emits 0 Siege.
                assert!(
                    siege_order_units(&p.orders).is_empty(),
                    "seed {seed} seat {seat}: remaining_spare_resource(Iron)==0 after queued Forge keeps Rome peacetime Siege at 0"
                );
                let (next_forge, _) = assert_valid_and_resolve(&state, rome, p.orders);
                assert_eq!(
                    next_forge.cities[&waiting_city].producing,
                    Some(ProductionItem::Building {
                        building: BuildingKind::Forge
                    })
                );

                // Key real-core fact (Claude 8181238311 item 4): in Industry rules 186, Forge uses Iron
                // while Siege uses Steel, so [SetProduction Forge, UpgradeSiege] do NOT conflict in
                // within_budget or core! Keeping Rome capped by Iron is an intentional restraint, not a
                // core supply conflict.
                let both = vec![forge_order, Order::UpgradeSiege { unit: units[0] }];
                assert_eq!(within_budget(&view, both.clone()), both);
                let (next_both, _) = assert_valid_and_resolve(&state, rome, both);
                assert_eq!(
                    next_both.cities[&waiting_city].producing,
                    Some(ProductionItem::Building {
                        building: BuildingKind::Forge
                    })
                );
                assert!(next_both.units[&units[0]].siege);
            }

            // --- D: Rome WITHOUT waiting Forge (industry_floor == 0) ---
            // D1: 2 Iron / 1 Steel -> today over-promises 2 Siege; adopted plan min(2, 1) = 1.
            {
                let (mut state, rome_cap, _other_city) =
                    new_six_civ_state(seed, rome, other, true, false);
                configure_industry_iron_and_steel(&mut state, rome, rome_cap, 2, 1);
                let _units = spawn_frontline_spearmen(&mut state, rome, 2);
                let view = player_view(&state, rome);

                assert_eq!(iron_spare(&view), 2);
                assert_eq!(steel_spare(&view), Some(1));
                assert_eq!(
                    industry_building_reserve_after(&view, &[], Resource::Iron),
                    0,
                    "seed {seed} seat {seat}: no waiting Forge city -> Iron reserve is 0"
                );

                let mut p = hard_planner(&view, None);
                p.plan_rome_peace_siege_buys();
                let planned = siege_order_units(&p.orders);
                assert_eq!(
                    planned.len(),
                    2,
                    "seed {seed} seat {seat}: current Rome without waiting Forge over-commits 2 Siege on 1 Steel (fail-before expectation: 1)"
                );
                assert_eq!(validate_orders(&state, rome, &p.orders).len(), 1);
                let budgeted = within_budget(&view, p.orders.clone());
                assert_eq!(siege_order_units(&budgeted), vec![planned[0]]);
                let (next, _) = assert_valid_and_resolve(&state, rome, budgeted);
                assert!(next.units[&planned[0]].siege && !next.units[&planned[1]].siege);
            }

            // D2: 0 Iron / 2 Steel without waiting Forge -> both current and adopted plan min(0, 2) buy 0.
            {
                let (mut state, rome_cap, _other_city) =
                    new_six_civ_state(seed, rome, other, true, false);
                configure_industry_iron_and_steel(&mut state, rome, rome_cap, 0, 2);
                let _units = spawn_frontline_spearmen(&mut state, rome, 2);
                let view = player_view(&state, rome);

                assert_eq!(iron_spare(&view), 0);
                assert_eq!(steel_spare(&view), Some(2));
                assert_eq!(
                    industry_building_reserve_after(&view, &[], Resource::Iron),
                    0
                );

                let mut p = hard_planner(&view, None);
                p.plan_rome_peace_siege_buys();
                assert!(
                    siege_order_units(&p.orders).is_empty(),
                    "seed {seed} seat {seat}: both current and adopted plan min(0, 2)=0 buy 0 without loosening Rome's Iron cap"
                );
            }
        }

        if saw_rome_in_draw {
            rome_draws += 1;
        }
    }

    assert_eq!(draws_checked, 12);
    assert_eq!(seats_checked, 72);
    assert_eq!(rome_seats + non_rome_seats, seats_checked);
    eprintln!(
        "[4050 peace Industry ON] block=1531001..=1531012 draws={draws_checked} seats={seats_checked} rome_draws={rome_draws} rome_seats={rome_seats} non_rome_seats={non_rome_seats} rome_at={rome_occurrences:?}"
    );
}

// ================================================================================================
// 11. Missing supply detail fallback (real tactical_view + view.industry = None)
// ================================================================================================

#[test]
fn missing_supply_detail_fallback_matches_current_budget() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);
    let (mut state, me_cap, enemy_city) = new_six_civ_state(BASE_SEED, me, enemy, true, true);
    configure_industry_iron_and_steel(&mut state, me, me_cap, 2, 1);
    let force = spawn_frontline_spearmen(&mut state, me, 2);

    // --- A: Real core `tactical_view` (lightweight BuildMode::Tactical) ---
    // Core intentionally omits BOTH `industry` (None) and `supply` (empty), while still computing
    // per-unit `siege_offer` from real core supply!
    {
        let public = public_view(&state);
        let tview = tactical_view(&state, me, &public);
        assert!(tview.rule_experiments.industry);
        assert!(tview.industry.is_none());
        assert!(tview.supply.is_empty());
        for &uid in &force {
            assert!(
                tview
                    .units
                    .iter()
                    .find(|u| u.id == uid)
                    .unwrap()
                    .siege_offer
                    .as_ref()
                    .unwrap()
                    .blocker
                    .is_none()
            );
        }

        let target = tview.cities.iter().find(|c| c.id == enemy_city).unwrap();
        let mut p = hard_planner(&tview, Some(enemy_city));
        assert!(p.walls_are_a_price());
        let mut sim = tview.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 2,
                gold: 0
            }
        );
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders).len(), 2);
        // Matching budget() today: `supply.is_empty()` returns orders unchanged (fallback).
        assert_eq!(within_budget(&tview, p.orders.clone()), p.orders);
        // Core still enforces the true 1-Steel cap: index 1 fails validation.
        let errs = validate_orders(&state, me, &p.orders);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].index, 1);
    }

    // --- B: Full `player_view` with ONLY `industry` stripped to `None` (`supply` non-empty) ---
    // Matches `supply::budget`'s `view.industry.as_ref().map_or(i32::MAX, ...)` fallback!
    {
        let mut missing_ind = player_view(&state, me);
        assert!(
            missing_ind.industry.is_some(),
            "real full player_view always populates IndustryView when industry=true"
        );
        missing_ind.industry = None;
        assert!(!missing_ind.supply.is_empty());
        assert_eq!(iron_spare(&missing_ind), 2);

        let two = vec![
            Order::UpgradeSiege { unit: force[0] },
            Order::UpgradeSiege { unit: force[1] },
        ];
        // `budget()` falls back to `steel_spare = i32::MAX`, keeping both orders (matching today).
        assert_eq!(within_budget(&missing_ind, two.clone()), two);
        // Confirm `spare_after_with_machines` uses the same fallback path cleanly.
        let (_, machines_left) = spare_after_with_machines(&missing_ind, &two);
        assert!(machines_left > 1_000_000);
        // Real core still rejects index 1.
        let errs = validate_orders(&state, me, &two);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].index, 1);
    }
}

// ================================================================================================
// 12. Industry OFF: identical orders, Iron-only accounting everywhere, zero divergence
// ================================================================================================

#[test]
fn industry_off_counts_iron_consistently_with_zero_divergence() {
    let me = PlayerId(0);
    let enemy = PlayerId(1);

    let setup_industry_off_two_iron = |seed: u64, seat: PlayerId, opp: PlayerId, at_war: bool| {
        let (mut state, cap, enemy_city) = new_six_civ_state(seed, seat, opp, false, at_war);
        let is_germany = state.player(seat).faction == Faction::Germany;
        // Unmined Iron = 2 (4 for Germany). For Germany, spawn 2 off-frontline Pikemen (each uses
        // 1 Iron outside Industry mode) so real core `iron_spare == 2`.
        place_own_resource(&mut state, seat, Resource::Iron, false, at(1, 2));
        if is_germany {
            for pos in [at(1, 22), at(2, 22)] {
                state.map.get_mut(pos).unwrap().owner = Some(seat);
                spawn_unit(&mut state, seat, UnitKind::Pikeman, pos);
            }
        }
        visibility::update_explored(&mut state);
        explore_all(&mut state);
        resources::update_supply(&mut state, &mut Vec::new());
        (state, cap, enemy_city)
    };

    // --- Force of 2 at war, Industry OFF, 2 spare Iron ---
    {
        let (mut state, _cap, enemy_city) = setup_industry_off_two_iron(BASE_SEED, me, enemy, true);
        let force = spawn_frontline_spearmen(&mut state, me, 2);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        assert!(!view.rule_experiments.industry);
        assert!(view.industry.is_none());
        assert_eq!(iron_spare(&view), 2);

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(p.walls_are_a_price());
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse {
                real: 0,
                planned: 2,
                gold: 0
            }
        );
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders).len(), 2);
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(budgeted, p.orders, "zero budget drops when Industry is off");
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert!(force.iter().all(|id| next.units[id].siege));
        assert_eq!(iron_spare(&player_view(&next, me)), 0);
    }

    // --- Force of 6 at war, Industry OFF, 2 spare Iron ---
    {
        let (mut state, _cap, enemy_city) = setup_industry_off_two_iron(BASE_SEED, me, enemy, true);
        let force = spawn_frontline_spearmen(&mut state, me, 6);
        let view = player_view(&state, me);
        let target = view.cities.iter().find(|c| c.id == enemy_city).unwrap();

        let mut p = hard_planner(&view, Some(enemy_city));
        assert!(p.walls_are_a_price());
        let mut sim = view.clone();
        assert_eq!(
            p.add_siege_cover(&mut sim, target, &force, true),
            CoverUse::default(),
            "2 Iron < 6 wanted -> all-or-nothing returns 0"
        );
        p.plan_siege_buys();
        assert_eq!(siege_order_units(&p.orders).len(), 2);
        let budgeted = within_budget(&view, p.orders.clone());
        assert_eq!(budgeted, p.orders);
        let (next, _) = assert_valid_and_resolve(&state, me, budgeted);
        assert_eq!(force.iter().filter(|id| next.units[id].siege).count(), 2);
        // 3rd UpgradeSiege exceeds raw Iron=2 in core.
        let three: Vec<Order> = force[..3]
            .iter()
            .map(|&unit| Order::UpgradeSiege { unit })
            .collect();
        let errs = validate_orders(&state, me, &three);
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].index, 2);
    }

    // --- Peace buyer across fixed block 1531001..=1531012, Industry OFF, 2 spare Iron ---
    {
        let mut draws_checked = 0usize;
        let mut seats_checked = 0usize;
        let mut rome_draws = 0usize;
        let mut rome_seats = 0usize;
        let mut non_rome_seats = 0usize;
        let mut rome_occurrences: Vec<(u64, u8)> = Vec::new();

        for seed in PEACE_SEED_BLOCK {
            draws_checked += 1;
            let roster = six_random_factions(seed);
            let mut saw_rome_in_draw = false;

            for seat in 0..6u8 {
                seats_checked += 1;
                let me_seat = PlayerId(seat);
                let other = PlayerId((seat + 1) % 6);
                let faction = roster[seat as usize];

                let (mut state, _cap, _other_city) =
                    setup_industry_off_two_iron(seed, me_seat, other, false);
                assert_eq!(state.player(me_seat).faction, faction);
                let _units = spawn_frontline_spearmen(&mut state, me_seat, 3);
                let view = player_view(&state, me_seat);

                assert!(!view.rule_experiments.industry);
                assert_eq!(iron_spare(&view), 2);
                let mut p = hard_planner(&view, None);
                p.plan_rome_peace_siege_buys();

                if faction != Faction::Rome {
                    non_rome_seats += 1;
                    assert!(
                        p.orders.is_empty(),
                        "Industry OFF: non-Rome seat {seat} ({faction:?}, seed {seed}) must not emit Rome-only peace Siege: {:?}",
                        p.orders
                    );
                } else {
                    saw_rome_in_draw = true;
                    rome_seats += 1;
                    rome_occurrences.push((seed, seat));
                    assert_eq!(siege_order_units(&p.orders).len(), 2);
                    let budgeted = within_budget(&view, p.orders.clone());
                    assert_eq!(budgeted, p.orders);
                    let (next, _) = assert_valid_and_resolve(&state, me_seat, budgeted);
                    assert_eq!(iron_spare(&player_view(&next, me_seat)), 0);
                }
            }

            if saw_rome_in_draw {
                rome_draws += 1;
            }
        }

        assert_eq!(draws_checked, 12);
        assert_eq!(seats_checked, 72);
        assert_eq!(rome_seats + non_rome_seats, seats_checked);
        eprintln!(
            "[4050 peace Industry OFF] block=1531001..=1531012 draws={draws_checked} seats={seats_checked} rome_draws={rome_draws} rome_seats={rome_seats} non_rome_seats={non_rome_seats} rome_at={rome_occurrences:?}"
        );
    }
}
