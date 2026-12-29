//! Engine-backed fail-first tests, planner checks, controls, and core parity for #3918:
//! Hard AI respects its own queued mission stops and moves when choosing Great Deed and Wonder
//! production, keeping an already-started mission-gated build, or running late Gold-swap passes.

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
    width: i32,
    height: i32,
    turn: u32,
    industry: bool,
    terrain: Terrain,
) -> GameState {
    let mut setup = GameSetup::all_ai(7);
    setup.barbarians = false;
    setup.width = width;
    setup.height = height;
    setup.rule_experiments.missions = true;
    setup.rule_experiments.industry = industry;
    setup.players.truncate(2);
    setup.players[0].faction = faction;
    setup.players[1].faction = Faction::Rome;
    let mut state = blank_game(&setup, Map::new(width, height, terrain));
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

fn add_buildings(state: &mut GameState, cities: &[CityId], buildings: &[BuildingKind]) {
    for &cid in cities {
        let c = state.cities.get_mut(&cid).unwrap();
        for &b in buildings {
            c.buildings.insert(b);
        }
    }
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

fn assert_no_mission_order_failed(state: &GameState, orders: &[Order], label: &str) {
    let errors = validate_orders(state, ME, orders);
    assert!(
        errors.is_empty(),
        "{label}: validate_orders failed: {errors:?}\norders={orders:?}"
    );
    let (_, events) = resolve_turn(state, &BTreeMap::from([(ME, orders.to_vec())]));
    let failures: Vec<_> = events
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
        failures.is_empty(),
        "{label}: resolve_turn emitted mission-related OrderFailed: {failures:?}\norders={orders:?}"
    );
}

fn assert_clean_hard_turn(state: &GameState, target_city: CityId, label: &str) -> Vec<Order> {
    let view = player_view(state, ME);
    let mut brain =
        ScriptedBrain::with_difficulty(state.player(ME).faction, 42, ME, AiDifficulty::Hard);
    let orders = brain.orders(&view);
    assert_no_mission_order_failed(state, &orders, label);
    let detail = view
        .cities
        .iter()
        .find(|c| c.id == target_city)
        .expect("target city")
        .detail
        .as_ref()
        .expect("target city detail");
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
            "{label}: expected legal fallback SetProduction for {target_city:?}, orders={orders:?}"
        );
    }
    orders
}

/// Mongols 3/1 ("Carry rice to the north": Grand Canal + Road) active in provincial `isolated`
/// behind a mountain barrier so Road is impossible; with `with_move_host`, a connected provincial
/// city receives the move instead of stopping 3/1.
fn mongols_wonder_mission_state(
    with_move_host: bool,
    industry: bool,
) -> (GameState, CityId, Option<CityId>) {
    let mut state = mission_game(Faction::Mongols, 32, 16, 120, industry, Terrain::Plains);
    for y in 0..state.map.height {
        state.map.get_mut(off(14, y)).unwrap().terrain = Terrain::Mountains;
    }
    let capital = add_city(&mut state, ME, off(4, 8), 8);
    let isolated = add_city(&mut state, ME, off(22, 8), 8);
    let move_host = with_move_host.then(|| add_city(&mut state, ME, off(9, 8), 8));
    add_city(&mut state, RIVAL, off(28, 2), 6);
    add_garrison_army(&mut state, ME, off(4, 8), 6);
    finish_chapters_before(&mut state, 3, capital);
    begin_mission(&mut state, slot(3, 1), isolated, 110);
    finish_exploration(&mut state);
    (state, isolated, move_host)
}

/// Mongols 4/2 ("Carry the khan's pass": GreatDeed + Garrison) active and stale in distant
/// `mission_city` at turn 210, so rival 1/1 stops 4/2 cleanly in peace while a different city
/// wants Yam Relay Station (or already has it under way).
fn mongols_great_deed_stop_state(
    ongoing_in_other: bool,
    industry: bool,
) -> (GameState, CityId, CityId) {
    let mut state = mission_game(Faction::Mongols, 24, 14, 210, industry, Terrain::Plains);
    state.player_mut(ME).gold = 400;
    let capital = add_city(&mut state, ME, off(4, 6), 10);
    let other_city = add_city(&mut state, ME, off(9, 6), 10);
    let town3 = add_city(&mut state, ME, off(4, 11), 8);
    let mission_city = add_city(&mut state, ME, off(15, 6), 6);
    add_city(&mut state, RIVAL, off(21, 2), 6);
    add_buildings(
        &mut state,
        &[capital, other_city, town3, mission_city],
        &[
            BuildingKind::Walls,
            BuildingKind::Granary,
            BuildingKind::Workshop,
            BuildingKind::Market,
            BuildingKind::Bank,
        ],
    );
    add_garrison_army(&mut state, ME, off(4, 6), 5);
    add_garrison_army(&mut state, ME, off(9, 6), 3);
    finish_slots(&mut state, &[slot(1, 2), slot(2, 2), slot(3, 1)], capital);
    // Start 4/2 at turn 1 (age 209 at turn 210) so staleness makes rival 1/1 in `mission_city`
    // exceed `2 * worth(4/2)` and trigger a clean stop in peace.
    assert!(off(4, 6).distance(off(15, 6)) >= 6);
    begin_mission(&mut state, slot(4, 2), mission_city, 1);
    let hall_city = if ongoing_in_other {
        let c = state.cities.get_mut(&other_city).unwrap();
        c.producing = Some(ProductionItem::Wonder {
            building: BuildingKind::YamRelayStation,
            tile: off(10, 6),
        });
        c.production_stored = 100;
        other_city
    } else {
        capital
    };
    finish_exploration(&mut state);
    (state, mission_city, hall_city)
}

#[test]
fn wonder_mission_stopped_no_longer_orders_wonder_in_old_host() {
    for industry in [true, false] {
        let (state, isolated, _) = mongols_wonder_mission_state(false, industry);
        let orders = assert_clean_hard_turn(
            &state,
            isolated,
            &format!("wonder stopped (industry={industry})"),
        );
        assert!(orders.contains(&Order::PursueMission {
            chapter: 3,
            route: 1,
            city: None,
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                city,
                item: ProductionItem::Wonder { building: BuildingKind::GrandCanal, .. }
            } if *city == isolated
        )));
    }
}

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
        assert!(orders.contains(&Order::PursueMission {
            chapter: 3,
            route: 1,
            city: Some(new_host),
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                city,
                item: ProductionItem::Wonder { building: BuildingKind::GrandCanal, .. }
            } if *city == isolated
        )));
    }
}

#[test]
fn mongols_stop_great_deed_no_longer_orders_yam_relay_station_in_other_city() {
    for industry in [true, false] {
        let (state, _, other_city) = mongols_great_deed_stop_state(false, industry);
        let orders = assert_clean_hard_turn(
            &state,
            other_city,
            &format!("mongols stop great deed (industry={industry})"),
        );
        assert!(orders.contains(&Order::PursueMission {
            chapter: 4,
            route: 2,
            city: None,
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                item: ProductionItem::Wonder {
                    building: BuildingKind::YamRelayStation,
                    ..
                },
                ..
            }
        )));
    }
}

#[test]
fn byzantium_stop_great_deed_no_longer_orders_walls_of_constantinople_in_routine_production() {
    for industry in [true, false] {
        let mut state = mission_game(Faction::Byzantium, 20, 14, 160, industry, Terrain::Plains);
        let capital = add_city(&mut state, ME, off(4, 6), 10);
        add_city(&mut state, ME, off(9, 6), 8);
        add_city(&mut state, ME, off(4, 11), 8);
        add_city(&mut state, ME, off(10, 11), 8);
        add_city(&mut state, RIVAL, off(17, 2), 6);
        add_garrison_army(&mut state, ME, off(4, 6), 6);
        add_buildings(
            &mut state,
            &[capital],
            &[
                BuildingKind::Walls,
                BuildingKind::Granary,
                BuildingKind::Workshop,
                BuildingKind::Library,
                BuildingKind::Market,
                BuildingKind::Mill,
                BuildingKind::Forge,
                BuildingKind::Bank,
                BuildingKind::University,
                BuildingKind::Factory,
                BuildingKind::ResearchLab,
                BuildingKind::StockExchange,
                BuildingKind::Supermarket,
            ],
        );
        finish_slots(
            &mut state,
            &[slot(1, 2), slot(2, 1), slot(3, 1), slot(4, 2)],
            capital,
        );
        begin_mission(&mut state, slot(4, 1), capital, 1);
        state
            .player_mut(ME)
            .missions
            .get_mut(&slot(4, 1).key())
            .unwrap()
            .counts[1] = 4;
        finish_exploration(&mut state);

        let orders = assert_clean_hard_turn(
            &state,
            capital,
            &format!("byzantium stop great deed (industry={industry})"),
        );
        assert!(orders.contains(&Order::PursueMission {
            chapter: 4,
            route: 1,
            city: None,
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                city,
                item: ProductionItem::Building { building: BuildingKind::WallsOfConstantinople }
            } if *city == capital
        )));
    }
}

#[test]
fn ongoing_closed_builds_switch_to_legal_fallback() {
    for industry in [true, false] {
        let (state, _, other_city) = mongols_great_deed_stop_state(true, industry);
        let orders = assert_clean_hard_turn(
            &state,
            other_city,
            &format!("ongoing yam relay station (industry={industry})"),
        );
        assert!(orders.contains(&Order::PursueMission {
            chapter: 4,
            route: 2,
            city: None,
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                city,
                item: ProductionItem::Wonder { building: BuildingKind::YamRelayStation, .. }
            } if *city == other_city
        )));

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
        assert!(orders.contains(&Order::PursueMission {
            chapter: 3,
            route: 1,
            city: None,
        }));
        assert!(!orders.iter().any(|o| matches!(
            o,
            Order::SetProduction {
                city,
                item: ProductionItem::Wonder { building: BuildingKind::GrandCanal, .. }
            } if *city == isolated
        )));
    }
}

fn india_great_deed_state(
    all_offices: bool,
    gold: i32,
    routine_buy_setup: bool,
) -> (GameState, Slot, CityId) {
    let great_deed = Slot::all()
        .find(|s| s.has_great_deed(Faction::India))
        .expect("India GreatDeed mission");
    let terrain = if routine_buy_setup {
        Terrain::Desert
    } else {
        Terrain::Plains
    };
    let mut state = mission_game(Faction::India, 24, 14, 200, false, terrain);
    state.player_mut(ME).gold = gold;
    if routine_buy_setup {
        state.player_mut(ME).techs.clear();
        for tech in TechId::ALL {
            if legatum_core::eras::era_of_tech(tech) == 0 || tech == TechId::Currency {
                state.player_mut(ME).techs.insert(tech);
            }
        }
    }
    let cap = add_city(&mut state, ME, off(3, 4), 10);
    let c2 = add_city(&mut state, ME, off(7, 4), 10);
    let c3 = add_city(&mut state, ME, off(3, 8), 10);
    add_city(&mut state, RIVAL, off(21, 2), 6);
    add_garrison_army(&mut state, ME, off(3, 4), 6);
    let office_cities: &[CityId] = if all_offices {
        &[cap, c2, c3]
    } else {
        &[cap, c2]
    };
    add_buildings(&mut state, office_cities, &[BuildingKind::Market]);
    add_buildings(&mut state, &[cap, c2, c3], &[BuildingKind::Walls]);
    if routine_buy_setup {
        add_buildings(
            &mut state,
            &[cap, c2, c3],
            &[
                BuildingKind::Granary,
                BuildingKind::Workshop,
                BuildingKind::Library,
            ],
        );
    }
    finish_chapters_before(&mut state, great_deed.chapter, cap);
    begin_mission(&mut state, great_deed, c2, 130);
    finish_exploration(&mut state);
    (state, great_deed, c3)
}

#[test]
fn india_stops_great_deed_blocks_diwan_but_keeps_legal_revenue_offices() {
    let diwan = ProductionItem::Building {
        building: BuildingKind::ImperialDiwan,
    };
    let (state_diwan, great_deed, _) = india_great_deed_state(true, 800, false);
    let view_diwan = player_view(&state_diwan, ME);

    let mut p_open = hard_planner(&view_diwan, Faction::India);
    p_open.plan_faction_goal();
    assert!(p_open.orders.iter().any(|o| matches!(
        o,
        Order::SetProduction { item, .. } | Order::BuyItem { item, .. } if *item == diwan
    )));

    let mut p_closed = hard_planner(&view_diwan, Faction::India);
    let mut proj = ProjectedMissions::from_view(&view_diwan, Faction::India);
    assert!(proj.apply_order(great_deed.chapter, great_deed.route, None, |_, _| true));
    p_closed.projected_missions = Some(proj);
    p_closed.plan_faction_goal();
    assert!(!p_closed.orders.iter().any(|o| matches!(
        o,
        Order::SetProduction { item, .. } | Order::BuyItem { item, .. } if *item == diwan
    )));

    // Missing Revenue Office (`Market`) must still be ordered even when the Great Deed stops.
    let (state_office, great_deed, missing_city) = india_great_deed_state(false, 2000, false);
    let view_office = player_view(&state_office, ME);
    let office = ProductionItem::Building {
        building: BuildingKind::Market,
    };
    let mut p_office = hard_planner(&view_office, Faction::India);
    let mut proj = ProjectedMissions::from_view(&view_office, Faction::India);
    assert!(proj.apply_order(great_deed.chapter, great_deed.route, None, |_, _| true));
    p_office.projected_missions = Some(proj);
    p_office.plan_faction_goal();
    assert!(p_office.orders.iter().any(|o| matches!(
        o,
        Order::SetProduction { city, item } | Order::BuyItem { city, item }
            if *city == missing_city && *item == office
    )));
}

/// Exercises the routine `plan_buy` gate directly (calling `plan_buy` without `plan_faction_goal`,
/// `plan_victory`, or `mission_buys`): fails if `mission_closed` is removed from `plan_buy`'s
/// routine loop.
#[test]
fn routine_plan_buy_skips_mission_closed_diwan_without_goal_chain() {
    let (state, great_deed, _) = india_great_deed_state(true, 8000, true);
    let view = player_view(&state, ME);
    let diwan = ProductionItem::Building {
        building: BuildingKind::ImperialDiwan,
    };

    // Control: routine `plan_buy` buys ImperialDiwan when Great Deed is open.
    let mut p_open = hard_planner(&view, Faction::India);
    p_open.plan_buy_for_test();
    assert!(
        p_open
            .orders
            .iter()
            .any(|o| matches!(o, Order::BuyItem { item, .. } if *item == diwan)),
        "control: routine plan_buy should buy ImperialDiwan when open, orders={:?}",
        p_open.orders
    );

    // Closed: stopping Great Deed blocks routine `plan_buy` from buying ImperialDiwan.
    let mut p_closed = hard_planner(&view, Faction::India);
    p_closed.orders.push(Order::PursueMission {
        chapter: great_deed.chapter,
        route: great_deed.route,
        city: None,
    });
    let mut proj = ProjectedMissions::from_view(&view, Faction::India);
    assert!(proj.apply_order(great_deed.chapter, great_deed.route, None, |_, _| true));
    p_closed.projected_missions = Some(proj);
    p_closed.plan_buy_for_test();
    assert!(
        !p_closed
            .orders
            .iter()
            .any(|o| matches!(o, Order::BuyItem { item, .. } if *item == diwan)),
        "closed Great Deed must block routine plan_buy from buying ImperialDiwan, orders={:?}",
        p_closed.orders
    );
    assert_no_mission_order_failed(&state, &p_closed.orders, "closed routine plan_buy");
}

/// Exercises both late Gold-swap passes (`fund_production_runway` and `fund_campaign_clock`)
/// gated through `gold_swap_allows(city, item)`: pausing an unfunded troop or funding a campaign
/// clock must not revert to or select a mission-closed Wonder (`GrandCanal`).
#[test]
fn funding_passes_skip_mission_closed_wonder() {
    // 1. `fund_production_runway`: `isolated` is nearly done building Grand Canal when 3/1 stops;
    //    routine production swapped to a troop fallback and negative net Gold pauses the troop.
    let (mut state, isolated, _) = mongols_wonder_mission_state(false, false);
    let grand_canal = ProductionItem::Wonder {
        building: BuildingKind::GrandCanal,
        tile: off(23, 8),
    };
    {
        let c = state.cities.get_mut(&isolated).unwrap();
        c.producing = Some(grand_canal);
        c.production_stored = 380;
    }
    state.player_mut(ME).gold = 10;
    for pos in off(4, 8).within_iter(3) {
        if state.map.get(pos).is_some_and(|t| t.terrain.is_land())
            && !state.units.values().any(|u| u.pos == pos)
        {
            spawn_unit(&mut state, ME, UnitKind::Infantry, pos);
        }
    }
    finish_exploration(&mut state);
    let view = player_view(&state, ME);
    assert!(view.economy.gold_per_turn.total < -10);

    let mut p = hard_planner(&view, Faction::Mongols);
    p.orders.push(Order::PursueMission {
        chapter: 3,
        route: 1,
        city: None,
    });
    let mut proj = ProjectedMissions::from_view(&view, Faction::Mongols);
    assert!(proj.apply_order(3, 1, None, |_, _| true));
    p.projected_missions = Some(proj);
    p.orders.push(Order::SetProduction {
        city: isolated,
        item: ProductionItem::Unit {
            unit: UnitKind::Infantry,
        },
    });
    p.fund_production_runway();
    assert!(
        p.orders.iter().any(|o| matches!(
            o,
            Order::SetProduction { city, item } if *city == isolated && *item != grand_canal
        )),
        "fund_production_runway must keep a legal non-GrandCanal fallback, orders={:?}",
        p.orders
    );
    assert_no_mission_order_failed(&state, &p.orders, "fund_production_runway");

    // 2. `fund_campaign_clock`: idle `isolated` after stopping 3/1 with an active campaign
    //    deadline and 390 banked Production on `GrandCanal` (so `GrandCanal` quotes 1 turn vs
    //    2 turns for Farm at the same current city Gold) must not pick closed `GrandCanal`.
    let (mut state_clk, isolated_clk, _) = mongols_wonder_mission_state(false, false);
    add_buildings(
        &mut state_clk,
        &[isolated_clk],
        &[
            BuildingKind::Market,
            BuildingKind::Bank,
            BuildingKind::StockExchange,
        ],
    );
    state_clk
        .cities
        .get_mut(&isolated_clk)
        .unwrap()
        .production_banked
        .push(legatum_core::state::BankedProduction {
            item: grand_canal,
            progress: 390,
        });
    finish_exploration(&mut state_clk);
    let view_clk = player_view(&state_clk, ME);
    // Confirm Grand Canal quotes 1 turn (strictly faster than Farm's 2 turns at equal city Gold),
    // so the campaign-clock check independently fails if `gold_swap_allows` drops `mission_closed`.
    let gc_clk_turns = view_clk
        .cities
        .iter()
        .find(|c| c.id == isolated_clk)
        .unwrap()
        .detail
        .as_ref()
        .unwrap()
        .options
        .iter()
        .find(|o| o.item == grand_canal)
        .expect("Grand Canal option")
        .turns;
    assert_eq!(gc_clk_turns, 1, "banked Grand Canal must quote 1 turn");
    let rival_city = state_clk.cities_of(RIVAL).next().expect("rival city").id;
    let mut p_clk = hard_planner(&view_clk, Faction::Mongols);
    p_clk.orders.push(Order::PursueMission {
        chapter: 3,
        route: 1,
        city: None,
    });
    let mut proj_clk = ProjectedMissions::from_view(&view_clk, Faction::Mongols);
    assert!(proj_clk.apply_order(3, 1, None, |_, _| true));
    p_clk.projected_missions = Some(proj_clk);
    p_clk.campaigns.active = Some(crate::Campaign {
        target: rival_city,
        start_turn: view_clk.turn.saturating_sub(2),
        committed: Vec::new(),
        deadline: Some(view_clk.turn + 5),
        expected_value: 100,
        target_was_unwalled: true,
        target_owner: Some(RIVAL),
    });
    p_clk.fund_campaign_clock();
    assert!(!p_clk.orders.iter().any(|o| matches!(
        o,
        Order::SetProduction {
            city,
            item: ProductionItem::Wonder { building: BuildingKind::GrandCanal, .. }
        } if *city == isolated_clk
    )));
    assert_no_mission_order_failed(&state_clk, &p_clk.orders, "fund_campaign_clock");
}

#[test]
fn controls_preserve_orders_when_permission_stays_open_or_missions_inactive() {
    // 1. Great Deed moved: great_deed_allowed stays true and city orders are bit-identical.
    let (mut state, mission_city, _) = mongols_great_deed_stop_state(false, false);
    let move_city = add_city(&mut state, ME, off(15, 11), 8);
    add_buildings(&mut state, &[move_city], &[BuildingKind::Walls]);
    state.cities.get_mut(&mission_city).unwrap().hp = 20;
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
    assert!(p_move.orders.contains(&Order::PursueMission {
        chapter: 4,
        route: 2,
        city: Some(move_city),
    }));
    assert!(
        p_move
            .projected_missions
            .as_ref()
            .is_some_and(ProjectedMissions::great_deed_allowed)
    );
    let mut p_with = hard_planner(&view, Faction::Mongols);
    p_with.choose_missions();
    p_with.plan_cities();
    let mut p_without = hard_planner(&view, Faction::Mongols);
    p_without.choose_missions();
    p_without.projected_missions = None;
    p_without.plan_cities();
    assert_eq!(p_with.orders, p_without.orders);
    assert!(validate_orders(&state, ME, &brain.orders(&view)).is_empty());

    // 2. Unrelated mission stopped while Wonder mission remains active: bit-identical orders.
    let mut state_unrel = mission_game(Faction::Mongols, 28, 16, 120, false, Terrain::Plains);
    let cap = add_city(&mut state_unrel, ME, off(4, 8), 8);
    let connected = add_city(&mut state_unrel, ME, off(9, 8), 8);
    let doomed = add_city(&mut state_unrel, ME, off(20, 8), 6);
    add_city(&mut state_unrel, RIVAL, off(25, 2), 6);
    add_garrison_army(&mut state_unrel, ME, off(4, 8), 6);
    finish_slots(&mut state_unrel, &[slot(1, 2), slot(2, 1)], cap);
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
    assert!(p_unrel.orders.contains(&Order::PursueMission {
        chapter: 1,
        route: 1,
        city: None,
    }));
    assert!(!p_unrel.mission_closed(
        connected,
        ProductionItem::Wonder {
            building: BuildingKind::GrandCanal,
            tile: off(10, 8),
        }
    ));
    let mut p_u_with = hard_planner(&view_unrel, Faction::Mongols);
    p_u_with.choose_missions();
    p_u_with.plan_cities();
    let mut p_u_without = hard_planner(&view_unrel, Faction::Mongols);
    p_u_without.choose_missions();
    p_u_without.projected_missions = None;
    p_u_without.plan_cities();
    assert_eq!(p_u_with.orders, p_u_without.orders);
    assert!(validate_orders(&state_unrel, ME, &brain_unrel.orders(&view_unrel)).is_empty());

    // 3. Mission continued, 4. Missions off, 5. Easy & Normal: projected_missions stays None.
    let mut state_cont = mission_game(Faction::Mongols, 28, 16, 120, false, Terrain::Plains);
    let cap = add_city(&mut state_cont, ME, off(4, 8), 8);
    let connected = add_city(&mut state_cont, ME, off(9, 8), 8);
    add_city(&mut state_cont, RIVAL, off(25, 2), 6);
    add_garrison_army(&mut state_cont, ME, off(4, 8), 6);
    finish_chapters_before(&mut state_cont, 3, cap);
    begin_mission(&mut state_cont, slot(3, 1), connected, 118);
    finish_exploration(&mut state_cont);
    let view_cont = player_view(&state_cont, ME);
    assert!(
        ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard)
            .planner_with(&view_cont, false)
            .projected_missions
            .is_none()
    );

    let mut state_off = state_cont.clone();
    state_off.setup.rule_experiments.missions = false;
    let view_off = player_view(&state_off, ME);
    assert!(
        ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard)
            .planner_with(&view_off, false)
            .projected_missions
            .is_none()
    );

    let (state_stop, _, _) = mongols_wonder_mission_state(false, false);
    let view_stop = player_view(&state_stop, ME);
    for diff in [AiDifficulty::Easy, AiDifficulty::Normal] {
        assert!(
            ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, diff)
                .planner_with(&view_stop, false)
                .projected_missions
                .is_none()
        );
    }
}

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
            .unwrap_or_else(|| panic!("{label}: expected projected_missions"));
        let mission_orders: Vec<Order> = p
            .orders
            .iter()
            .filter(|o| matches!(o, Order::PursueMission { .. }))
            .cloned()
            .collect();
        assert!(!mission_orders.is_empty());
        assert!(validate_orders(&state, ME, &mission_orders).is_empty());
        let (core_state, _) = resolve_turn(&state, &BTreeMap::from([(ME, mission_orders)]));
        assert_eq!(
            projected.great_deed_allowed(),
            legatum_core::missions::great_deed_open(&core_state, ME),
            "{label}: great_deed_allowed diverged"
        );
        for c in core_state.cities_of(ME) {
            for wonder in data::GREAT_WORKS {
                assert_eq!(
                    projected.wonder_allowed(c.id, wonder),
                    legatum_core::missions::wonder_blocker(&core_state, ME, c.id, wonder).is_none(),
                    "{label}: wonder_allowed({:?}, {wonder:?}) diverged",
                    c.id
                );
            }
        }
    }
}

/// Fail-first test for `score_race::finish_for_score` after #3891 enabled missions in Blitz/score
/// games: near the turn limit with a nearly finished closed Wonder (`GrandCanal`) already under
/// way and a legal fallback chosen in `plan_cities`, `finish_for_score` must not delete the
/// fallback or reselect the closed Wonder, while keeping normal legal score choices elsewhere.
#[test]
fn score_race_skips_mission_closed_wonder_near_turn_limit() {
    let (mut state, isolated, _) = mongols_wonder_mission_state(false, false);
    state.setup.rule_experiments.score_victory = true;
    state.setup.turn_limit = Some(state.turn + 6);
    // Pre-build every non-wonder building in `isolated` except `AirDefence` (zero routine value
    // with no enemy air), so `plan_cities` picks a non-scoring fallback while `finish_for_score`
    // sees both nearly-finished closed `GrandCanal` (1 turn) and legal `AirDefence` (<= 6 turns).
    {
        let c = state.cities.get_mut(&isolated).unwrap();
        for b in BuildingKind::ALL {
            if !data::is_great_work(b)
                && !matches!(
                    b,
                    BuildingKind::YamRelayStation
                        | BuildingKind::ImperialDiwan
                        | BuildingKind::WallsOfConstantinople
                        | BuildingKind::UpgradeWalls
                        | BuildingKind::AirDefence
                )
            {
                c.buildings.insert(b);
            }
        }
    }
    let grand_canal = ProductionItem::Wonder {
        building: BuildingKind::GrandCanal,
        tile: off(23, 8),
    };
    {
        let c = state.cities.get_mut(&isolated).unwrap();
        c.producing = Some(grand_canal);
        c.production_stored = 390;
    }
    finish_exploration(&mut state);

    let orders = assert_clean_hard_turn(&state, isolated, "score_race closed wonder near limit");
    assert!(
        orders.contains(&Order::PursueMission {
            chapter: 3,
            route: 1,
            city: None,
        }),
        "expected Hard to stop 3/1 in score game, orders={orders:?}"
    );
    assert!(
        orders.iter().any(|o| matches!(
            o,
            Order::SetProduction { city, item } if *city == isolated && *item != grand_canal
        )),
        "finish_for_score must preserve a legal non-GrandCanal SetProduction for {isolated:?}, orders={orders:?}"
    );

    // Control: when the wonder mission stays open in a healthy host near the turn limit,
    // `finish_for_score` keeps the nearly-finished legal Grand Canal unchanged.
    let mut state_open = mission_game(Faction::Mongols, 28, 16, 120, false, Terrain::Plains);
    state_open.setup.rule_experiments.score_victory = true;
    state_open.setup.turn_limit = Some(state_open.turn + 3);
    let cap = add_city(&mut state_open, ME, off(4, 8), 8);
    let connected = add_city(&mut state_open, ME, off(9, 8), 8);
    add_city(&mut state_open, RIVAL, off(25, 2), 6);
    add_garrison_army(&mut state_open, ME, off(4, 8), 6);
    finish_chapters_before(&mut state_open, 3, cap);
    begin_mission(&mut state_open, slot(3, 1), connected, 118);
    {
        let c = state_open.cities.get_mut(&connected).unwrap();
        c.producing = Some(ProductionItem::Wonder {
            building: BuildingKind::GrandCanal,
            tile: off(10, 8),
        });
        c.production_stored = 380;
    }
    finish_exploration(&mut state_open);
    let view_open = player_view(&state_open, ME);
    let mut brain_open =
        ScriptedBrain::with_difficulty(Faction::Mongols, 42, ME, AiDifficulty::Hard);
    let orders_open = brain_open.orders(&view_open);
    assert_no_mission_order_failed(&state_open, &orders_open, "score_race open control");
    assert!(
        !orders_open
            .iter()
            .any(|o| matches!(o, Order::SetProduction { city, .. } if *city == connected)),
        "open nearly-finished Grand Canal should still be kept in score game, orders={orders_open:?}"
    );
}
