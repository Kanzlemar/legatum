//! Diagnostic-only (#3894) Fortify wall-cost shadow observer for `legatum-sim`.
//!
//! Compares same-state Hard AI plans on identical copied pre-turn planner memory:
//! - Control: unchanged Hard planner (`fortify_shadow_estimate = false`), checked for exact parity
//!   against the original live submitted orders.
//! - Treatment: identical copied planner memory with ONLY quoted `Deed::Fortify(_)` production
//!   estimated as current visible quote net stored once plus `data::upgrade_walls_cost` per
//!   subsequent missing tier (respecting existing `walls_level` and `walls_upgrades`; unquoted
//!   paths skipped).
//!
//! Never mutates live state, live brains, live orders, RNG, saves, or existing telemetry fields.

use legatum_ai::Brain;
use legatum_ai::fortify_shadow::{ActiveMissionEval, MissionCandidateEval, has_fortify_cost_delta};
use legatum_core::missions::{Deed, Slot, Status};
use legatum_core::{AiDifficulty, Faction, GameState, Order, PlayerId, PlayerView, ViewCache};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const FORTIFY_SHADOW_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionActionKind {
    Start,
    Move,
    Stop,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmittedMissionOrder {
    pub chapter: u8,
    pub route: u8,
    pub action: MissionActionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_city: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_city: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_city_name: Option<String>,
    pub has_fortify_deed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fortify_target_upgrades: Option<u8>,
}

/// Mutually exclusive partition of changed turns (`by_change_kind.values().sum() == changed_turns`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionChangeKind {
    /// Identical mission `(chapter, route, action)` set; only target city differs.
    SameSlotDifferentCity,
    /// Same start count and unchanged stops/moves, with at least one started slot replaced by a
    /// different `(chapter, route)` and no concurrent same-slot city change.
    DisplacedRoute,
    /// Only Stop decisions differ (stop added, removed, or switched to a different active slot).
    StopChange,
    /// Only Move decisions differ (move added, removed, or switched to a different active slot).
    MoveChange,
    /// Only Start count differs (e.g. start vs no start, or 2 starts vs 1 start).
    StartCountChange,
    /// Compound change across multiple dimensions (e.g. stop + start/move, or both same-slot city
    /// change and displaced route in a 2-slot turn).
    MixedChange,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SameSlotCityDiff {
    pub chapter: u8,
    pub route: u8,
    pub action: MissionActionKind,
    pub ctrl_city: Option<u32>,
    pub ctrl_city_name: Option<String>,
    pub treat_city: Option<u32>,
    pub treat_city_name: Option<String>,
    pub has_fortify_deed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fortify_target_upgrades: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionOrderDiff {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_kind: Option<MissionChangeKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub same_slot_different_city: Vec<SameSlotCityDiff>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ctrl_only_orders: Vec<SubmittedMissionOrder>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub treat_only_orders: Vec<SubmittedMissionOrder>,
    pub stop_changed: bool,
    pub move_changed: bool,
    pub start_changed: bool,
    pub route_displaced: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchValidationError {
    pub index: usize,
    pub order: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FortifyShadowSummary {
    /// Total living Hard AI seat-turns with missions enabled (and not ignored).
    pub hard_mission_seat_turns: u32,
    /// Seat-turns with no quoted unfinished Fortify deed whose production estimate differs.
    pub no_fortify_delta_turns: u32,
    /// Seat-turns where >=1 quoted unfinished Fortify deed had baseline != shadow production.
    pub fortify_delta_turns: u32,
    /// Subset of `fortify_delta_turns` where live, control probe, and treatment probe all
    /// emitted zero mission orders.
    pub fortify_delta_no_mission_order_turns: u32,
    /// Subset of `fortify_delta_turns` where BOTH full shadow copies ran `Brain::orders(&view)`
    /// on identical copied pre-turn planner memory.
    pub full_shadow_compared_turns: u32,
    /// Full-shadow-compared turns where actually submitted mission orders matched.
    pub unchanged_mission_order_turns: u32,
    /// Full-shadow-compared turns where actually submitted mission orders differed.
    pub changed_turns: u32,
    /// Mutually exclusive partition of `changed_turns` (sum == `changed_turns`).
    pub by_change_kind: BTreeMap<MissionChangeKind, u32>,
    /// Non-exclusive per-dimension flags over `changed_turns`.
    pub changed_with_same_slot_different_city: u32,
    pub changed_with_stop_change: u32,
    pub changed_with_move_change: u32,
    pub changed_with_start_change: u32,
    pub changed_with_displaced_route: u32,
    /// Full-batch and mission-order parity between original live submitted orders and shadow
    /// control orders across `full_shadow_compared_turns`.
    pub parity_checked_turns: u32,
    pub parity_exact_order_match_turns: u32,
    pub parity_mission_order_match_turns: u32,
    pub parity_mismatch_turns: u32,
    /// Turns where `choose_missions` probe differed from full `orders(&view)` mission orders.
    pub probe_vs_submitted_mismatch_turns: u32,
    /// Turns where non-mission orders differed between shadow control and shadow treatment.
    pub non_mission_side_effect_turns: u32,
    /// Core full-batch validation (`rules::validate_orders`) across `full_shadow_compared_turns`.
    pub ctrl_batch_valid_turns: u32,
    pub ctrl_batch_invalid_turns: u32,
    pub treat_batch_valid_turns: u32,
    pub treat_batch_invalid_turns: u32,
    /// Core full-batch validation across `changed_turns` specifically.
    pub changed_turns_both_valid: u32,
    pub changed_turns_ctrl_invalid: u32,
    pub changed_turns_treat_invalid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FortifyShadowTurn {
    pub turn: u32,
    pub seat: u8,
    pub faction: Faction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_label: Option<String>,
    pub turns_remaining: i32,
    pub changed: bool,
    pub diff: MissionOrderDiff,
    pub live_mission_orders: Vec<SubmittedMissionOrder>,
    pub ctrl_mission_orders: Vec<SubmittedMissionOrder>,
    pub treat_mission_orders: Vec<SubmittedMissionOrder>,
    pub live_vs_ctrl_orders_exact_match: bool,
    pub live_vs_ctrl_missions_exact_match: bool,
    pub probe_vs_submitted_missions_exact_match: bool,
    pub ctrl_vs_treat_non_mission_orders_exact_match: bool,
    pub live_total_orders: usize,
    pub ctrl_total_orders: usize,
    pub treat_total_orders: usize,
    pub ctrl_batch_valid: bool,
    pub treat_batch_valid: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ctrl_batch_errors: Vec<BatchValidationError>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub treat_batch_errors: Vec<BatchValidationError>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_missions: Vec<ActiveMissionEval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<MissionCandidateEval>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FortifyShadowTelemetry {
    pub schema_version: u32,
    pub summary: FortifyShadowSummary,
    /// Untruncated per-turn detail for every full-shadow-compared `(turn, seat)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turns: Vec<FortifyShadowTurn>,
}

/// Pre-turn snapshot captured BEFORE live `brain.orders(&view)` mutates the live brain.
pub struct PreparedSeat {
    seat: PlayerId,
    faction: Faction,
    search_label: Option<String>,
    view: PlayerView,
    pre_turn_ctrl: Box<dyn Brain>,
}

pub struct PreparedTurn {
    turn: u32,
    no_delta_seats: Vec<u8>,
    delta_seats: Vec<PreparedSeat>,
}

/// Stateful per-game collector owned by `telemetry::Collector`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Observer {
    summary: FortifyShadowSummary,
    turns: Vec<FortifyShadowTurn>,
    seen: BTreeSet<(u32, u8)>,
}

impl Observer {
    /// Capture pre-turn Hard brain snapshots BEFORE live orders are planned for `state.turn`.
    /// Never mutates live state or live brains.
    pub fn prepare_turn<'a>(
        state: &GameState,
        ignore_missions: &[bool; 8],
        seat_brain: impl Fn(PlayerId) -> Option<&'a dyn Brain>,
        view_cache: &mut ViewCache,
    ) -> Option<PreparedTurn> {
        if state.finished || !state.setup.rule_experiments.missions {
            return None;
        }
        let public = legatum_core::public_view(state);
        let mut no_delta_seats = Vec::new();
        let mut delta_seats = Vec::new();
        let mut truth: Option<std::sync::Arc<GameState>> = None;

        for p in &state.players {
            if !p.alive || p.is_human || ignore_missions[usize::from(p.id.0)] {
                continue;
            }
            if state
                .setup
                .players
                .get(usize::from(p.id.0))
                .is_none_or(|sp| sp.difficulty != AiDifficulty::Hard)
            {
                continue;
            }
            let Some(brain) = seat_brain(p.id) else {
                continue;
            };
            // Only observe Hard scripted/search brains that support exact shadow cloning.
            if brain
                .plan_profile()
                .is_none_or(|prof| prof.difficulty != Some(AiDifficulty::Hard))
            {
                continue;
            }
            let view = legatum_core::player_view_cached(
                state,
                p.id,
                &public,
                legatum_core::ViewDetail::Decisions,
                view_cache,
            );
            if view.missions.is_empty() {
                continue;
            }
            if !has_fortify_cost_delta(&view) {
                no_delta_seats.push(p.id.0);
                continue;
            }
            let Some(mut pre_turn_ctrl) = brain.clone_fortify_shadow(false) else {
                continue;
            };
            if pre_turn_ctrl.wants_true_state() {
                let t = truth
                    .get_or_insert_with(|| std::sync::Arc::new(state.clone()))
                    .clone();
                pre_turn_ctrl.observe_true_state(t);
            }
            let search_label = brain
                .plan_profile()
                .and_then(|prof| prof.search.map(|cfg| cfg.label()));
            delta_seats.push(PreparedSeat {
                seat: p.id,
                faction: p.faction,
                search_label,
                view,
                pre_turn_ctrl,
            });
        }

        Some(PreparedTurn {
            turn: state.turn,
            no_delta_seats,
            delta_seats,
        })
    }

    /// Compare shadow control and treatment plans against `live_orders` and `state` BEFORE
    /// `Session::step` resolves the turn.
    pub fn observe_turn(
        &mut self,
        state: &GameState,
        prepared: PreparedTurn,
        live_orders_map: &legatum_wasm::session::OrderMap,
    ) {
        for seat in prepared.no_delta_seats {
            if !self.seen.insert((prepared.turn, seat)) {
                continue;
            }
            self.summary.hard_mission_seat_turns += 1;
            self.summary.no_fortify_delta_turns += 1;
        }

        for item in prepared.delta_seats {
            if !self.seen.insert((prepared.turn, item.seat.0)) {
                continue;
            }
            self.summary.hard_mission_seat_turns += 1;
            self.summary.fortify_delta_turns += 1;

            let live_orders = live_orders_map
                .get(&item.seat)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let live_mission_orders = extract_mission_orders(live_orders, &item.view);

            let Some(probe) = item.pre_turn_ctrl.probe_fortify_missions(&item.view) else {
                // Defensive fallback: should not happen because `has_fortify_cost_delta` was true.
                self.summary.fortify_delta_no_mission_order_turns += 1;
                continue;
            };

            let needs_full = probe.ctrl_planned_orders != probe.treat_planned_orders
                || !probe.ctrl_planned_orders.is_empty()
                || !probe.treat_planned_orders.is_empty()
                || !live_mission_orders.is_empty();

            if !needs_full {
                self.summary.fortify_delta_no_mission_order_turns += 1;
                continue;
            }

            self.summary.full_shadow_compared_turns += 1;

            let mut shadow_ctrl = item
                .pre_turn_ctrl
                .clone_fortify_shadow(false)
                .expect("pre-turn Hard shadow control clone");
            let mut shadow_treat = item
                .pre_turn_ctrl
                .clone_fortify_shadow(true)
                .expect("pre-turn Hard shadow treatment clone");

            let ctrl_orders = shadow_ctrl.orders(&item.view);
            let treat_orders = shadow_treat.orders(&item.view);

            let ctrl_mission_orders = extract_mission_orders(&ctrl_orders, &item.view);
            let treat_mission_orders = extract_mission_orders(&treat_orders, &item.view);

            let probe_ctrl_missions =
                extract_mission_orders(&probe.ctrl_planned_orders, &item.view);
            let probe_treat_missions =
                extract_mission_orders(&probe.treat_planned_orders, &item.view);

            let live_vs_ctrl_orders_exact_match = live_orders == ctrl_orders.as_slice();
            let live_vs_ctrl_missions_exact_match = live_mission_orders == ctrl_mission_orders;
            let probe_vs_submitted_missions_exact_match = probe_ctrl_missions
                == ctrl_mission_orders
                && probe_treat_missions == treat_mission_orders;
            let ctrl_vs_treat_non_mission_orders_exact_match =
                non_mission_orders(&ctrl_orders) == non_mission_orders(&treat_orders);

            self.summary.parity_checked_turns += 1;
            if live_vs_ctrl_orders_exact_match {
                self.summary.parity_exact_order_match_turns += 1;
            } else {
                self.summary.parity_mismatch_turns += 1;
            }
            if live_vs_ctrl_missions_exact_match {
                self.summary.parity_mission_order_match_turns += 1;
            }
            if !probe_vs_submitted_missions_exact_match {
                self.summary.probe_vs_submitted_mismatch_turns += 1;
            }
            if !ctrl_vs_treat_non_mission_orders_exact_match {
                self.summary.non_mission_side_effect_turns += 1;
            }

            let ctrl_batch_errors = validate_batch(state, item.seat, &ctrl_orders);
            let treat_batch_errors = validate_batch(state, item.seat, &treat_orders);
            let ctrl_batch_valid = ctrl_batch_errors.is_empty();
            let treat_batch_valid = treat_batch_errors.is_empty();

            if ctrl_batch_valid {
                self.summary.ctrl_batch_valid_turns += 1;
            } else {
                self.summary.ctrl_batch_invalid_turns += 1;
            }
            if treat_batch_valid {
                self.summary.treat_batch_valid_turns += 1;
            } else {
                self.summary.treat_batch_invalid_turns += 1;
            }

            let diff = classify_mission_diff(&ctrl_mission_orders, &treat_mission_orders);
            let changed = diff.change_kind.is_some();

            if let Some(kind) = diff.change_kind {
                self.summary.changed_turns += 1;
                *self.summary.by_change_kind.entry(kind).or_default() += 1;
                if !diff.same_slot_different_city.is_empty() {
                    self.summary.changed_with_same_slot_different_city += 1;
                }
                if diff.stop_changed {
                    self.summary.changed_with_stop_change += 1;
                }
                if diff.move_changed {
                    self.summary.changed_with_move_change += 1;
                }
                if diff.start_changed {
                    self.summary.changed_with_start_change += 1;
                }
                if diff.route_displaced {
                    self.summary.changed_with_displaced_route += 1;
                }
                if ctrl_batch_valid && treat_batch_valid {
                    self.summary.changed_turns_both_valid += 1;
                }
                if !ctrl_batch_valid {
                    self.summary.changed_turns_ctrl_invalid += 1;
                }
                if !treat_batch_valid {
                    self.summary.changed_turns_treat_invalid += 1;
                }
            } else {
                self.summary.unchanged_mission_order_turns += 1;
            }

            self.turns.push(FortifyShadowTurn {
                turn: prepared.turn,
                seat: item.seat.0,
                faction: item.faction,
                search_label: item.search_label,
                turns_remaining: probe.turns_remaining,
                changed,
                diff,
                live_mission_orders,
                ctrl_mission_orders,
                treat_mission_orders,
                live_vs_ctrl_orders_exact_match,
                live_vs_ctrl_missions_exact_match,
                probe_vs_submitted_missions_exact_match,
                ctrl_vs_treat_non_mission_orders_exact_match,
                live_total_orders: live_orders.len(),
                ctrl_total_orders: ctrl_orders.len(),
                treat_total_orders: treat_orders.len(),
                ctrl_batch_valid,
                treat_batch_valid,
                ctrl_batch_errors,
                treat_batch_errors,
                active_missions: probe.active_missions,
                candidates: probe.candidates,
            });
        }
    }

    pub fn finish(&self, state: &GameState) -> Option<FortifyShadowTelemetry> {
        state
            .setup
            .rule_experiments
            .missions
            .then(|| FortifyShadowTelemetry {
                schema_version: FORTIFY_SHADOW_SCHEMA_VERSION,
                summary: self.summary.clone(),
                turns: self.turns.clone(),
            })
    }
}

fn non_mission_orders(orders: &[Order]) -> Vec<&Order> {
    orders
        .iter()
        .filter(|o| !matches!(o, Order::PursueMission { .. }))
        .collect()
}

fn validate_batch(
    state: &GameState,
    player: PlayerId,
    orders: &[Order],
) -> Vec<BatchValidationError> {
    legatum_core::rules::validate_orders(state, player, orders)
        .into_iter()
        .map(|err| BatchValidationError {
            index: err.index,
            order: orders
                .get(err.index)
                .map_or_else(|| "<out-of-range>".into(), |o| format!("{o:?}")),
            message: err.message,
        })
        .collect()
}

pub fn extract_mission_orders(orders: &[Order], view: &PlayerView) -> Vec<SubmittedMissionOrder> {
    let faction = view.faction_of(view.me);
    orders
        .iter()
        .filter_map(|o| {
            let &Order::PursueMission {
                chapter,
                route,
                city,
            } = o
            else {
                return None;
            };
            let mv = view
                .missions
                .iter()
                .find(|m| m.player == view.me && m.chapter == chapter && m.route == route);
            let was_active = mv.is_some_and(|m| m.status == Status::Active);
            let from_city = mv.and_then(|m| m.city).map(|c| c.0);
            let action = match (was_active, city) {
                (_, None) => MissionActionKind::Stop,
                (true, Some(_)) => MissionActionKind::Move,
                (false, Some(_)) => MissionActionKind::Start,
            };
            let to_city = city.map(|c| c.0);
            let to_city_name = city.and_then(|cid| {
                view.cities
                    .iter()
                    .find(|c| c.id == cid)
                    .map(|c| c.name.clone())
            });
            let fortify_target_upgrades = Slot::new(chapter, route).and_then(|s| {
                s.mission(faction).deeds.iter().find_map(|d| match *d {
                    Deed::Fortify(k) => Some(k),
                    _ => None,
                })
            });
            Some(SubmittedMissionOrder {
                chapter,
                route,
                action,
                from_city,
                to_city,
                to_city_name,
                has_fortify_deed: fortify_target_upgrades.is_some(),
                fortify_target_upgrades,
            })
        })
        .collect()
}

/// Mutually exclusive diff classification for actually submitted mission orders on control vs
/// treatment copies. Order-insensitive for same-turn order lists (e.g. two simultaneous starts
/// whose `(near, far)` cost ordering flipped without changing the submitted `(slot, action, city)`
/// set).
pub fn classify_mission_diff(
    ctrl: &[SubmittedMissionOrder],
    treat: &[SubmittedMissionOrder],
) -> MissionOrderDiff {
    let sort_key =
        |o: &SubmittedMissionOrder| (o.action, o.chapter, o.route, o.to_city, o.from_city);
    let mut ctrl_sorted = ctrl.to_vec();
    let mut treat_sorted = treat.to_vec();
    ctrl_sorted.sort_by_key(sort_key);
    treat_sorted.sort_by_key(sort_key);
    if ctrl_sorted == treat_sorted {
        return MissionOrderDiff::default();
    }

    let key = |o: &SubmittedMissionOrder| (o.chapter, o.route, o.action);
    let mut same_slot_different_city = Vec::new();
    let mut ctrl_only_orders = Vec::new();
    let mut treat_only_orders = Vec::new();

    for c in &ctrl_sorted {
        if let Some(t) = treat_sorted.iter().find(|t| key(t) == key(c)) {
            if c.to_city != t.to_city {
                same_slot_different_city.push(SameSlotCityDiff {
                    chapter: c.chapter,
                    route: c.route,
                    action: c.action,
                    ctrl_city: c.to_city,
                    ctrl_city_name: c.to_city_name.clone(),
                    treat_city: t.to_city,
                    treat_city_name: t.to_city_name.clone(),
                    has_fortify_deed: c.has_fortify_deed,
                    fortify_target_upgrades: c.fortify_target_upgrades,
                });
            }
        } else {
            ctrl_only_orders.push(c.clone());
        }
    }
    for t in &treat_sorted {
        if !ctrl_sorted.iter().any(|c| key(c) == key(t)) {
            treat_only_orders.push(t.clone());
        }
    }

    let by_action = |list: &[SubmittedMissionOrder], action: MissionActionKind| {
        list.iter()
            .filter(|o| o.action == action)
            .cloned()
            .collect::<Vec<_>>()
    };
    let ctrl_stops = by_action(&ctrl_sorted, MissionActionKind::Stop);
    let treat_stops = by_action(&treat_sorted, MissionActionKind::Stop);
    let ctrl_moves = by_action(&ctrl_sorted, MissionActionKind::Move);
    let treat_moves = by_action(&treat_sorted, MissionActionKind::Move);
    let ctrl_starts = by_action(&ctrl_sorted, MissionActionKind::Start);
    let treat_starts = by_action(&treat_sorted, MissionActionKind::Start);

    let stop_changed = ctrl_stops != treat_stops;
    let move_changed = ctrl_moves != treat_moves;
    let start_changed = ctrl_starts != treat_starts;

    let ctrl_start_only = ctrl_only_orders
        .iter()
        .any(|o| o.action == MissionActionKind::Start);
    let treat_start_only = treat_only_orders
        .iter()
        .any(|o| o.action == MissionActionKind::Start);
    let route_displaced = ctrl_start_only && treat_start_only;

    let only_city_changed = ctrl_only_orders.is_empty()
        && treat_only_orders.is_empty()
        && !same_slot_different_city.is_empty();

    let change_kind = if only_city_changed {
        MissionChangeKind::SameSlotDifferentCity
    } else {
        match (stop_changed, move_changed, start_changed) {
            (true, false, false) => MissionChangeKind::StopChange,
            (false, true, false) => MissionChangeKind::MoveChange,
            (false, false, true) => {
                if ctrl_starts.len() != treat_starts.len() {
                    MissionChangeKind::StartCountChange
                } else if route_displaced && same_slot_different_city.is_empty() {
                    MissionChangeKind::DisplacedRoute
                } else {
                    MissionChangeKind::MixedChange
                }
            }
            _ => MissionChangeKind::MixedChange,
        }
    };

    MissionOrderDiff {
        change_kind: Some(change_kind),
        same_slot_different_city,
        ctrl_only_orders,
        treat_only_orders,
        stop_changed,
        move_changed,
        start_changed,
        route_displaced,
    }
}

#[cfg(test)]
#[path = "fortify_shadow_telemetry_tests.rs"]
mod tests;
