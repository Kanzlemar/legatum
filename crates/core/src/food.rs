//! Automatic sharing of this turn's harvest. Stores never leave a city. The
//! commercial road graph, local yields and all sales are frozen before growth.
use crate::data::FOOD_PER_POP;
use crate::state::GameState;
use crate::types::{CityId, PlayerId, TechId, Yields};
use crate::{economy, roads};
use std::collections::{BTreeMap, BTreeSet};

type Harvest = BTreeMap<CityId, Yields>;
type Transfer = (PlayerId, PlayerId, i32);

pub fn bonus_percent(state: &GameState, player: PlayerId) -> i32 {
    let techs = &state.player(player).techs;
    if techs.contains(&TechId::Refrigeration) {
        30
    } else if techs.contains(&TechId::Railways) {
        20
    } else {
        10
    }
}

#[derive(Default)]
struct Network {
    // Positive balances can ship. Negative balances receive relief first.
    cities: Vec<(CityId, i32)>,
    surplus: i32,
    deficit: i32,
    bonus: i32,
    sold: i32,
    bought: i32,
}

impl Network {
    fn add(&mut self, id: CityId, net: i32) {
        self.cities.push((id, net));
        self.surplus += net.max(0);
        self.deficit += (-net).max(0);
    }

    // Contracts quote delivered Food. Only locally produced Food can be sold.
    // Reserve enough to meet domestic shortfalls, even if natural sharing
    // would leave some surplus in the donor's city.
    fn available(&self) -> i32 {
        (self.surplus + self.surplus * self.bonus / 100 - self.deficit - self.sold).max(0)
    }

    fn distribute(self, turn: u32, out: &mut BTreeMap<CityId, i32>) {
        let count = self.cities.len();
        if count == 1 && self.sold == 0 && self.bought == 0 {
            return;
        }
        let mut changes = vec![0; count];
        let mut shared = 0;
        if count > 1 {
            for (change, &(_, net)) in changes.iter_mut().zip(&self.cities) {
                let contribution = net.max(0) / 2;
                *change -= contribution;
                shared += contribution;
            }
        }
        // Accepting a sale may explicitly commit some of the half normally
        // retained at home. Charge only the extra needed for the contract.
        if self.sold > 0 {
            let needed = ((self.sold + self.deficit) * 100 + 99 + self.bonus) / (100 + self.bonus);
            for (change, &(_, net)) in changes.iter_mut().zip(&self.cities) {
                if shared >= needed {
                    break;
                }
                let extra = (net + *change).max(0).min(needed - shared);
                *change -= extra;
                shared += extra;
            }
        }
        // Rotate fractional tenths over ten turns. Even a small steady pool
        // earns its full technology bonus without fractional saved state.
        let phase = (turn % 10) as i32;
        let extra = (shared * (self.bonus / 10) + phase) / 10;
        let mut pool = shared + extra - self.sold + self.bought;
        // First cover the most negative balances. Equal deficits and leftover
        // growth points take turns so the oldest city cannot monopolize them.
        let start = turn as usize % count;
        let mut order: Vec<_> = (0..count).filter(|&i| self.cities[i].1 < 0).collect();
        order.sort_unstable_by_key(|&i| (self.cities[i].1, (i + count - start) % count));
        for i in order {
            let relief = pool.min(-self.cities[i].1);
            changes[i] += relief;
            pool -= relief;
        }
        for (i, (id, _)) in self.cities.into_iter().enumerate() {
            let odd = (i + count - start) % count < pool as usize % count;
            let delta = changes[i] + pool / count as i32 + i32::from(odd);
            if delta != 0 {
                out.insert(id, delta);
            }
        }
    }
}

#[derive(Default)]
struct Plan {
    sight: roads::CommercialSight,
    networks: BTreeMap<(PlayerId, usize), Network>,
    transfers: Vec<Transfer>,
}

impl Plan {
    fn new(state: &GameState, yields: &Harvest, viewer: Option<PlayerId>) -> Self {
        let mut plan = Self {
            sight: roads::CommercialSight::new(state, viewer),
            ..Self::default()
        };
        if !state.map.has_roads() {
            return plan;
        }
        for p in &state.players {
            if !p.alive || p.food_tribute.is_some() || p.tomb_work {
                continue;
            }
            let mut components = None;
            for c in state.cities_of(p.id) {
                let Some(y) = yields.get(&c.id) else { continue };
                let Some(i) = state.map.index(c.pos) else {
                    continue;
                };
                if !state.map.is_road(c.pos)
                    || !plan.sight.endpoint(state, c, i)
                    || c.producing
                        .is_some_and(|item| crate::rules::cities::egypt_building(state, c, item))
                {
                    continue;
                }
                let labels =
                    components.get_or_insert_with(|| plan.sight.components(state, p.id, p.id));
                let Some(label) = labels[i] else {
                    continue;
                };
                let net = plan
                    .networks
                    .entry((p.id, label))
                    .or_insert_with(|| Network {
                        bonus: bonus_percent(state, p.id),
                        ..Network::default()
                    });
                net.add(c.id, y.food - c.population * FOOD_PER_POP);
            }
        }
        if let Some(d) = &state.diplomacy {
            for deal in &d.food_deals {
                if deal.turns_left > 0 {
                    let delivered = plan.ship(state, deal.from, deal.to, deal.food_per_turn);
                    if delivered > 0 {
                        plan.transfers.push((deal.from, deal.to, delivered));
                    }
                }
            }
        }
        plan
    }

    // Check both partners' transit rights. An outpost on another disconnected
    // road may neither sell its owner's distant harvest nor receive that deal.
    fn ship(&mut self, state: &GameState, from: PlayerId, to: PlayerId, amount: i32) -> i32 {
        if from == to || state.at_war(from, to) {
            return 0;
        }
        let both = self.sight.components(state, from, to);
        let labels = |net: &Network| {
            net.cities
                .iter()
                .filter_map(|(id, _)| state.map.index(state.cities[id].pos).and_then(|i| both[i]))
                .collect::<BTreeSet<_>>()
        };
        let mut destinations = BTreeMap::new();
        for (&key, net) in &self.networks {
            if key.0 == to {
                for label in labels(net) {
                    destinations.insert(label, key);
                }
            }
        }
        let mut orders = Vec::new();
        let mut left = amount;
        for (&key, net) in &self.networks {
            if key.0 == from
                && net.available() > 0
                && let Some(dest) = labels(net).iter().find_map(|label| destinations.get(label))
            {
                let sent = left.min(net.available());
                orders.push((key, *dest, sent));
                left -= sent;
                if left == 0 {
                    break;
                }
            }
        }
        for (src, dest, sent) in orders {
            self.networks.get_mut(&src).expect("source").sold += sent;
            self.networks.get_mut(&dest).expect("destination").bought += sent;
        }
        amount - left
    }
}

/// Signed deltas to apply after local yields (including Food projects, upkeep
/// and Nile production), before growth. Omitted cities have zero adjustment.
pub fn adjustments(
    state: &GameState,
    yields: &Harvest,
    viewer: Option<PlayerId>,
) -> BTreeMap<CityId, i32> {
    let mut out = BTreeMap::new();
    for network in Plan::new(state, yields, viewer).networks.into_values() {
        network.distribute(state.turn, &mut out);
    }
    out
}

/// Only sellers and buyers of relevant contracts can affect a forecast.
/// Include every competing destination of a seller to honor signing order.
fn participants(state: &GameState, player: PlayerId) -> BTreeSet<PlayerId> {
    let mut players = BTreeSet::from([player]);
    if let Some(d) = &state.diplomacy {
        let mut sellers = BTreeSet::from([player]);
        sellers.extend(
            d.food_deals
                .iter()
                .filter(|f| f.to == player)
                .map(|f| f.from),
        );
        for deal in &d.food_deals {
            if sellers.contains(&deal.from) {
                players.extend([deal.from, deal.to]);
            }
        }
    }
    players
}

/// Reproduce the engine's pre-growth harvest, including Production already
/// sent abroad from a Food project. Reuse the viewer's corridor work if known.
fn harvest(
    state: &GameState,
    players: &BTreeSet<PlayerId>,
    viewer: Option<PlayerId>,
    exports: Option<&BTreeMap<CityId, i32>>,
) -> Harvest {
    let mut yields = Harvest::new();
    if !state.map.has_roads() || players.is_empty() {
        return yields;
    }
    let wonders = economy::map_wonders(state);
    for &p in players {
        let denials = economy::denial_sources(state, p);
        for city in state.cities_of(p) {
            let y = economy::city_totals_with_wonders_and_denials(state, city, &wonders, &denials);
            yields.insert(city.id, y);
        }
        if !state.setup.rule_experiments.industry {
            continue;
        }
        let owned;
        let outgoing = if let Some(out) = exports.filter(|_| viewer == Some(p)) {
            out
        } else {
            let corridors = if let Some(observer) = viewer {
                let visible = crate::visibility::visible_tiles(state, state.team_of(observer));
                crate::industry::corridors_for_player_visible(state, p, &yields, &visible)
            } else {
                crate::industry::corridors_for_player(state, p, &yields)
            };
            owned = crate::industry::transfers_from_corridors(&corridors).1;
            &owned
        };
        for (&id, &export) in outgoing {
            let city = &state.cities[&id];
            if export > 0 && city.owner == p {
                let y = economy::city_totals_with_wonders_denials_and_export(
                    state, city, &wonders, &denials, export,
                );
                yields.insert(id, y);
            }
        }
    }
    yields
}

pub fn forecast(state: &GameState, viewer: PlayerId) -> BTreeMap<CityId, i32> {
    forecast_inner(state, viewer, None)
}

pub fn forecast_with_exports(
    state: &GameState,
    viewer: PlayerId,
    corridor_out: &BTreeMap<CityId, i32>,
) -> BTreeMap<CityId, i32> {
    forecast_inner(state, viewer, Some(corridor_out))
}

fn forecast_inner(
    state: &GameState,
    viewer: PlayerId,
    exports: Option<&BTreeMap<CityId, i32>>,
) -> BTreeMap<CityId, i32> {
    if !state.map.has_roads() {
        return BTreeMap::new();
    }
    let yields = harvest(state, &participants(state, viewer), Some(viewer), exports);
    let mut deltas = adjustments(state, &yields, Some(viewer));
    deltas.retain(|id, _| state.cities[id].owner == viewer);
    deltas
}

pub fn exportable(state: &GameState, from: PlayerId, to: PlayerId) -> i32 {
    exportable_inner(state, from, to, None)
}

pub fn exportable_visible(
    state: &GameState,
    from: PlayerId,
    to: PlayerId,
    viewer: PlayerId,
) -> i32 {
    exportable_inner(state, from, to, Some(viewer))
}

fn exportable_inner(
    state: &GameState,
    from: PlayerId,
    to: PlayerId,
    viewer: Option<PlayerId>,
) -> i32 {
    if !state.map.has_roads() || state.at_war(from, to) {
        return 0;
    }
    let mut players = participants(state, from);
    players.insert(to);
    let yields = harvest(state, &players, viewer, None);
    let mut plan = Plan::new(state, &yields, viewer);
    // A temporary road closure must not let a seller promise the same
    // harvest twice. Delivered amounts are already deducted in the plan.
    let promised: i32 = state
        .diplomacy
        .iter()
        .flat_map(|d| &d.food_deals)
        .filter(|deal| deal.from == from && deal.turns_left > 0)
        .map(|deal| deal.food_per_turn)
        .sum();
    let delivered: i32 = plan
        .transfers
        .iter()
        .filter(|(seller, _, _)| *seller == from)
        .map(|(_, _, amount)| *amount)
        .sum();
    (plan.ship(state, from, to, i32::MAX) - (promised - delivered)).max(0)
}

pub fn effective_food_transfers(state: &GameState) -> Vec<Transfer> {
    transfers(state, None)
}

pub fn effective_food_transfers_visible(state: &GameState, viewer: PlayerId) -> Vec<Transfer> {
    transfers(state, Some(viewer))
}

fn transfers(state: &GameState, viewer: Option<PlayerId>) -> Vec<Transfer> {
    let Some(d) = state
        .diplomacy
        .as_ref()
        .filter(|d| !d.food_deals.is_empty())
    else {
        return Vec::new();
    };
    let players = match viewer {
        Some(p) => participants(state, p),
        None => d.food_deals.iter().flat_map(|f| [f.from, f.to]).collect(),
    };
    let yields = harvest(state, &players, viewer, None);
    let mut result = Plan::new(state, &yields, viewer).transfers;
    if let Some(p) = viewer {
        result.retain(|&(a, b, _)| a == p || b == p);
    }
    result
}

#[cfg(test)]
#[path = "food_tests.rs"]
mod tests;
