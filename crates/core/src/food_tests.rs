use super::*;
use crate::diplomacy::ActiveFoodDeal;
use crate::game::blank_game;
use crate::hex::Hex;
use crate::rules::test_support::bare_city;
use crate::state::{GameSetup, Map};
use crate::types::{Faction, Terrain};

const A: PlayerId = PlayerId(0);
const B: PlayerId = PlayerId(1);
const C: PlayerId = PlayerId(2);

fn fixture(owners: &[PlayerId], net: &[i32]) -> (GameState, Harvest) {
    let mut setup = GameSetup::all_ai(12);
    setup.players.truncate(3);
    setup.players[0].faction = Faction::Rome;
    setup.deals = true;
    let mut state = blank_game(&setup, Map::new(40, 12, Terrain::Grassland));
    let mut yields = Harvest::new();
    let mut positions = vec![];
    for (idx, &owner) in owners.iter().enumerate() {
        let id = CityId(idx as u32 + 1);
        let pos = Hex::from_offset(3 + idx as i32 * 5, 5);
        let mut city = bare_city(id, owner, pos, idx == 0);
        city.population = 6;
        state.cities.insert(id, city);
        positions.push(pos);
        yields.insert(id, Yields::new(12 + net[idx], 0, 0, 0));
    }
    roads::connect(&mut state.map, positions[0], &positions[1..]);
    (state, yields)
}

#[test]
fn deficit_then_growth_with_replacement_tech_rates() {
    let (mut s, y) = fixture(&[A, A], &[20, -10]);
    for (tech, extra) in [
        (None, 1),
        (Some(TechId::Railways), 2),
        (Some(TechId::Refrigeration), 3),
    ] {
        if let Some(t) = tech {
            s.player_mut(A).techs.insert(t);
        }
        let changes = adjustments(&s, &y, None);
        assert_eq!(changes.values().sum::<i32>(), extra);
        assert!(changes[&CityId(2)] >= 10);
        assert!(changes[&CityId(1)] >= -10);
    }
    s.cities.get_mut(&CityId(2)).unwrap().resistance = 1;
    assert!(adjustments(&s, &y, None).is_empty());
}

#[test]
fn rotating_remainders_preserve_small_network_bonus() {
    let (mut s, y) = fixture(&[A, A], &[2, 0]);
    let mut growth = [0, 0];
    for turn in 1..=10 {
        s.turn = turn;
        let d = adjustments(&s, &y, None);
        for (idx, v) in growth.iter_mut().enumerate() {
            *v += d.get(&CityId(idx as u32 + 1)).copied().unwrap_or(0);
        }
    }
    assert_eq!(growth.iter().sum::<i32>(), 1);
    assert!((5..=6).contains(&growth[1]));
}

fn contract(s: &mut GameState, from: PlayerId, to: PlayerId, rate: i32) {
    s.diplomacy
        .as_mut()
        .unwrap()
        .food_deals
        .push(ActiveFoodDeal {
            from,
            to,
            food_per_turn: rate,
            turns_left: 30,
        });
}

#[test]
fn sales_draw_on_current_harvest_only_and_imports_cannot_be_resold() {
    let (mut s, y) = fixture(&[A, B, C], &[10, 0, 0]);
    s.cities.get_mut(&CityId(2)).unwrap().food_stored = 500;
    contract(&mut s, A, B, 11);
    contract(&mut s, B, C, 8);
    contract(&mut s, A, C, 1);
    let plan = Plan::new(&s, &y, None);
    assert_eq!(plan.transfers, vec![(A, B, 11)]);
    let d = adjustments(&s, &y, None);
    assert_eq!(d[&CityId(1)], -10);
    assert_eq!(d[&CityId(2)], 11);
    assert!(!d.contains_key(&CityId(3)));
}

#[test]
fn sales_protect_domestic_shortfalls_and_cannot_teleport_from_a_disconnected_city() {
    let (mut s, y) = fixture(&[A, A, B], &[20, -7, 0]);
    contract(&mut s, A, B, 30);
    let plan = Plan::new(&s, &y, None);
    assert_eq!(plan.transfers, vec![(A, B, 15)]);
    let d = adjustments(&s, &y, None);
    assert_eq!(d[&CityId(1)], -20);
    assert_eq!(d[&CityId(2)], 7);
    assert_eq!(d[&CityId(3)], 15);
    s.cities.get_mut(&CityId(1)).unwrap().pos = Hex::from_offset(35, 5);
    assert!(Plan::new(&s, &y, None).transfers.is_empty());
    assert!(adjustments(&s, &y, None).is_empty());
}

#[test]
fn tribute_and_tomb_cannot_pay_twice_with_the_same_harvest() {
    let (mut s, y) = fixture(&[A, A, B], &[20, -3, 0]);
    contract(&mut s, A, B, 4);
    s.player_mut(A).food_tribute = Some(crate::objectives::Treatise {
        era: 2,
        price: 50,
        paid: 0,
    });
    assert!(adjustments(&s, &y, None).is_empty());
    s.player_mut(A).food_tribute = None;
    s.player_mut(A).tomb_work = true;
    assert!(adjustments(&s, &y, None).is_empty());
}

#[test]
fn interrupted_sale_reserves_food_until_expiry() {
    let (mut s, _) = fixture(&[A, B, C], &[0, 0, 0]);
    s.cities.get_mut(&CityId(1)).unwrap().population = 1;
    s.cities
        .get_mut(&CityId(1))
        .unwrap()
        .buildings
        .insert(crate::types::BuildingKind::Granary);
    s.cities.get_mut(&CityId(3)).unwrap().pos = Hex::from_offset(35, 5);
    let available = exportable(&s, A, B);
    assert!(available > 0);
    contract(&mut s, A, C, 1);
    assert_eq!(exportable(&s, A, B), available - 1);
    s.diplomacy.as_mut().unwrap().food_deals.clear();
    assert_eq!(exportable(&s, A, B), available);
}
