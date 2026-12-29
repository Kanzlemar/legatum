//! Diagnostic-only (#3894) Fortify wall-cost shadow observer helpers.
//!
//! Never changes live policy, decisions, RNG, saves, or game hashes. Only runs when explicitly
//! invoked by the simulator's shadow observer on cloned pre-turn planner memory.

use legatum_core::missions::{Deed, DeedProgress, Slot, Status};
use legatum_core::view::{CityView, PlayerView, ProductionOption};
use legatum_core::{BuildingKind as B, Order, ProductionItem as Item, data};
use serde::{Deserialize, Serialize};

/// Shadow Fortify production estimate for a quoted `Deed::Fortify(_)` deed:
/// counts the current visible quote net stored work once, then sums `data::upgrade_walls_cost`
/// for each subsequent missing tier, respecting existing `walls_level` and `walls_upgrades`.
pub fn fortify_shadow_production_total(c: &CityView, o: &ProductionOption, n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    let first = (o.cost - o.production_stored).max(0);
    let next_upgrade_start = if c.walls_level > 0 {
        c.walls_upgrades.saturating_add(1)
    } else {
        0
    };
    let subsequent: i32 = (0..(n - 1))
        .map(|step| {
            let tier = next_upgrade_start.saturating_add(u8::try_from(step).unwrap_or(u8::MAX));
            data::upgrade_walls_cost(tier)
        })
        .sum();
    first + subsequent
}

/// Same as [`fortify_shadow_production_total`], also returning each subsequent tier's core
/// `data::upgrade_walls_cost` term for transparent telemetry.
pub fn fortify_shadow_production_parts(
    c: &CityView,
    o: &ProductionOption,
    n: i32,
) -> (i32, Vec<i32>) {
    if n <= 0 {
        return (0, Vec::new());
    }
    let first = (o.cost - o.production_stored).max(0);
    let next_upgrade_start = if c.walls_level > 0 {
        c.walls_upgrades.saturating_add(1)
    } else {
        0
    };
    let subsequent: Vec<i32> = (0..(n - 1))
        .map(|step| {
            let tier = next_upgrade_start.saturating_add(u8::try_from(step).unwrap_or(u8::MAX));
            data::upgrade_walls_cost(tier)
        })
        .collect();
    let total = first + subsequent.iter().sum::<i32>();
    (total, subsequent)
}

/// Whether this player's affordable view has any active, available, or lost mission with an
/// unfinished `Deed::Fortify(_)` on a quoted own city where the shadow production estimate differs
/// from the baseline `(o.cost - o.production_stored).max(0) * n` estimate.
///
/// Covers all three `mission_cost` call sites in `Planner::choose_missions`:
/// 1. active mission at its host city (`&m.deeds`),
/// 2. active mission candidate move hosts (`h.blocker.is_none()`),
/// 3. available/lost mission candidate hosts (`!host.deeds.is_empty()`).
pub fn has_fortify_cost_delta(view: &PlayerView) -> bool {
    if !view.rule_experiments.missions || view.missions.is_empty() {
        return false;
    }
    let affordable = crate::supply::affordable(view);
    let v = affordable.as_ref();
    let faction = v.faction_of(v.me);

    let city_has_delta = |city_id, deeds: &[Deed], progress: &[DeedProgress]| -> bool {
        let Some(c) = v.cities.iter().find(|c| c.id == city_id && c.owner == v.me) else {
            return false;
        };
        let Some(detail) = c.detail.as_ref() else {
            return false;
        };
        for (&d, p) in deeds.iter().zip(progress) {
            if p.done || !matches!(d, Deed::Fortify(_)) {
                continue;
            }
            let n = (p.need - p.have).max(0);
            let item = Item::Building {
                building: if c.walls_level > 0 {
                    B::UpgradeWalls
                } else {
                    B::Walls
                },
            };
            if let Some(o) = detail.options.iter().find(|o| o.item == item) {
                let baseline = (o.cost - o.production_stored).max(0) * n;
                let shadow = fortify_shadow_production_total(c, o, n);
                if baseline != shadow {
                    return true;
                }
            }
        }
        false
    };

    for m in v.missions.iter().filter(|m| {
        m.player == v.me && matches!(m.status, Status::Available | Status::Lost | Status::Active)
    }) {
        let s = Slot {
            chapter: m.chapter,
            route: m.route,
        };
        let deeds = s.mission(faction).deeds;
        if !deeds.iter().any(|d| matches!(d, Deed::Fortify(_))) {
            continue;
        }
        if m.status == Status::Active {
            if let Some(cid) = m.city
                && city_has_delta(cid, deeds, &m.deeds)
            {
                return true;
            }
            for h in m.cities.iter().filter(|h| h.blocker.is_none()) {
                if city_has_delta(h.city, deeds, &h.deeds) {
                    return true;
                }
            }
        } else {
            for h in m.cities.iter().filter(|h| !h.deeds.is_empty()) {
                if city_has_delta(h.city, deeds, &h.deeds) {
                    return true;
                }
            }
        }
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FortifyDeedBreakdown {
    pub target_upgrades: u8,
    pub done: bool,
    pub have: i32,
    pub need: i32,
    pub missing_steps: i32,
    pub walls_level: u8,
    pub walls_upgrades: u8,
    pub required_item: String,
    pub quoted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_cost: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_stored: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_net: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote_turns: Option<i32>,
    pub ctrl_fortify_production: i32,
    pub treat_fortify_production: i32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub treat_subsequent_tier_costs: Vec<i32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionCostBreakdown {
    pub city_production_rate: i32,
    pub displaced_turns: i32,
    pub risk: i32,
    pub work: i32,
    pub wait: i32,
    pub total_production: i32,
    pub total_cost: Option<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fortify_deeds: Vec<FortifyDeedBreakdown>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateRole {
    Active,
    ActiveMove,
    Offer,
    WishBlocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RivalChoiceRef {
    pub chapter: u8,
    pub route: u8,
    pub city: u32,
    pub city_name: String,
    pub cost: i32,
    pub value: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleActiveEval {
    pub chapter: u8,
    pub route: u8,
    pub city: Option<u32>,
    pub city_name: Option<String>,
    pub since: Option<u32>,
    pub age: i32,
    pub late: i32,
    pub old: bool,
    pub stalled: bool,
    pub hoard_spent: bool,
    pub deeds: Vec<DeedProgress>,
    pub left_cost: Option<i32>,
    pub value: i32,
    pub rival_value: i32,
    pub best_rival: Option<RivalChoiceRef>,
    pub drop: bool,
    pub move_city: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SingleCandidateEval {
    pub chapter: u8,
    pub route: u8,
    pub role: CandidateRole,
    pub city: u32,
    pub city_name: String,
    pub walls_level: u8,
    pub walls_upgrades: u8,
    pub breakdown: MissionCostBreakdown,
    pub value: i32,
    pub chosen: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SinglePassMissionTrace {
    pub turns_remaining: i32,
    pub orders: Vec<Order>,
    pub active_missions: Vec<SingleActiveEval>,
    pub candidates: Vec<SingleCandidateEval>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveMissionEval {
    pub chapter: u8,
    pub route: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub city_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<u32>,
    pub age: i32,
    pub late: i32,
    pub old: bool,
    pub stalled: bool,
    pub hoard_spent: bool,
    pub deeds: Vec<DeedProgress>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_left_cost: Option<i32>,
    pub ctrl_value: i32,
    pub ctrl_rival_value: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_best_rival: Option<RivalChoiceRef>,
    pub ctrl_drop: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_move_city: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_left_cost: Option<i32>,
    pub treat_value: i32,
    pub treat_rival_value: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_best_rival: Option<RivalChoiceRef>,
    pub treat_drop: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_move_city: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionCandidateEval {
    pub chapter: u8,
    pub route: u8,
    pub role: CandidateRole,
    pub city: u32,
    pub city_name: String,
    pub city_production_rate: i32,
    pub displaced_turns: i32,
    pub risk: i32,
    pub walls_level: u8,
    pub walls_upgrades: u8,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fortify_deeds: Vec<FortifyDeedBreakdown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_total_production: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_total_production: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_wait: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_wait: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl_cost: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub treat_cost: Option<i32>,
    pub ctrl_value: i32,
    pub treat_value: i32,
    pub chosen_in_ctrl: bool,
    pub chosen_in_treat: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FortifyMissionProbe {
    pub turns_remaining: i32,
    pub ctrl_planned_orders: Vec<Order>,
    pub treat_planned_orders: Vec<Order>,
    pub active_missions: Vec<ActiveMissionEval>,
    pub candidates: Vec<MissionCandidateEval>,
}

impl FortifyMissionProbe {
    pub(crate) fn merge(ctrl: SinglePassMissionTrace, treat: SinglePassMissionTrace) -> Self {
        let mut active_missions = Vec::with_capacity(ctrl.active_missions.len());
        for c in &ctrl.active_missions {
            let t = treat
                .active_missions
                .iter()
                .find(|t| t.chapter == c.chapter && t.route == c.route);
            active_missions.push(ActiveMissionEval {
                chapter: c.chapter,
                route: c.route,
                city: c.city,
                city_name: c.city_name.clone(),
                since: c.since,
                age: c.age,
                late: c.late,
                old: c.old,
                stalled: c.stalled,
                hoard_spent: c.hoard_spent,
                deeds: c.deeds.clone(),
                ctrl_left_cost: c.left_cost,
                ctrl_value: c.value,
                ctrl_rival_value: c.rival_value,
                ctrl_best_rival: c.best_rival.clone(),
                ctrl_drop: c.drop,
                ctrl_move_city: c.move_city,
                treat_left_cost: t.and_then(|x| x.left_cost),
                treat_value: t.map_or(0, |x| x.value),
                treat_rival_value: t.map_or(0, |x| x.rival_value),
                treat_best_rival: t.and_then(|x| x.best_rival.clone()),
                treat_drop: t.is_some_and(|x| x.drop),
                treat_move_city: t.and_then(|x| x.move_city),
            });
        }

        let mut candidates = Vec::with_capacity(ctrl.candidates.len());
        for c in &ctrl.candidates {
            let t = treat.candidates.iter().find(|t| {
                t.chapter == c.chapter && t.route == c.route && t.role == c.role && t.city == c.city
            });
            candidates.push(MissionCandidateEval {
                chapter: c.chapter,
                route: c.route,
                role: c.role,
                city: c.city,
                city_name: c.city_name.clone(),
                city_production_rate: c.breakdown.city_production_rate,
                displaced_turns: c.breakdown.displaced_turns,
                risk: c.breakdown.risk,
                walls_level: c.walls_level,
                walls_upgrades: c.walls_upgrades,
                fortify_deeds: c.breakdown.fortify_deeds.clone(),
                ctrl_total_production: Some(c.breakdown.total_production),
                treat_total_production: t.map(|x| x.breakdown.total_production),
                ctrl_wait: Some(c.breakdown.wait),
                treat_wait: t.map(|x| x.breakdown.wait),
                work: Some(c.breakdown.work),
                ctrl_cost: c.breakdown.total_cost,
                treat_cost: t.and_then(|x| x.breakdown.total_cost),
                ctrl_value: c.value,
                treat_value: t.map_or(0, |x| x.value),
                chosen_in_ctrl: c.chosen,
                chosen_in_treat: t.is_some_and(|x| x.chosen),
            });
        }
        for t in &treat.candidates {
            if !ctrl.candidates.iter().any(|c| {
                c.chapter == t.chapter && c.route == t.route && c.role == t.role && c.city == t.city
            }) {
                candidates.push(MissionCandidateEval {
                    chapter: t.chapter,
                    route: t.route,
                    role: t.role,
                    city: t.city,
                    city_name: t.city_name.clone(),
                    city_production_rate: t.breakdown.city_production_rate,
                    displaced_turns: t.breakdown.displaced_turns,
                    risk: t.breakdown.risk,
                    walls_level: t.walls_level,
                    walls_upgrades: t.walls_upgrades,
                    fortify_deeds: t.breakdown.fortify_deeds.clone(),
                    ctrl_total_production: None,
                    treat_total_production: Some(t.breakdown.total_production),
                    ctrl_wait: None,
                    treat_wait: Some(t.breakdown.wait),
                    work: Some(t.breakdown.work),
                    ctrl_cost: None,
                    treat_cost: t.breakdown.total_cost,
                    ctrl_value: 0,
                    treat_value: t.value,
                    chosen_in_ctrl: false,
                    chosen_in_treat: t.chosen,
                });
            }
        }

        Self {
            turns_remaining: ctrl.turns_remaining,
            ctrl_planned_orders: ctrl.orders,
            treat_planned_orders: treat.orders,
            active_missions,
            candidates,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture::{ME, ViewBuilder, off};
    use legatum_core::missions::{DeedProgress, MissionCity, MissionView};
    use legatum_core::view::ProductionOption;
    use legatum_core::{AiDifficulty, CityId, Faction};

    fn quote(item: Item, cost: i32, stored: i32, turns: i32) -> ProductionOption {
        ProductionOption {
            item,
            cost,
            fertilizer_food: None,
            fertilizer_farms: Vec::new(),
            plant_machines_after: None,
            production_stored: stored,
            production_banked: 0,
            buy_cost: None,
            buy_blocker: None,
            buy_block: None,
            buy_quote: None,
            yields: legatum_core::economy::CityYields {
                total: legatum_core::Yields::new(5, 20, 2, 2),
                sources: Vec::new(),
                worked: Vec::new(),
                focus: legatum_core::CityFocus::Balanced,
                focus_reason: "test".into(),
            },
            turns,
            supply_need: None,
            supply_needs: Vec::new(),
            resource_blocker: None,
            no_room: false,
            upkeep: None,
            improvement: None,
            wonder: None,
            consumes_population: false,
        }
    }

    fn deed_progress(have: i32, need: i32) -> DeedProgress {
        DeedProgress {
            have,
            need,
            done: have >= need,
            now: None,
            saved: None,
            total: None,
        }
    }

    fn dummy_city(walls_level: u8, walls_upgrades: u8) -> CityView {
        let mut v = ViewBuilder::new(12, 8)
            .faction(Faction::Athens)
            .city(1, ME, off(3, 3), 3)
            .build();
        let mut c = v.cities.pop().unwrap();
        c.walls_level = walls_level;
        c.walls_upgrades = walls_upgrades;
        c
    }

    #[test]
    fn shadow_fortify_production_respects_walls_level_upgrades_and_stored_once() {
        // No walls, Fortify(3) -> 4 steps: Walls(100) + upgrades 0,1,2 (240+320+400 = 960) = 1060.
        let c0 = dummy_city(0, 0);
        let o_walls = quote(Item::Building { building: B::Walls }, 100, 0, 5);
        let (total, parts) = fortify_shadow_production_parts(&c0, &o_walls, 4);
        assert_eq!(parts, vec![240, 320, 400]);
        assert_eq!(total, 1060);
        assert_eq!(fortify_shadow_production_total(&c0, &o_walls, 4), 1060);

        // Stored work on Walls counts ONCE, not 4 times.
        let o_walls_stored = quote(Item::Building { building: B::Walls }, 100, 40, 3);
        let (total, parts) = fortify_shadow_production_parts(&c0, &o_walls_stored, 4);
        assert_eq!(parts, vec![240, 320, 400]);
        assert_eq!(total, 60 + 240 + 320 + 400);

        // Existing Walls (level 1, 0 upgrades), Fortify(3) -> 3 steps: quote(240) - stored + 320 + 400.
        let c1 = dummy_city(1, 0);
        let o_up0 = quote(
            Item::Building {
                building: B::UpgradeWalls,
            },
            240,
            50,
            8,
        );
        let (total, parts) = fortify_shadow_production_parts(&c1, &o_up0, 3);
        assert_eq!(parts, vec![320, 400]);
        assert_eq!(total, 190 + 320 + 400);

        // Existing Walls (level 2, 1 upgrade), Fortify(3) -> 2 steps: quote(320) - stored + 400.
        let c2 = dummy_city(2, 1);
        let o_up1 = quote(
            Item::Building {
                building: B::UpgradeWalls,
            },
            320,
            120,
            8,
        );
        let (total, parts) = fortify_shadow_production_parts(&c2, &o_up1, 2);
        assert_eq!(parts, vec![400]);
        assert_eq!(total, 200 + 400);

        // Thessalonica at 3/4 Fortify (level 1, 2 upgrades), Fortify(3) -> 1 step: quote(400) net stored.
        let c3 = dummy_city(1, 2);
        let o_up2 = quote(
            Item::Building {
                building: B::UpgradeWalls,
            },
            400,
            30,
            12,
        );
        let (total, parts) = fortify_shadow_production_parts(&c3, &o_up2, 1);
        assert!(parts.is_empty());
        assert_eq!(total, 370);

        // n <= 0 yields 0.
        assert_eq!(
            fortify_shadow_production_parts(&c0, &o_walls, 0),
            (0, vec![])
        );
    }

    #[test]
    fn unquoted_fortify_path_is_skipped_by_delta_detector() {
        let mut v = ViewBuilder::new(12, 8)
            .faction(Faction::Athens)
            .city(1, ME, off(3, 3), 5)
            .build();
        v.rule_experiments.missions = true;
        // Find Athens Fortify(3) slot.
        let fortify_slot = Slot::all()
            .find(|s| s.mission(Faction::Athens).deeds.contains(&Deed::Fortify(3)))
            .expect("Athens Fortify(3) slot");
        // Ensure Walls is NOT in city 1's options (unquoted).
        v.cities[0]
            .detail
            .as_mut()
            .unwrap()
            .options
            .retain(|o| o.item != Item::Building { building: B::Walls });
        let deeds: Vec<DeedProgress> = fortify_slot
            .mission(Faction::Athens)
            .deeds
            .iter()
            .map(|d| match d {
                Deed::Fortify(k) => deed_progress(0, 1 + i32::from(*k)),
                _ => deed_progress(1, 1),
            })
            .collect();
        v.missions.push(MissionView {
            player: ME,
            chapter: fortify_slot.chapter,
            route: fortify_slot.route,
            status: Status::Available,
            blocker: None,
            city: None,
            city_name: None,
            since: None,
            prize_given: false,
            next: None,
            deeds: Vec::new(),
            stand_in: None,
            cities: vec![MissionCity {
                city: CityId(1),
                blocker: None,
                deeds,
                next: None,
            }],
        });

        assert!(
            !has_fortify_cost_delta(&v),
            "unquoted Fortify must not trigger a delta"
        );

        let brain =
            crate::ScriptedBrain::with_difficulty(Faction::Athens, 7, ME, AiDifficulty::Hard);
        assert!(brain.probe_fortify_missions_impl(&v).is_none());

        // Adding a visible Walls quote immediately triggers the delta.
        v.cities[0].detail.as_mut().unwrap().options.push(quote(
            Item::Building { building: B::Walls },
            100,
            0,
            5,
        ));
        assert!(has_fortify_cost_delta(&v));
        let probe = brain
            .probe_fortify_missions_impl(&v)
            .expect("quoted Fortify(3) should produce probe");
        let cand = probe
            .candidates
            .iter()
            .find(|c| {
                c.chapter == fortify_slot.chapter && c.route == fortify_slot.route && c.city == 1
            })
            .expect("candidate recorded");
        assert_eq!(cand.fortify_deeds.len(), 1);
        assert!(cand.fortify_deeds[0].quoted);
        assert_eq!(cand.fortify_deeds[0].ctrl_fortify_production, 400);
        assert_eq!(cand.fortify_deeds[0].treat_fortify_production, 1060);
        assert_eq!(
            cand.fortify_deeds[0].treat_subsequent_tier_costs,
            vec![240, 320, 400]
        );
    }
}
