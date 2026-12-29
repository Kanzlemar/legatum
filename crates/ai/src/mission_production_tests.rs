//! Engine-backed fail-first tests and controls for #3918:
//! Hard AI respects its own queued mission stops and moves when choosing Great Deed and Wonder
//! production or keeping an already-started mission-gated build.

use crate::fixture::off;
use crate::{Brain, Knobs, ScriptedBrain};
use legatum_core::game::{blank_game, spawn_unit};
use legatum_core::missions::{MissionRecord, ProjectedMissions, Slot};
use legatum_core::rules::cities::found_city;
use legatum_core::state::{GameSetup, Map};
use legatum_core::types::{BuildingKind, CityId, Faction, PlayerId, Terrain, UnitKind};
use legatum_core::visibility::update_explored;
use legatum_core::{
    AiDifficulty, Event, GameState, Hex, Order, ProductionItem, TechId, data, player_view,
    resolve_turn, validate_orders,
};
use std::collections::{BTreeMap, BTreeSet};

const ME: PlayerId = PlayerId(0);
const RIVAL: PlayerId = PlayerId(1);

fn slot(chapter: u8, route: u8) -> Slot {
    Slot::new(chapter, route).expect("valid mission slot")
}

fn mission_game(
    faction: Faction,
    rival: Faction,
    width: i32,
    height: i32,
    turn: u32,
    industry: bool,
) -> GameState {
    let mut setup = GameSetup::all_ai(7);
    setup.barbarians = false;
    setup.width = width;
    setup.height = height;
    setup.rule_experiments.missions = true;
    setup.rule_experiments.industry = industry;
    setup.players.truncate(2);
    setup.players[0].faction = faction;
    setup.players[1].faction = rival;
    let map = Map::new(width, height, Terrain::Plains);
    let mut state = blank_game(&setup, map);
    state.turn = turn;
    state.player_mut(ME).gold = 800;
    for tech in TechId::ALL {
        state.player_mut(ME).techs.insert(tech);
    }
    for era in 2..=6 {
        state.player_mut(ME).eras.insert(era, Default::default());
        state.player_mut(RIVAL).eras.insert(era, Default::default());
    }
    state
}

fn add_city(state: &mut GameState, owner: PlayerId, pos: Hex, pop: i32) -> CityId {
    let settler = spawn_unit(state, owner, UnitKind::Settler, pos);
    let id = found_city(state, settler, &mut Vec::new()).expect("found city");
    state.cities.get_mut(&id).unwrap().population = pop;
    id
}

fn finish_slots(state: &mut GameState, slots: &[Slot], city: CityId) {
    let faction = state.player(ME).faction;
    let city_name = state.cities[&city].name.clone();
    let pop = state.cities[&city].population;
    let gold = state.player(ME).gold;
    for &s in slots {
        let m = s.mission(faction);
        state.player_mut(ME).missions.insert(
            s.key(),
            MissionRecord {
                city,
                city_name: city_name.clone(),
                started: 1,
                base_population: pop,
                base_gold: gold,
                active: false,
                done: Some(2),
                scoring: true,
                counts: vec![0; m.deeds.len()],
                ran: None,
                auto: false,
                taken: BTreeSet::new(),
                gifts: BTreeMap::new(),
                done_in: None,
            },
        );
    }
}

fn finish_chapters_before(state: &mut GameState, chapter: u8, city: CityId) {
    let slots: Vec<Slot> = (1..chapter).map(|ch| slot(ch, 1)).collect();
    finish_slots(state, &slots, city);
}

fn begin_mission(state: &mut GameState, s: Slot, city: CityId, started: u32) {
    let faction = state.player(ME).faction;
    let m = s.mission(faction);
    let c = &state.cities[&city];
    let rec = MissionRecord {
        city,
        city_name: c.name.clone(),
        started,
        base_population: c.population,
        base_gold: state.player(ME).gold,
        active: true,
        done: None,
        scoring: false,
        counts: vec![0; m.deeds.len()],
        ran: None,
        auto: false,
        taken: BTreeSet::new(),
        gifts: BTreeMap::new(),
        done_in: None,
    };
    state.player_mut(ME).missions.insert(s.key(), rec);
}

fn finish_exploration(state: &mut GameState) {
    for i in 0..state.map.len() {
        state.player_mut(ME).explored.set(i);
    }
    update_explored(state);
}

fn add_garrison_army(state: &mut GameState, owner: PlayerId, around: Hex, count: usize) {
    let tiles: Vec<Hex> = around
        .within_iter(1)
        .filter(|h| state.map.get(*h).is_some_and(|t| t.terrain.is_land()))
        .collect();
    for (idx, pos) in tiles.into_iter().take(count).enumerate() {
        let kind = if idx % 2 == 0 {
            UnitKind::Infantry
        } else {
            UnitKind::Rifleman
        };
        spawn_unit(state, owner, kind, pos);
    }
}

fn assert_clean_hard_turn(state: &GameState, target_city: CityId, label: &str) -> Vec<Order> {
    let view = player_view(state, ME);
    let mut brain =
        ScriptedBrain::with_difficulty(state.player(ME).faction, 42, ME, AiDifficulty::Hard);
    let orders = brain.orders(&view);
    let errors = validate_orders(state, ME, &orders);
    assert!(
        errors.is_empty(),
        "{label}: validate_orders failed: {errors:?}\norders={orders:?}"
    );
    let (_, events) = resolve_turn(state, &BTreeMap::from([(ME, orders.clone())]));
    let mission_failures: Vec<_> = events
        .iter()
        .filter(|e| {
            matches!(
                e,
                Event::OrderFailed { player, reason }
                    if *player == ME
                        && (reason.contains("Begin the mission")
                            || reason.contains("can no longer produce"))
            )
        })
        .collect();
    assert!(
        mission_failures.is_empty(),
        "{label}: resolve_turn emitted mission-related OrderFailed: {mission_failures:?}\norders={orders:?}"
    );
    // If any legal non-project option scores above zero (city has legal fallback options),
    // verify the city gets a legal SetProduction order rather than staying idle/dropped.
    let city_view = view
        .cities
        .iter()
        .find(|c| c.id == target_city)
        .expect("target city in view");
    let detail = city_view.detail.as_ref().expect("target city detail");
    if detail.options.iter().any(|o| {
        matches!(
            o.item,
            ProductionItem::Building { .. } | ProductionItem::Unit { .. }
        ) && o.turns > 0
    }) {
        assert!(
            orders
                .iter()
                .any(|o| matches!(o, Order::SetProduction { city, .. } if *city == target_city)),
            "{label}: expected legal fallback SetProduction for city {target_city:?}, orders={orders:?}"
        );
    }
    orders
}

/// Build a Mongols state where Chapter 3 Route 1 ("Carry rice to the north": Grand Canal + Road)
/// is active in provincial `isolated`, separated from the capital by a wall of mountains so Road
/// cannot be completed. When `with_move_host` is true, a second provincial city `connected` next
/// to the capital is eligible, so Hard moves 3/1 to `connected`; otherwise Hard stops 3/1.
fn mongols_wonder_mission_state(
    with_move_host: bool,
    industry: bool,
) -> (GameState, CityId, Option<CityId>) {
    let mut state = mission_game(Faction::Mongols, Faction::Rome, 32, 16, 120, industry);
    // Mountain barrier across x = 14 so `isolated` (x = 22) has no land road route to capital (x = 4).
    for y in 0..state.map.height {
        let h = off(14, y);
        state.map.get_mut(h).unwrap().terrain = Terrain::Mountains;
    }
    let capital = add_city(&mut state, ME, off(4, 8), 8);
    let isolated = add_city(&mut state, ME, off(22, 8), 8);
    let move_host = with_move_host.then(|| add_city(&mut state, ME, off(9, 8), 8));
    add_city(&mut state, RIVAL, off(28, 2), 6);
    add_garrison_army(&mut state, ME, off(4, 8), 6);
    // Finish chapters 1 and 2 so chapter 3 route 1 is unlocked.
    finish_chapters_before(&mut state, 3, capital);
    begin_mission(&mut state, slot(3, 1), isolated, 110);
    finish_exploration(&mut state);
    (state, isolated, move_host)
}

/// Test 1 (fail-first): Wonder mission stopped -> Grand Canal must not be ordered in its old host.
#[test]
fn wonder_mission_stopped_no_longer_orders_wonder_in_old_host() {
    for industry in [true, false] {
        let (state, isolated, _) = mongols_wonder_mission_state(false, industry);
        let orders = assert_clean_hard_turn(
            &state,
            isolated,
            &format!("wonder stopped (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 3,
                route: 1,
                city: None,
            }),
            "expected Hard to stop 3/1, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    city,
                    item: ProductionItem::Wonder {
                        building: BuildingKind::GrandCanal,
                        ..
                    }
                } if *city == isolated
            )),
            "Grand Canal must not be ordered in stopped host"
        );
    }
}

/// Test 2 (fail-first): Wonder mission moved -> Grand Canal must not be ordered in the old host.
#[test]
fn wonder_mission_moved_no_longer_orders_wonder_in_old_host() {
    for industry in [true, false] {
        let (state, isolated, move_host) = mongols_wonder_mission_state(true, industry);
        let new_host = move_host.expect("move host");
        let orders = assert_clean_hard_turn(
            &state,
            isolated,
            &format!("wonder moved (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 3,
                route: 1,
                city: Some(new_host),
            }),
            "expected Hard to move 3/1 to {new_host:?}, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    city,
                    item: ProductionItem::Wonder {
                        building: BuildingKind::GrandCanal,
                        ..
                    }
                } if *city == isolated
            )),
            "Grand Canal must not be ordered in old host after move"
        );
    }
}

/// Build a Mongols state where Chapter 4 Route 2 ("Carry the khan's pass": GreatDeed + Garrison)
/// is active and stale in distant `mission_city`, so a fast rival mission (`1/1`) wanting
/// `mission_city` makes Hard stop 4/2 cleanly in peace, while a different safe city (`hall_city`)
/// wants Yam Relay Station via `plan_faction_goal` (or already has it under way).
fn mongols_great_deed_stop_state(
    ongoing_in_other: bool,
    industry: bool,
) -> (GameState, CityId, CityId) {
    let mut state = mission_game(Faction::Mongols, Faction::Rome, 24, 14, 210, industry);
    state.player_mut(ME).gold = 400;
    let capital = add_city(&mut state, ME, off(4, 6), 10);
    let other_city = add_city(&mut state, ME, off(9, 6), 10);
    let town3 = add_city(&mut state, ME, off(4, 11), 8);
    let mission_city = add_city(&mut state, ME, off(15, 6), 6);
    add_city(&mut state, RIVAL, off(21, 2), 6);
    // Give Mongols a healthy walled empire and military pipeline so `hall_expansion_done()` and
    // `hall_ready()` hold and `plan_faction_goal` selects a different city from `mission_city`.
    for cid in [capital, other_city, town3, mission_city] {
        let c = state.cities.get_mut(&cid).unwrap();
        c.buildings.insert(BuildingKind::Walls);
        c.buildings.insert(BuildingKind::Granary);
        c.buildings.insert(BuildingKind::Workshop);
        c.buildings.insert(BuildingKind::Market);
        c.buildings.insert(BuildingKind::Bank);
    }
    add_garrison_army(&mut state, ME, off(4, 6), 5);
    add_garrison_army(&mut state, ME, off(9, 6), 3);
    // Finish 1/2, 2/2, 3/1 so Chapter 4 is unlocked while 1/1 ("Keep spare horses", Provincial)
    // remains available as a fast rival wanting `mission_city`.
    finish_slots(&mut state, &[slot(1, 2), slot(2, 2), slot(3, 1)], capital);
    // Start 4/2 very early (`started = 1` at `turn = 160`) so staleness makes `1/1` in
    // `mission_city` exceed `2 * worth(4/2)` and trigger a clean stop.
    assert!(off(4, 6).distance(off(15, 6)) >= 6);
    begin_mission(&mut state, slot(4, 2), mission_city, 1);
    // Also mark 1/1 unavailable in other cities by filling `capital` with a second active mission?
    // Even without that, `mission_city` is Provincial so `1/1` directly competes for `mission_city`.
    let hall_city = if ongoing_in_other {
        let tile = off(10, 6);
        let c = state.cities.get_mut(&other_city).unwrap();
        c.producing = Some(ProductionItem::Wonder {
            building: BuildingKind::YamRelayStation,
            tile,
        });
        c.production_stored = 100;
        other_city
    } else {
        capital
    };
    finish_exploration(&mut state);
    (state, mission_city, hall_city)
}

/// Test 3 (fail-first): Mongols stop Great Deed in one city -> Yam Relay Station must not be
/// ordered in a DIFFERENT city (as in seed 1531006 T209).
#[test]
fn mongols_stop_great_deed_no_longer_orders_yam_relay_station_in_other_city() {
    for industry in [true, false] {
        let (state, _, other_city) = mongols_great_deed_stop_state(false, industry);
        let orders = assert_clean_hard_turn(
            &state,
            other_city,
            &format!("mongols stop great deed (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 4,
                route: 2,
                city: None,
            }),
            "expected Hard to stop 4/2, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    item: ProductionItem::Wonder {
                        building: BuildingKind::YamRelayStation,
                        ..
                    },
                    ..
                }
            )),
            "Yam Relay Station must not be ordered after stopping Great Deed"
        );
    }
}

/// Test 4 (fail-first): Byzantium stops Great Deed -> Walls of Constantinople must not be ordered
/// through routine production (as in seed 1531007 T189).
#[test]
fn byzantium_stop_great_deed_no_longer_orders_walls_of_constantinople_in_routine_production() {
    for industry in [true, false] {
        let mut state = mission_game(Faction::Byzantium, Faction::Rome, 20, 14, 160, industry);
        let capital = add_city(&mut state, ME, off(4, 6), 10);
        let town2 = add_city(&mut state, ME, off(9, 6), 8);
        let town3 = add_city(&mut state, ME, off(4, 11), 8);
        let town4 = add_city(&mut state, ME, off(10, 11), 8);
        add_city(&mut state, RIVAL, off(17, 2), 6);
        add_garrison_army(&mut state, ME, off(4, 6), 6);
        // Capital has ordinary Walls and standard buildings so Walls of Constantinople scores top
        // in routine production (`choose_item_inner`) once turn >= 150.
        {
            let c = state.cities.get_mut(&capital).unwrap();
            c.buildings.insert(BuildingKind::Walls);
            c.buildings.insert(BuildingKind::Granary);
            c.buildings.insert(BuildingKind::Workshop);
            c.buildings.insert(BuildingKind::Library);
            c.buildings.insert(BuildingKind::Market);
            c.buildings.insert(BuildingKind::Mill);
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Bank);
            c.buildings.insert(BuildingKind::University);
            c.buildings.insert(BuildingKind::Factory);
            c.buildings.insert(BuildingKind::ResearchLab);
            c.buildings.insert(BuildingKind::StockExchange);
            c.buildings.insert(BuildingKind::Supermarket);
        }
        // Finish 1/2, 2/1, 3/1, and 4/2 so Chapter 4 is already opened (`opens = 0` on 4/1) while
        // 1/1 (`site: &[Capital]`) remains available as a fast rival wanting `capital`.
        finish_slots(
            &mut state,
            &[slot(1, 2), slot(2, 1), slot(3, 1), slot(4, 2)],
            capital,
        );
        begin_mission(&mut state, slot(4, 1), capital, 1);
        // Mark `Muster` deed done so only `GreatDeed` remains on 4/1; age = 159 makes 4/1 stale
        // against cheap available 1/1 in capital.
        state
            .player_mut(ME)
            .missions
            .get_mut(&slot(4, 1).key())
            .unwrap()
            .counts[1] = 4;
        let _ = (town2, town3, town4);
        finish_exploration(&mut state);

        let orders = assert_clean_hard_turn(
            &state,
            capital,
            &format!("byzantium stop great deed (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 4,
                route: 1,
                city: None,
            }),
            "expected Hard to stop Byzantium 4/1, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    city,
                    item: ProductionItem::Building {
                        building: BuildingKind::WallsOfConstantinople
                    }
                } if *city == capital
            )),
            "Walls of Constantinople must not be ordered after stopping Great Deed"
        );
    }
}

/// Test 5 (fail-first): Closed build ALREADY under way (Samarkand 1531005 T333 pattern for
/// Yam Relay Station, plus ongoing Grand Canal world wonder when its Wonder mission stops).
#[test]
fn ongoing_closed_builds_switch_to_legal_fallback() {
    for industry in [true, false] {
        // 5a. Mongols stop 4/2 while another city is already building Yam Relay Station.
        let (state, _, other_city) = mongols_great_deed_stop_state(true, industry);
        let orders = assert_clean_hard_turn(
            &state,
            other_city,
            &format!("ongoing yam relay station (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 4,
                route: 2,
                city: None,
            }),
            "expected Hard to stop 4/2, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    city,
                    item: ProductionItem::Wonder {
                        building: BuildingKind::YamRelayStation,
                        ..
                    }
                } if *city == other_city
            )),
            "ongoing Yam Relay Station must switch to a legal fallback"
        );

        // 5b. Mongols stop 3/1 while its host city is already building Grand Canal.
        let (mut state, isolated, _) = mongols_wonder_mission_state(false, industry);
        {
            let c = state.cities.get_mut(&isolated).unwrap();
            c.producing = Some(ProductionItem::Wonder {
                building: BuildingKind::GrandCanal,
                tile: off(23, 8),
            });
            c.production_stored = 120;
        }
        let orders = assert_clean_hard_turn(
            &state,
            isolated,
            &format!("ongoing grand canal (industry={industry})"),
        );
        assert!(
            orders.contains(&Order::PursueMission {
                chapter: 3,
                route: 1,
                city: None,
            }),
            "expected Hard to stop 3/1, orders={orders:?}"
        );
        assert!(
            !orders.iter().any(|o| matches!(
                o,
                Order::SetProduction {
                    city,
                    item: ProductionItem::Wonder {
                        building: BuildingKind::GrandCanal,
                        ..
                    }
                } if *city == isolated
            )),
            "ongoing Grand Canal must switch to a legal fallback"
        );
    }
}

fn hard_planner<'a>(
    view: &'a legatum_core::PlayerView,
    faction: Faction,
) -> crate::scripted::Planner<'a> {
    let brain = ScriptedBrain::with_difficulty(faction, 42, ME, AiDifficulty::Hard);
    let mut p = crate::scripted::Planner::new(view, brain.knobs, faction, 42);
    p.difficulty = AiDifficulty::Hard;
    p.decisions = brain.planner_decisions();
    p
}

/// Planner-level test: India stops its Great Deed mission -> `ImperialDiwan` is closed and
/// skipped by `plan_faction_goal`, while India's legal Revenue Offices (`Market`) are still
/// ordered without regression.
#[test]
fn india_stops_great_deed_blocks_diwan_but_keeps_legal_revenue_offices() {
    let great_deed_slot = Slot::all()
        .find(|s| s.has_great_deed(Faction::India))
        .expect("India GreatDeed mission");

    // Case A: All cities have Revenue Offices (Market) -> `diwan_steps` proposes `ImperialDiwan`.
    // With the Great Deed stopped in `projected_missions`, `plan_faction_goal` must NOT order it.
    let mut state_diwan = mission_game(Faction::India, Faction::Rome, 24, 14, 140, false);
    let cap = add_city(&mut state_diwan, ME, off(4, 6), 8);
    let c2 = add_city(&mut state_diwan, ME, off(9, 6), 8);
    let c3 = add_city(&mut state_diwan, ME, off(4, 11), 8);
    add_city(&mut state_diwan, RIVAL, off(20, 2), 6);
    add_garrison_army(&mut state_diwan, ME, off(4, 6), 6);
    for cid in [cap, c2, c3] {
        let c = state_diwan.cities.get_mut(&cid).unwrap();
        c.buildings.insert(BuildingKind::Market);
        c.buildings.insert(BuildingKind::Walls);
    }
    finish_chapters_before(&mut state_diwan, great_deed_slot.chapter, cap);
    begin_mission(&mut state_diwan, great_deed_slot, c2, 130);
    finish_exploration(&mut state_diwan);

    let view_diwan = player_view(&state_diwan, ME);
    let diwan_item = ProductionItem::Building {
        building: BuildingKind::ImperialDiwan,
    };
    // Control: without a stop, `plan_faction_goal` orders ImperialDiwan.
    let mut p_open = hard_planner(&view_diwan, Faction::India);
    p_open.plan_faction_goal();
    assert!(
        p_open.orders.iter().any(|o| matches!(
            o,
            Order::SetProduction { item, .. } | Order::BuyItem { item, .. } if *item == diwan_item
        )),
        "control: open Great Deed should let plan_faction_goal order ImperialDiwan, orders={:?}",
        p_open.orders
    );
    // With Great Deed stopped in projected_missions, `plan_faction_goal` must NOT order ImperialDiwan.
    let mut p_closed = hard_planner(&view_diwan, Faction::India);
    let mut proj = ProjectedMissions::from_view(&view_diwan, Faction::India);
    assert!(proj.apply_order(
        great_deed_slot.chapter,
        great_deed_slot.route,
        None,
        |_, _| true
    ));
    p_closed.projected_missions = Some(proj);
    p_closed.plan_faction_goal();
    assert!(
        !p_closed.orders.iter().any(|o| matches!(
            o,
            Order::SetProduction { item, .. } | Order::BuyItem { item, .. } if *item == diwan_item
        )),
        "stopped Great Deed must block ImperialDiwan, orders={:?}",
        p_closed.orders
    );

    // Case B: One city still lacks a Revenue Office (`Market`). Even when the Great Deed mission
    // is stopped this turn, `plan_faction_goal` must STILL order the legal Revenue Office!
    let mut state_office = mission_game(Faction::India, Faction::Rome, 24, 14, 140, false);
    state_office.player_mut(ME).gold = 2000;
    let cap = add_city(&mut state_office, ME, off(4, 6), 8);
    let c2 = add_city(&mut state_office, ME, off(9, 6), 8);
    let c3 = add_city(&mut state_office, ME, off(4, 11), 8);
    add_city(&mut state_office, RIVAL, off(20, 2), 6);
    add_garrison_army(&mut state_office, ME, off(4, 6), 6);
    for cid in [cap, c2] {
        let c = state_office.cities.get_mut(&cid).unwrap();
        c.buildings.insert(BuildingKind::Market);
        c.buildings.insert(BuildingKind::Walls);
    }
    state_office
        .cities
        .get_mut(&c3)
        .unwrap()
        .buildings
        .insert(BuildingKind::Walls);
    finish_chapters_before(&mut state_office, great_deed_slot.chapter, cap);
    begin_mission(&mut state_office, great_deed_slot, c2, 130);
    finish_exploration(&mut state_office);

    let view_office = player_view(&state_office, ME);
    let office_item = ProductionItem::Building {
        building: BuildingKind::Market,
    };
    let mut p_office = hard_planner(&view_office, Faction::India);
    let mut proj = ProjectedMissions::from_view(&view_office, Faction::India);
    assert!(proj.apply_order(
        great_deed_slot.chapter,
        great_deed_slot.route,
        None,
        |_, _| true
    ));
    p_office.projected_missions = Some(proj);
    p_office.plan_faction_goal();
    assert!(
        p_office.orders.iter().any(|o| matches!(
            o,
            Order::SetProduction { city, item } | Order::BuyItem { city, item }
                if *city == c3 && *item == office_item
        )),
        "India must still order legal Revenue Offices even when Great Deed stops, orders={:?}",
        p_office.orders
    );
}

/// Planner-level purchase path test: buying a Great Deed building (`ImperialDiwan` via
/// `plan_faction_goal` / `plan_buy`) is blocked when the Great Deed mission stops, while open
/// permission buys it cleanly and closed orders validate against core.
#[test]
fn planner_purchase_paths_skip_mission_closed_wonder_and_great_deed() {
    let great_deed_slot = Slot::all()
        .find(|s| s.has_great_deed(Faction::India))
        .expect("India GreatDeed mission");
    let mut state = mission_game(Faction::India, Faction::Rome, 24, 14, 140, false);
    state.player_mut(ME).techs.clear();
    for tech in TechId::ALL {
        if legatum_core::eras::era_of_tech(tech) == 0 || tech == TechId::Currency {
            state.player_mut(ME).techs.insert(tech);
        }
    }
    state.player_mut(ME).gold = 8000;
    let cap = add_city(&mut state, ME, off(4, 6), 10);
    let c2 = add_city(&mut state, ME, off(9, 6), 10);
    let c3 = add_city(&mut state, ME, off(4, 11), 10);
    add_city(&mut state, RIVAL, off(20, 2), 6);
    add_garrison_army(&mut state, ME, off(4, 6), 6);
    for cid in [cap, c2, c3] {
        let c = state.cities.get_mut(&cid).unwrap();
        c.buildings.insert(BuildingKind::Market);
        c.buildings.insert(BuildingKind::Bank);
        c.buildings.insert(BuildingKind::Walls);
        c.buildings.insert(BuildingKind::Granary);
        c.buildings.insert(BuildingKind::Workshop);
    }
    finish_chapters_before(&mut state, great_deed_slot.chapter, cap);
    begin_mission(&mut state, great_deed_slot, c2, 130);
    finish_exploration(&mut state);
    let view = player_view(&state, ME);
    let diwan = ProductionItem::Building {
        building: BuildingKind::ImperialDiwan,
    };

    // Control: with Great Deed open and abundant Gold, `plan_cities` buys `ImperialDiwan`.
    let mut p_open = hard_planner(&view, Faction::India);
    p_open.plan_cities();
    assert!(
        p_open
            .orders
            .iter()
            .any(|o| matches!(o, Order::BuyItem { item, .. } if *item == diwan)),
        "control: open Great Deed should buy ImperialDiwan, orders={:?}",
        p_open.orders
    );

    // Closed: stopping the Great Deed blocks buying or producing `ImperialDiwan`, and the
    // resulting orders validate cleanly against core.
    let mut p_closed = hard_planner(&view, Faction::India);
    p_closed.orders.push(Order::PursueMission {
        chapter: great_deed_slot.chapter,
        route: great_deed_slot.route,
        city: None,
    });
    let mut proj = ProjectedMissions::from_view(&view, Faction::India);
    assert!(proj.apply_order(
        great_deed_slot.chapter,
        great_deed_slot.route,
        None,
        |_, _| true
    ));
    p_closed.projected_missions = Some(proj);
    p_closed.plan_cities();
    assert!(
        !p_closed.orders.iter().any(|o| matches!(
            o,
            Order::BuyItem { item, .. } | Order::SetProduction { item, .. } if *item == diwan
        )),
        "closed Great Deed must block buying/building ImperialDiwan, orders={:?}",
        p_closed.orders
    );
    let errs = validate_orders(&state, ME, &p_closed.orders);
    assert!(
        errs.is_empty(),
        "closed India purchase orders invalid: {errs:?}"
    );
}

/// Control tests: orders must stay identical when permission stays open (Great Deed moved,
/// unrelated mission stopped, mission continued), when missions are off, and on Easy/Normal.
#[test]
fn controls_preserve_orders_when_permission_stays_open_or_missions_inactive() {
    // 1. Great Deed moved: Mongols move 4/2 to another distant city -> great_deed_allowed stays
    //    true, so orders with projected_missions match baseline (no mission_closed suppression).
    let (mut state, mission_city, _hall_city) = mongols_great_deed_stop_state(false, false);
    // Add a second Distant(6) city so 4/2 can move instead of stopping, and damage mission_city
    // with a barbarian nearby so Hard moves 4/2 to `move_city`.
    let move_city = add_city(&mut state, ME, off(15, 11), 8);
    state
        .cities
        .get_mut(&move_city)
        .unwrap()
        .buildings
        .insert(BuildingKind::Walls);
    {
        let c = state.cities.get_mut(&mission_city).unwrap();
        c.hp = 20;
    }
    spawn_unit(
        &mut state,
        PlayerId::BARBARIAN,
        UnitKind::Infantry,
        off(17, 6),
    );
    finish_exploration(&mut state);
    let view = player_view(&state, ME);
    let mut brain = ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard);
    let p_move = brain.planner_with(&view, false);
    assert!(
        p_move.orders.contains(&Order::PursueMission {
            chapter: 4,
            route: 2,
            city: Some(move_city),
        }),
        "expected Mongols to move 4/2 to {move_city:?}, orders={:?}",
        p_move.orders
    );
    assert!(
        p_move
            .projected_missions
            .as_ref()
            .is_some_and(ProjectedMissions::great_deed_allowed),
        "moving Great Deed must keep great_deed_allowed() true"
    );
    // Verify YamRelayStation is NOT mission_closed in any city.
    for c in &p_move.ctx.own_cities {
        let hall = ProductionItem::Wonder {
            building: BuildingKind::YamRelayStation,
            tile: c.pos,
        };
        assert!(
            !p_move.mission_closed(c.id, hall),
            "moving Great Deed must not close YamRelayStation in {:?}",
            c.id
        );
    }
    // Verify Great Deed move produces bit-identical city orders with and without `projected_missions`.
    let mut p_with_proj = hard_planner(&view, Faction::Mongols);
    p_with_proj.choose_missions();
    assert!(p_with_proj.projected_missions.is_some());
    p_with_proj.plan_cities();
    let mut p_without_proj = hard_planner(&view, Faction::Mongols);
    p_without_proj.choose_missions();
    p_without_proj.projected_missions = None;
    p_without_proj.plan_cities();
    assert_eq!(
        p_with_proj.orders, p_without_proj.orders,
        "moving Great Deed must keep orders identical"
    );
    let full_orders = brain.orders(&view);
    let errs = validate_orders(&state, ME, &full_orders);
    assert!(errs.is_empty(), "great deed move orders invalid: {errs:?}");

    // 2. Unrelated mission stopped while Wonder mission remains active:
    //    Mongols 3/1 (Grand Canal) is active and healthy in `connected`, while 1/1 in `doomed`
    //    stops -> Grand Canal remains allowed and NOT mission_closed in `connected`.
    let mut state_unrel = mission_game(Faction::Mongols, Faction::Rome, 28, 16, 120, false);
    let cap = add_city(&mut state_unrel, ME, off(4, 8), 8);
    let connected = add_city(&mut state_unrel, ME, off(9, 8), 8);
    let doomed = add_city(&mut state_unrel, ME, off(20, 8), 6);
    add_city(&mut state_unrel, RIVAL, off(25, 2), 6);
    add_garrison_army(&mut state_unrel, ME, off(4, 8), 6);
    finish_slots(&mut state_unrel, &[slot(1, 2), slot(2, 1)], cap);
    // Keep 3/1 active in `connected` (healthy, connected to capital) and 1/1 active in `doomed`
    // (damaged + barbarian -> stops 1/1).
    begin_mission(&mut state_unrel, slot(3, 1), connected, 115);
    begin_mission(&mut state_unrel, slot(1, 1), doomed, 100);
    state_unrel.cities.get_mut(&doomed).unwrap().hp = 20;
    spawn_unit(
        &mut state_unrel,
        PlayerId::BARBARIAN,
        UnitKind::Infantry,
        off(22, 8),
    );
    finish_exploration(&mut state_unrel);
    let view_unrel = player_view(&state_unrel, ME);
    let mut brain_unrel =
        ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard);
    let p_unrel = brain_unrel.planner_with(&view_unrel, false);
    assert!(
        p_unrel.orders.contains(&Order::PursueMission {
            chapter: 1,
            route: 1,
            city: None,
        }),
        "expected unrelated 1/1 to stop, orders={:?}",
        p_unrel.orders
    );
    let gc = ProductionItem::Wonder {
        building: BuildingKind::GrandCanal,
        tile: off(10, 8),
    };
    assert!(
        !p_unrel.mission_closed(connected, gc),
        "stopping unrelated 1/1 must not close Grand Canal in active host {connected:?}"
    );
    let mut p_unrel_with = hard_planner(&view_unrel, Faction::Mongols);
    p_unrel_with.choose_missions();
    assert!(p_unrel_with.projected_missions.is_some());
    p_unrel_with.plan_cities();
    let mut p_unrel_without = hard_planner(&view_unrel, Faction::Mongols);
    p_unrel_without.choose_missions();
    p_unrel_without.projected_missions = None;
    p_unrel_without.plan_cities();
    assert_eq!(
        p_unrel_with.orders, p_unrel_without.orders,
        "stopping unrelated mission must keep orders identical"
    );
    let full_unrel = brain_unrel.orders(&view_unrel);
    let errs = validate_orders(&state_unrel, ME, &full_unrel);
    assert!(errs.is_empty(), "unrelated stop orders invalid: {errs:?}");

    // 3. Mission continued (no stop or move): projected_missions stays None.
    let mut state_cont = mission_game(Faction::Mongols, Faction::Rome, 28, 16, 120, false);
    let cap = add_city(&mut state_cont, ME, off(4, 8), 8);
    let connected = add_city(&mut state_cont, ME, off(9, 8), 8);
    add_city(&mut state_cont, RIVAL, off(25, 2), 6);
    add_garrison_army(&mut state_cont, ME, off(4, 8), 6);
    finish_chapters_before(&mut state_cont, 3, cap);
    begin_mission(&mut state_cont, slot(3, 1), connected, 118);
    finish_exploration(&mut state_cont);
    let view_cont = player_view(&state_cont, ME);
    let brain_cont = ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard);
    let p_cont = brain_cont.planner_with(&view_cont, false);
    assert!(
        p_cont.projected_missions.is_none(),
        "continued mission must leave projected_missions None"
    );

    // 4. Missions off: projected_missions stays None.
    let mut state_off = state_cont.clone();
    state_off.setup.rule_experiments.missions = false;
    let view_off = player_view(&state_off, ME);
    let brain_off = ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard);
    let p_off = brain_off.planner_with(&view_off, false);
    assert!(
        p_off.projected_missions.is_none(),
        "missions-off must leave projected_missions None"
    );

    // 5. Easy and Normal with missions on: projected_missions stays None.
    let (state_stop, _, _) = mongols_wonder_mission_state(false, false);
    let view_stop = player_view(&state_stop, ME);
    for diff in [AiDifficulty::Easy, AiDifficulty::Normal] {
        let b = ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, diff);
        let p = b.planner_with(&view_stop, false);
        assert!(
            p.projected_missions.is_none(),
            "{diff:?} must leave projected_missions None"
        );
    }
}

/// Parity test: `Planner::projected_missions` after `choose_missions()` matches core's mission
/// state (`wonder_blocker` and `great_deed_open`) after applying the exact same `PursueMission`
/// orders to `GameState`, covering both stop+start and move transitions.
#[test]
fn stored_projected_missions_matches_core_after_queued_mission_orders() {
    for (label, state) in [
        (
            "wonder stop + start",
            mongols_wonder_mission_state(false, false).0,
        ),
        (
            "wonder move + start",
            mongols_wonder_mission_state(true, false).0,
        ),
        (
            "great deed stop + start",
            mongols_great_deed_stop_state(false, false).0,
        ),
    ] {
        let view = player_view(&state, ME);
        let mut p = crate::scripted::Planner::new(
            &view,
            Knobs::for_faction(Faction::Mongols),
            Faction::Mongols,
            42,
        );
        p.difficulty = AiDifficulty::Hard;
        p.choose_missions();
        let projected = p
            .projected_missions
            .as_ref()
            .unwrap_or_else(|| panic!("{label}: expected projected_missions to be populated"));

        let mission_orders: Vec<Order> = p
            .orders
            .iter()
            .filter(|o| matches!(o, Order::PursueMission { .. }))
            .cloned()
            .collect();
        assert!(
            !mission_orders.is_empty(),
            "{label}: expected PursueMission orders"
        );
        assert!(
            validate_orders(&state, ME, &mission_orders).is_empty(),
            "{label}: mission orders must be valid in core"
        );
        // Apply the exact same PursueMission orders through core and compare permissions.
        let (core_state, _) = resolve_turn(&state, &BTreeMap::from([(ME, mission_orders.clone())]));

        assert_eq!(
            projected.great_deed_allowed(),
            legatum_core::missions::great_deed_open(&core_state, ME),
            "{label}: projected great_deed_allowed diverged from core"
        );
        for c in core_state.cities_of(ME) {
            for wonder in data::GREAT_WORKS {
                let core_allowed =
                    legatum_core::missions::wonder_blocker(&core_state, ME, c.id, wonder).is_none();
                assert_eq!(
                    projected.wonder_allowed(c.id, wonder),
                    core_allowed,
                    "{label}: projected wonder_allowed({:?}, {wonder:?}) diverged from core",
                    c.id
                );
            }
        }
    }
}
