use super::*;
use legatum_ai::ScriptedBrain;
use legatum_ai::search::{SearchBrain, SearchConfig};
use legatum_core::missions::{Deed, MissionRecord, Slot};
use legatum_core::objectives::EraRecord;
use legatum_core::state::Tile;
use legatum_core::{
    AiDifficulty, BuildingKind, CityId, Faction, GameState, Hex, Order, PlayerId, TechId, Terrain,
};
use std::collections::{BTreeMap, BTreeSet};

fn sample_order(
    chapter: u8,
    route: u8,
    action: MissionActionKind,
    from_city: Option<u32>,
    to_city: Option<u32>,
) -> SubmittedMissionOrder {
    SubmittedMissionOrder {
        chapter,
        route,
        action,
        from_city,
        to_city,
        to_city_name: to_city.map(|id| format!("City{id}")),
        has_fortify_deed: true,
        fortify_target_upgrades: Some(3),
    }
}

#[test]
fn classify_mission_diff_is_mutually_exclusive_and_order_insensitive() {
    let a = sample_order(5, 0, MissionActionKind::Start, None, Some(10));
    let b = sample_order(4, 1, MissionActionKind::Start, None, Some(20));

    // Identical or reordered 2-start pair -> no change.
    assert_eq!(
        classify_mission_diff(std::slice::from_ref(&a), std::slice::from_ref(&a)).change_kind,
        None
    );
    assert_eq!(
        classify_mission_diff(&[a.clone(), b.clone()], &[b, a.clone()]).change_kind,
        None
    );

    // Same slot, different city (Athens T242 pattern).
    let a_other_city = sample_order(5, 0, MissionActionKind::Start, None, Some(11));
    let diff = classify_mission_diff(
        std::slice::from_ref(&a),
        std::slice::from_ref(&a_other_city),
    );
    assert_eq!(
        diff.change_kind,
        Some(MissionChangeKind::SameSlotDifferentCity)
    );
    assert_eq!(diff.same_slot_different_city.len(), 1);
    assert!(diff.ctrl_only_orders.is_empty());
    assert!(diff.treat_only_orders.is_empty());
    assert!(!diff.stop_changed);
    assert!(!diff.move_changed);
    assert!(diff.start_changed);
    assert!(!diff.route_displaced);

    // Displaced route (same start count, different slot).
    let c = sample_order(5, 1, MissionActionKind::Start, None, Some(10));
    let diff = classify_mission_diff(std::slice::from_ref(&a), std::slice::from_ref(&c));
    assert_eq!(diff.change_kind, Some(MissionChangeKind::DisplacedRoute));
    assert!(diff.route_displaced);
    assert_eq!(diff.ctrl_only_orders.len(), 1);
    assert_eq!(diff.treat_only_orders.len(), 1);

    // Stop change (Athens T241 counterfactual: control stops Raid, treatment keeps it).
    let stop = sample_order(4, 1, MissionActionKind::Stop, Some(10), None);
    let diff = classify_mission_diff(std::slice::from_ref(&stop), &[]);
    assert_eq!(diff.change_kind, Some(MissionChangeKind::StopChange));
    assert!(diff.stop_changed);
    assert!(!diff.start_changed);
    assert!(!diff.move_changed);

    // Move change.
    let mv = sample_order(4, 1, MissionActionKind::Move, Some(10), Some(11));
    let diff = classify_mission_diff(std::slice::from_ref(&mv), &[]);
    assert_eq!(diff.change_kind, Some(MissionChangeKind::MoveChange));
    assert!(diff.move_changed);

    // Start count change (start vs no start).
    let diff = classify_mission_diff(std::slice::from_ref(&a), &[]);
    assert_eq!(diff.change_kind, Some(MissionChangeKind::StartCountChange));
    assert!(diff.start_changed);
    assert!(!diff.route_displaced);

    // Mixed change (stop + start simultaneously).
    let diff = classify_mission_diff(std::slice::from_ref(&stop), std::slice::from_ref(&a));
    assert_eq!(diff.change_kind, Some(MissionChangeKind::MixedChange));
    assert!(diff.stop_changed && diff.start_changed);
}

/// Build a synthetic 6-player random-all-factions `GameState` from the original public #3894
/// repro seed `1531071` (`players = 6`, `factions = None`, `random_all_factions = true`,
/// `include_faction = None`, no player replacement), where Athens naturally sits at seat 4, with
/// missions + deals + Industry enabled and era unlocked through World War Age (era 7):
/// - Constantinople (no walls, high production via Mill + Workshop + Hills)
/// - Thessalonica (`walls_level = 1, walls_upgrades = 2` -> 3/4 Fortify, moderate production)
/// - All five naturally drawn rival seats alive with one capital each well away from Athens.
fn athens_fortify3_state(
    athens_turn: u32,
    raid_active_since: Option<u32>,
    second_active_since: Option<u32>,
    keep_other_chapter6_open: bool,
) -> (GameState, PlayerId, Slot, CityId, CityId) {
    let mut opts = crate::runner::RunOpts::default();
    opts.lobby.players = 6;
    opts.lobby.factions = None;
    opts.lobby.random_all_factions = true;
    opts.lobby.include_faction = None;
    opts.rule_experiments.missions = true;
    opts.rule_experiments.industry = true;
    opts.deals = true;
    opts.barbarians = false;
    opts.tuning.difficulty = Some(AiDifficulty::Hard);
    opts.turn_limit = None;

    let setup = crate::runner::setup_for(1531071, &opts);
    assert_eq!(setup.players.len(), 6);
    let distinct: BTreeSet<Faction> = setup.players.iter().map(|p| p.faction).collect();
    assert_eq!(
        distinct.len(),
        6,
        "seed 1531071 must draw 6 distinct full-roster factions"
    );
    let athens = PlayerId(4);
    assert_eq!(
        setup.players[usize::from(athens.0)].faction,
        Faction::Athens,
        "seed 1531071 naturally seats Athens at seat 4 per #3894"
    );

    let mut state = legatum_core::new_game(&setup);
    let city_template = state
        .cities
        .values()
        .next()
        .cloned()
        .expect("new_game creates starting cities");
    for tile in &mut state.map.tiles {
        *tile = Tile::new(Terrain::Grassland);
    }
    state.units.clear();
    state.cities.clear();
    state.turn = athens_turn;

    let techs = [
        TechId::Masonry,
        TechId::BronzeWorking,
        TechId::Currency,
        TechId::Engineering,
        TechId::Feudalism,
        TechId::Guilds,
        TechId::Machinery,
        TechId::Banking,
        TechId::Metallurgy,
        TechId::SteamPower,
        TechId::Industrialization,
        TechId::Railways,
    ];
    for p in &mut state.players {
        for t in techs {
            p.techs.insert(t);
        }
        for era in 1..=7 {
            p.eras.insert(
                era,
                EraRecord {
                    entered: u32::from(era) * 30,
                    base: Default::default(),
                    scored: None,
                },
            );
        }
        p.gold = 900;
    }

    // Distant(5) requires >= 5 hexes from home capital Athens.
    let pos_athens = Hex::from_offset(2, 6);
    let pos_const = Hex::from_offset(8, 6);
    let pos_thess = Hex::from_offset(13, 6);

    let add_city = |st: &mut GameState,
                    id: CityId,
                    owner: PlayerId,
                    name: &str,
                    pos: Hex,
                    capital: bool,
                    walls_level: u8,
                    walls_upgrades: u8,
                    buildings: &[BuildingKind]| {
        let mut city = city_template.clone();
        city.id = id;
        city.owner = owner;
        city.founder = owner;
        city.name = name.into();
        city.pos = pos;
        city.population = 6;
        city.is_capital = capital;
        city.original_capital = capital;
        city.walls_level = walls_level;
        city.walls_upgrades = walls_upgrades;
        city.walls_damage = 0;
        city.buildings.clear();
        for &b in buildings {
            city.buildings.insert(b);
        }
        st.cities.insert(id, city);
        for h in pos.within(1) {
            if let Some(t) = st.map.get_mut(h) {
                t.owner = Some(owner);
                t.city = Some(id);
            }
        }
    };

    let cid_athens = CityId(1);
    let cid_const = CityId(2);
    let cid_thess = CityId(3);

    legatum_core::roads::connect(&mut state.map, pos_const, &[pos_athens, pos_thess]);
    legatum_core::roads::connect(&mut state.map, pos_athens, &[pos_const, pos_thess]);

    add_city(
        &mut state,
        cid_athens,
        athens,
        "Athens",
        pos_athens,
        true,
        1,
        0,
        &[
            BuildingKind::Walls,
            BuildingKind::Roadworks,
            BuildingKind::Market,
            BuildingKind::Bank,
            BuildingKind::StockExchange,
        ],
    );
    // Constantinople: unwalled (0/4 Fortify), high production (Mill + Workshop + Hills) & Gold.
    for h in pos_const.neighbors() {
        if h != pos_const
            && let Some(t) = state.map.get_mut(h)
        {
            t.terrain = Terrain::Hills;
        }
    }
    add_city(
        &mut state,
        cid_const,
        athens,
        "Constantinople",
        pos_const,
        false,
        0,
        0,
        &[
            BuildingKind::Mill,
            BuildingKind::Workshop,
            BuildingKind::Roadworks,
            BuildingKind::Market,
            BuildingKind::Bank,
            BuildingKind::StockExchange,
        ],
    );
    // Thessalonica: 3/4 Fortify (`walls_level = 1, walls_upgrades = 2`), moderate production.
    for h in pos_thess.neighbors().into_iter().take(2) {
        if let Some(t) = state.map.get_mut(h) {
            t.terrain = Terrain::Hills;
        }
    }
    add_city(
        &mut state,
        cid_thess,
        athens,
        "Thessalonica",
        pos_thess,
        false,
        1,
        2,
        &[
            BuildingKind::Walls,
            BuildingKind::Mill,
            BuildingKind::Roadworks,
            BuildingKind::Market,
            BuildingKind::Bank,
            BuildingKind::StockExchange,
        ],
    );

    // Give each of the five naturally drawn rival seats one surviving capital well away from Athens.
    let rival_spots = [
        Hex::from_offset(26, 6),
        Hex::from_offset(34, 6),
        Hex::from_offset(42, 6),
        Hex::from_offset(26, 18),
        Hex::from_offset(36, 18),
    ];
    let rival_ids: Vec<(PlayerId, Faction)> = state
        .players
        .iter()
        .filter(|p| p.id != athens)
        .map(|p| (p.id, p.faction))
        .collect();
    assert_eq!(rival_ids.len(), 5);
    for (idx, ((rival, faction), pos)) in rival_ids.into_iter().zip(rival_spots).enumerate() {
        let cid = CityId(10 + idx as u32);
        add_city(
            &mut state,
            cid,
            rival,
            &format!("{faction:?} Capital"),
            pos,
            true,
            0,
            0,
            &[],
        );
    }

    let fortify_slot = Slot::all()
        .find(|s| s.mission(Faction::Athens).deeds.contains(&Deed::Fortify(3)))
        .expect("Athens Fortify(3) slot");

    let mk_record = |city: CityId,
                     city_name: &str,
                     started: u32,
                     active: bool,
                     done: Option<u32>,
                     scoring: bool,
                     counts: Vec<u32>| MissionRecord {
        city,
        city_name: city_name.into(),
        started,
        base_population: 6,
        base_gold: 0,
        active,
        done,
        scoring,
        counts,
        ran: None,
        auto: false,
        taken: BTreeSet::new(),
        gifts: BTreeMap::new(),
        done_in: None,
    };

    let records = &mut state.players[usize::from(athens.0)].missions;
    records.clear();
    for ch in 1..fortify_slot.chapter {
        for rt in 1..=legatum_core::missions::ROUTES {
            let s = Slot::new(ch, rt).unwrap();
            records.insert(
                s.key(),
                mk_record(
                    cid_athens,
                    "Athens",
                    10,
                    false,
                    Some(20),
                    true,
                    vec![10; s.mission(Faction::Athens).deeds.len()],
                ),
            );
        }
    }
    // Chapter 6 Route 1 is Athens's Raid(5) ("Blow up the viaduct"); Route 2 is Fortify(3) ("Hide the statues").
    let other_route = if fortify_slot.route == 1 { 2 } else { 1 };
    let other_slot = Slot::new(fortify_slot.chapter, other_route).unwrap();
    if let Some(since) = raid_active_since {
        let counts = other_slot
            .mission(Faction::Athens)
            .deeds
            .iter()
            .map(|d| match d {
                Deed::Raid(n) => (*n).saturating_sub(1),
                _ => 10,
            })
            .collect();
        records.insert(
            other_slot.key(),
            mk_record(cid_athens, "Athens", since, true, None, false, counts),
        );
    } else if !keep_other_chapter6_open {
        records.insert(
            other_slot.key(),
            mk_record(
                cid_athens,
                "Athens",
                150,
                false,
                Some(180),
                true,
                vec![10; other_slot.mission(Faction::Athens).deeds.len()],
            ),
        );
    }

    if let Some(since) = second_active_since {
        // Put a Chapter 5 mission active as the second occupied hand (so both slots are full on T241).
        let second_slot = Slot::new(fortify_slot.chapter - 1, 2).unwrap();
        records.insert(
            second_slot.key(),
            mk_record(
                cid_athens,
                "Athens",
                since,
                true,
                None,
                false,
                vec![0; second_slot.mission(Faction::Athens).deeds.len()],
            ),
        );
    }

    for p in &mut state.players {
        for idx in 0..state.map.tiles.len() {
            p.explored.set(idx);
        }
    }

    (state, athens, fortify_slot, cid_const, cid_thess)
}

#[test]
fn athens_t242_same_slot_different_city_and_live_parity() {
    let (state, athens, fortify_slot, cid_const, cid_thess) =
        athens_fortify3_state(242, None, None, false);

    // Use SearchBrain(Live Hard) — matching the replay configuration.
    let base = ScriptedBrain::with_difficulty(Faction::Athens, 42, athens, AiDifficulty::Hard);
    let mut live_brain: Box<dyn Brain> =
        Box::new(SearchBrain::new(base, SearchConfig::live_hard()));
    let ignore = [false; 8];
    let mut cache = ViewCache::default();
    let mut obs = Observer::default();

    let prepared = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .expect("missions enabled");

    let public = legatum_core::public_view(&state);
    let mut live_cache = ViewCache::default();
    let live_view = legatum_core::player_view_cached(
        &state,
        athens,
        &public,
        legatum_core::ViewDetail::Decisions,
        &mut live_cache,
    );
    let live_orders = live_brain.orders(&live_view);
    let mut order_map = BTreeMap::new();
    order_map.insert(athens, live_orders);

    obs.observe_turn(&state, prepared, &order_map);
    let tel = obs.finish(&state).expect("missions telemetry present");

    assert_eq!(tel.schema_version, FORTIFY_SHADOW_SCHEMA_VERSION);
    assert_eq!(tel.summary.hard_mission_seat_turns, 1);
    assert_eq!(tel.summary.fortify_delta_turns, 1);
    assert_eq!(tel.summary.full_shadow_compared_turns, 1);
    assert_eq!(tel.summary.parity_checked_turns, 1);
    assert_eq!(tel.summary.parity_exact_order_match_turns, 1);
    assert_eq!(tel.summary.parity_mission_order_match_turns, 1);
    assert_eq!(tel.summary.parity_mismatch_turns, 0);
    assert_eq!(tel.summary.probe_vs_submitted_mismatch_turns, 0);
    assert_eq!(tel.summary.non_mission_side_effect_turns, 0);
    assert_eq!(tel.summary.ctrl_batch_valid_turns, 1);
    assert_eq!(tel.summary.treat_batch_valid_turns, 1);
    assert_eq!(tel.summary.changed_turns, 1);
    assert_eq!(tel.summary.changed_turns_both_valid, 1);
    assert_eq!(
        tel.summary
            .by_change_kind
            .get(&MissionChangeKind::SameSlotDifferentCity)
            .copied(),
        Some(1)
    );
    assert_eq!(tel.turns.len(), 1);

    let row = &tel.turns[0];
    assert_eq!(row.turn, 242);
    assert_eq!(row.seat, athens.0);
    assert_eq!(row.faction, Faction::Athens);
    assert!(row.changed);
    assert!(row.live_vs_ctrl_orders_exact_match);
    assert!(row.ctrl_vs_treat_non_mission_orders_exact_match);
    assert!(row.ctrl_batch_valid && row.treat_batch_valid);

    assert_eq!(row.ctrl_mission_orders.len(), 1);
    assert_eq!(row.treat_mission_orders.len(), 1);
    assert_eq!(row.ctrl_mission_orders[0].chapter, fortify_slot.chapter);
    assert_eq!(row.ctrl_mission_orders[0].route, fortify_slot.route);
    assert_eq!(row.ctrl_mission_orders[0].to_city, Some(cid_const.0));
    assert_eq!(row.treat_mission_orders[0].to_city, Some(cid_thess.0));
    assert_eq!(
        row.diff.change_kind,
        Some(MissionChangeKind::SameSlotDifferentCity)
    );

    let const_cand = row
        .candidates
        .iter()
        .find(|c| {
            c.city == cid_const.0
                && c.chapter == fortify_slot.chapter
                && c.route == fortify_slot.route
        })
        .expect("Constantinople candidate");
    let thess_cand = row
        .candidates
        .iter()
        .find(|c| {
            c.city == cid_thess.0
                && c.chapter == fortify_slot.chapter
                && c.route == fortify_slot.route
        })
        .expect("Thessalonica candidate");
    assert!(const_cand.chosen_in_ctrl && !const_cand.chosen_in_treat);
    assert!(!thess_cand.chosen_in_ctrl && thess_cand.chosen_in_treat);
    assert_eq!(const_cand.fortify_deeds[0].ctrl_fortify_production, 400);
    assert_eq!(const_cand.fortify_deeds[0].treat_fortify_production, 1060);
    assert_eq!(
        const_cand.fortify_deeds[0].treat_subsequent_tier_costs,
        vec![240, 320, 400]
    );
    assert_eq!(thess_cand.fortify_deeds[0].ctrl_fortify_production, 400);
    assert_eq!(thess_cand.fortify_deeds[0].treat_fortify_production, 400);
    assert!(
        thess_cand.fortify_deeds[0]
            .treat_subsequent_tier_costs
            .is_empty()
    );
}

#[test]
fn athens_t241_stop_turn_records_both_active_and_rival_options() {
    let (state, athens, fortify_slot, cid_const, cid_thess) =
        athens_fortify3_state(241, Some(150), Some(235), false);
    let base = ScriptedBrain::with_difficulty(Faction::Athens, 42, athens, AiDifficulty::Hard);
    let mut live_brain: Box<dyn Brain> =
        Box::new(SearchBrain::new(base, SearchConfig::live_hard()));
    let ignore = [false; 8];
    let mut cache = ViewCache::default();
    let mut obs = Observer::default();

    let prepared = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .expect("missions enabled");

    let public = legatum_core::public_view(&state);
    let mut live_cache = ViewCache::default();
    let live_view = legatum_core::player_view_cached(
        &state,
        athens,
        &public,
        legatum_core::ViewDetail::Decisions,
        &mut live_cache,
    );
    let live_orders = live_brain.orders(&live_view);
    assert!(
        live_orders
            .iter()
            .any(|o| matches!(o, Order::PursueMission { city: None, .. })),
        "expected control Athens T241 to stop the stalled peacetime Raid"
    );
    let mut order_map = BTreeMap::new();
    order_map.insert(athens, live_orders);

    obs.observe_turn(&state, prepared, &order_map);
    let tel = obs.finish(&state).expect("telemetry");
    assert_eq!(tel.turns.len(), 1);
    let row = &tel.turns[0];
    assert_eq!(row.turn, 241);
    assert_eq!(row.seat, athens.0);
    assert!(row.live_vs_ctrl_orders_exact_match);
    assert!(row.ctrl_batch_valid && row.treat_batch_valid);
    assert!(row.ctrl_vs_treat_non_mission_orders_exact_match);
    assert!(!row.active_missions.is_empty());
    let raid_active = row
        .active_missions
        .iter()
        .find(|a| a.ctrl_drop)
        .expect("dropped Raid mission recorded");
    assert!(raid_active.ctrl_rival_value > 2 * raid_active.ctrl_value);
    assert!(raid_active.ctrl_best_rival.is_some());
    assert!(raid_active.treat_best_rival.is_some());
    assert!(row.candidates.iter().any(|c| c.city == cid_const.0
        && c.chapter == fortify_slot.chapter
        && c.route == fortify_slot.route));
    assert!(row.candidates.iter().any(|c| c.city == cid_thess.0
        && c.chapter == fortify_slot.chapter
        && c.route == fortify_slot.route));
}

#[test]
fn athens_t241_stop_change_when_shadow_fortify_cost_cancels_raid_drop() {
    // Both mission slots occupied (peacetime Raid started T215 -> age=26, old=true, late=0;
    // second slot occupied by Ch5 route started T235). Demolish Thessalonica's walls so only
    // unwalled cities are available for Fortify(3):
    // - Control rates Constantinople at 4*100=400 -> rival > 2 * Raid value -> STOPS Raid!
    // - Shadow rates Constantinople at 100+240+320+400=1060 -> rival <= 2 * Raid value -> KEEPS Raid!
    let (mut state, athens, _, _, cid_thess) =
        athens_fortify3_state(241, Some(215), Some(235), false);
    let thess = state.cities.get_mut(&cid_thess).unwrap();
    thess.walls_level = 0;
    thess.walls_upgrades = 0;
    thess.buildings.remove(&BuildingKind::Walls);

    let base = ScriptedBrain::with_difficulty(Faction::Athens, 42, athens, AiDifficulty::Hard);
    let mut live_brain: Box<dyn Brain> =
        Box::new(SearchBrain::new(base, SearchConfig::live_hard()));
    let ignore = [false; 8];
    let mut cache = ViewCache::default();
    let mut obs = Observer::default();

    let prepared = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .expect("missions enabled");
    let public = legatum_core::public_view(&state);
    let mut live_cache = ViewCache::default();
    let live_view = legatum_core::player_view_cached(
        &state,
        athens,
        &public,
        legatum_core::ViewDetail::Decisions,
        &mut live_cache,
    );
    let mut order_map = BTreeMap::new();
    order_map.insert(athens, live_brain.orders(&live_view));
    obs.observe_turn(&state, prepared, &order_map);

    let tel = obs.finish(&state).unwrap();
    assert_eq!(tel.turns.len(), 1);
    let row = &tel.turns[0];
    assert_eq!(row.seat, athens.0);
    assert!(row.changed);
    assert!(row.live_vs_ctrl_orders_exact_match);
    assert!(row.ctrl_vs_treat_non_mission_orders_exact_match);
    assert!(row.ctrl_batch_valid && row.treat_batch_valid);
    assert_eq!(row.diff.change_kind, Some(MissionChangeKind::StopChange));
    assert!(row.diff.stop_changed);
    assert_eq!(row.ctrl_mission_orders.len(), 1);
    assert_eq!(row.ctrl_mission_orders[0].action, MissionActionKind::Stop);
    assert!(row.treat_mission_orders.is_empty());
    assert_eq!(
        tel.summary
            .by_change_kind
            .get(&MissionChangeKind::StopChange)
            .copied(),
        Some(1)
    );
}

#[test]
fn displaced_route_and_stop_change_recorded_with_full_batch_validation() {
    // Displaced route: remove Thessalonica's existing walls so Fortify(3) is expensive everywhere
    // under shadow, and leave a competing non-Fortify mission open ("Rail the way to the port")
    // with 1 free hand.
    let (mut state, athens, fortify_slot, cid_const, cid_thess) =
        athens_fortify3_state(242, Some(235), None, false);
    let thess = state.cities.get_mut(&cid_thess).unwrap();
    thess.walls_level = 0;
    thess.walls_upgrades = 0;
    thess.buildings.remove(&BuildingKind::Walls);
    let competing_slot = Slot::all()
        .find(|s| {
            s.chapter < fortify_slot.chapter
                && !s
                    .mission(Faction::Athens)
                    .deeds
                    .iter()
                    .any(|d| matches!(d, Deed::Fortify(_)))
                && s.mission(Faction::Athens)
                    .deeds
                    .iter()
                    .any(|d| matches!(d, Deed::Treasury(420)))
        })
        .expect("Athens Rail the way to the port slot");
    state.players[usize::from(athens.0)]
        .missions
        .remove(&competing_slot.key());

    let base = ScriptedBrain::with_difficulty(Faction::Athens, 42, athens, AiDifficulty::Hard);
    let mut live_brain: Box<dyn Brain> =
        Box::new(SearchBrain::new(base, SearchConfig::live_hard()));
    let ignore = [false; 8];
    let mut cache = ViewCache::default();
    let mut obs = Observer::default();

    let prepared = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .expect("missions enabled");
    let public = legatum_core::public_view(&state);
    let mut live_cache = ViewCache::default();
    let live_view = legatum_core::player_view_cached(
        &state,
        athens,
        &public,
        legatum_core::ViewDetail::Decisions,
        &mut live_cache,
    );
    let mut order_map = BTreeMap::new();
    order_map.insert(athens, live_brain.orders(&live_view));
    obs.observe_turn(&state, prepared, &order_map);

    let tel = obs.finish(&state).unwrap();
    assert_eq!(tel.turns.len(), 1);
    let row = &tel.turns[0];
    assert_eq!(row.seat, athens.0);
    assert!(row.live_vs_ctrl_orders_exact_match);
    assert!(row.ctrl_vs_treat_non_mission_orders_exact_match);
    assert!(row.ctrl_batch_valid && row.treat_batch_valid);
    assert_eq!(row.ctrl_mission_orders.len(), 1);
    assert_eq!(row.treat_mission_orders.len(), 1);
    // Control starts Fortify(3) in Constantinople; shadow displaces it with the non-Fortify route!
    assert_eq!(row.ctrl_mission_orders[0].chapter, fortify_slot.chapter);
    assert_eq!(row.ctrl_mission_orders[0].route, fortify_slot.route);
    assert_eq!(row.ctrl_mission_orders[0].to_city, Some(cid_const.0));
    assert_eq!(row.treat_mission_orders[0].chapter, competing_slot.chapter);
    assert_eq!(row.treat_mission_orders[0].route, competing_slot.route);
    assert_eq!(
        row.diff.change_kind,
        Some(MissionChangeKind::DisplacedRoute)
    );
    assert!(row.diff.route_displaced);
}

#[test]
fn duplicate_turn_observation_is_ignored_and_summary_reconciles() {
    let (state, athens, _, _, _) = athens_fortify3_state(242, None, None, false);
    let base = ScriptedBrain::with_difficulty(Faction::Athens, 42, athens, AiDifficulty::Hard);
    let mut live_brain: Box<dyn Brain> =
        Box::new(SearchBrain::new(base, SearchConfig::fast_hard()));
    let ignore = [false; 8];
    let mut cache = ViewCache::default();
    let mut obs = Observer::default();

    let p_first = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .unwrap();
    let p_dup = Observer::prepare_turn(
        &state,
        &ignore,
        |id| (id == athens).then_some(live_brain.as_ref()),
        &mut cache,
    )
    .unwrap();

    let public = legatum_core::public_view(&state);
    let mut live_cache = ViewCache::default();
    let live_view = legatum_core::player_view_cached(
        &state,
        athens,
        &public,
        legatum_core::ViewDetail::Decisions,
        &mut live_cache,
    );
    let mut order_map = BTreeMap::new();
    order_map.insert(athens, live_brain.orders(&live_view));

    obs.observe_turn(&state, p_first, &order_map);
    obs.observe_turn(&state, p_dup, &order_map);

    let tel = obs.finish(&state).unwrap();
    let s = &tel.summary;
    assert_eq!(
        s.hard_mission_seat_turns, 1,
        "duplicate (turn, seat) must not double-count"
    );
    assert_eq!(
        s.hard_mission_seat_turns,
        s.no_fortify_delta_turns + s.fortify_delta_turns
    );
    assert_eq!(
        s.fortify_delta_turns,
        s.fortify_delta_no_mission_order_turns + s.full_shadow_compared_turns
    );
    assert_eq!(
        s.full_shadow_compared_turns,
        s.unchanged_mission_order_turns + s.changed_turns
    );
    assert_eq!(s.full_shadow_compared_turns as usize, tel.turns.len());
    assert_eq!(s.by_change_kind.values().sum::<u32>(), s.changed_turns);
}

#[test]
fn non_missions_game_omits_fortify_shadow_telemetry() {
    let mut opts = crate::runner::RunOpts::default();
    opts.lobby.players = 6;
    opts.lobby.factions = None;
    opts.lobby.random_all_factions = true;
    opts.lobby.include_faction = None;
    opts.rule_experiments.missions = false;
    opts.tuning.difficulty = Some(AiDifficulty::Hard);
    let setup = crate::runner::setup_for(1531071, &opts);
    assert_eq!(setup.players.len(), 6);
    let distinct: BTreeSet<Faction> = setup.players.iter().map(|p| p.faction).collect();
    assert_eq!(distinct.len(), 6);
    let state = legatum_core::new_game(&setup);
    let obs = Observer::default();
    assert!(obs.finish(&state).is_none());
}

#[test]
fn runner_preserves_determinism_and_parity_with_fortify_shadow_observer() {
    let mut opts = crate::runner::RunOpts::default();
    opts.lobby.players = 6;
    opts.lobby.factions = None;
    opts.lobby.random_all_factions = true;
    opts.lobby.include_faction = None;
    opts.rule_experiments.missions = true;
    opts.rule_experiments.industry = true;
    opts.deals = true;
    opts.tuning.difficulty = Some(AiDifficulty::Hard);
    opts.tuning.search = Some(SearchConfig::live_hard());
    opts.tuning.search_rotation = true;
    opts.tuning.rival_search = Some(SearchConfig::live_hard());
    opts.safety_cap = Some(6);
    opts.record = true;
    opts.determinism = true;

    assert_eq!(
        crate::runner::validate_search_schedule(&opts, 1),
        Ok(()),
        "Live Hard rotation + live rivals schedule must validate"
    );

    let (rec, tape) = crate::runner::run_game(0, 77701, &opts);
    assert_eq!(rec.panic, None);
    assert_eq!(rec.players.len(), 6);
    let distinct_factions: BTreeSet<Faction> = rec.players.iter().map(|p| p.faction).collect();
    assert_eq!(
        distinct_factions.len(),
        6,
        "expected six distinct randomly sampled full-roster factions, got {:?}",
        rec.players.iter().map(|p| p.faction).collect::<Vec<_>>()
    );
    let tape = tape.expect("recorded tape present");
    assert_eq!(tape.setup.players.len(), 6);
    let setup_factions: BTreeSet<Faction> = tape.setup.players.iter().map(|p| p.faction).collect();
    assert_eq!(setup_factions, distinct_factions);
    assert!(
        rec.determinism.as_ref().is_some_and(|d| d.ok),
        "determinism must pass with shadow observer active: {:?}",
        rec.determinism
    );
    let shadow = rec
        .telemetry
        .as_ref()
        .and_then(|t| t.fortify_shadow.as_ref())
        .expect("fortify_shadow telemetry emitted for missions game");
    let s = &shadow.summary;
    assert!(s.hard_mission_seat_turns > 0);
    assert_eq!(s.parity_mismatch_turns, 0);
    assert_eq!(s.probe_vs_submitted_mismatch_turns, 0);
    assert_eq!(s.non_mission_side_effect_turns, 0);
    assert_eq!(
        s.hard_mission_seat_turns,
        s.no_fortify_delta_turns + s.fortify_delta_turns
    );
    assert_eq!(
        s.fortify_delta_turns,
        s.fortify_delta_no_mission_order_turns + s.full_shadow_compared_turns
    );
    assert_eq!(
        s.full_shadow_compared_turns,
        s.unchanged_mission_order_turns + s.changed_turns
    );
    assert_eq!(s.full_shadow_compared_turns as usize, shadow.turns.len());
    assert_eq!(s.by_change_kind.values().sum::<u32>(), s.changed_turns);
}
