//! Read-only Machines & Steel allocation diagnostic (#3894).
//!
//! Strictly observational: reads preturn `GameState`, each observed living Hard seat's
//! own `PlayerView` (`ViewDetail::Decisions`, via an observer-local `ViewCache` when Oil
//! is known), submitted `Order`s, core `validate_orders`, and post-step `Event`s.
//! Never mutates `GameState`, orders, RNG, saves, hashes, or AI memory.

use legatum_core::economy::{self, BuyBlock};
use legatum_core::events::Event;
use legatum_core::industry::{self, ManufacturedGood, SupplyBottleneck};
use legatum_core::resources::{self, Resource, SupplyUser};
use legatum_core::state::{City, GameState};
use legatum_core::types::{
    BuildingKind, CityId, Faction, ImprovementKind, PlayerId, ProductionItem, TechId, UnitId,
    UnitKind,
};
use legatum_core::view::{PlayerView, ViewDetail};
use legatum_core::{
    AiDifficulty, Order, RULES_VERSION, ViewCache, data, player_view_cached, public_view,
    validate_orders,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const SCHEMA_VERSION: u32 = 1;

/// Top-level per-game read-only Machines & Steel allocation payload.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachinesSteelTelemetry {
    pub schema_version: u32,
    pub rules_version: u32,
    pub industry: bool,
    pub missions: bool,
    pub deals: bool,
    pub players: u8,
    pub seats: BTreeMap<u8, SeatMachinesSteel>,
}

/// How a seat first acquired a Machines-using unit/aircraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineAcquisitionSource {
    Trained,
    Bought,
    UpgradedFromSteel,
    UpgradedFromOther,
    PreExistingOrOther,
}

/// Mutually exclusive seat-turn classification of Machines readiness and Steel/Siege blockage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartitionBucket {
    NoWorkingFactory,
    HasWorkingFactoryNoOilKnown,
    HasWorkingFactoryOilKnownZeroAvailable,
    HasWorkingFactoryAndOilNoUnlockedMachine,
    HasWorkingFactoryOilUnlockedDirectOptionLegal,
    HasWorkingFactoryOilUnlockedFactoryOrOilSaturated,
    OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeActionable,
    OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeNoLegalAffordableOption,
    OneSteelShortWithOilFactoryUnlockedNoRemovableSiege,
    SteelShortByTwoOrMore,
    OtherNonSteelBlocker,
}

/// Per-seat read-only diagnostic summary (living Hard seats only).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatMachinesSteel {
    pub seat: u8,
    pub faction: Faction,
    pub missions_ignored: bool,
    pub living_turns_observed: u32,
    /// Living turns from the first turn the seat knew Industrialization or Combustion,
    /// held a Factory, had an unlocked Machine type, or had active/reserved Machines.
    pub industrial_window_turns: u32,
    pub timing: TimingMilestones,
    pub oil_availability: OilAvailabilitySummary,
    pub steel_and_machines: SteelMachinesAccounting,
    pub competing_context: CompetingContextSummary,
    pub options_and_blockers: OptionsAndBlockersSummary,
    pub siege_shortage_partition: SiegeShortagePartition,
    pub orders_and_completions: OrdersAndCompletionsSummary,
    pub milestone_snapshots: MilestoneSnapshots,
    /// Self-checked accounting invariants (every counter must equal 0).
    pub invariants: AccountingInvariants,
}

/// First-event timing milestones (1-based turn numbers; `None` if never reached).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimingMilestones {
    pub first_industrialization_preturn_turn: Option<u32>,
    pub first_combustion_preturn_turn: Option<u32>,
    pub first_oil_available_preturn_turn: Option<u32>,
    pub first_factory_built_preturn_turn: Option<u32>,
    pub first_working_factory_preturn_turn: Option<u32>,
    pub first_working_factory_and_oil_preturn_turn: Option<u32>,
    pub first_unlocked_machine_type_preturn_turn: Option<u32>,
    pub first_machines_train_legal_preturn_turn: Option<u32>,
    pub first_machines_buy_legal_preturn_turn: Option<u32>,
    pub first_machines_upgrade_legal_preturn_turn: Option<u32>,
    pub first_one_steel_short_removable_siege_actionable_turn: Option<u32>,
    pub first_machines_reserved_preturn_turn: Option<u32>,
    pub first_machines_used_preturn_turn: Option<u32>,
    pub first_machines_covered_preturn_turn: Option<u32>,
    pub first_factory_completed_or_bought_turn: Option<u32>,
    pub first_machines_order_turn: Option<u32>,
    pub first_machines_train_order_turn: Option<u32>,
    pub first_machines_buy_order_turn: Option<u32>,
    pub first_machines_upgrade_order_turn: Option<u32>,
    pub first_remove_siege_order_turn: Option<u32>,
    pub first_machines_acquired_event_turn: Option<u32>,
    pub first_machines_acquired_source: Option<MachineAcquisitionSource>,
}

/// Partition of all living turns by Oil availability vs hidden/unavailable regimes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OilAvailabilitySummary {
    /// Mutually exclusive partition summing to `living_turns_observed`:
    pub turns_oil_hidden_no_owned_deposit: u32,
    pub turns_oil_hidden_with_owned_deposit: u32,
    pub turns_oil_known_available: u32,
    pub turns_oil_known_unavailable_no_deposit_no_import: u32,
    pub turns_oil_known_unavailable_undelivered_import: u32,
    pub turns_oil_known_unavailable_levied: u32,
    pub turns_oil_known_unavailable_deposits_blocked_or_outpost: u32,
    pub turns_oil_known_unavailable_all_leased_out: u32,

    /// Post-Combustion (`oil_known`) detail counters:
    pub oil_known_turns: u32,
    pub turns_oil_viewer_vs_truth_mismatch: u32,
    pub turns_with_undelivered_oil_import: u32,
    pub turns_with_unmined_owned_oil: u32,
    pub turns_with_pillaged_owned_oil: u32,
    pub turns_with_blocked_owned_oil: u32,
    pub turns_with_oil_lease_in: u32,
    pub turns_with_oil_lease_out: u32,
    pub sum_oil_available_on_known_turns: i64,
    pub sum_oil_domestic_on_known_turns: i64,
    pub sum_oil_net_import_on_known_turns: i64,
    pub max_oil_available: i32,
    pub max_hidden_owned_oil_deposits: u32,
}

/// Exact integer sums of preturn Steel, Factory, Oil, and Machines accounting over a turn subset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SupplySums {
    pub turns: u32,
    pub sum_forge_working: i64,
    pub sum_forge_steel_diverted: i64,
    pub sum_forge_nonworking: i64,
    pub sum_factory_built: i64,
    pub sum_factory_working: i64,
    pub sum_steel_supply: i64,
    /// Active direct Steel: split strictly into direct Steel units + active Siege slots.
    pub sum_steel_direct_used: i64,
    pub sum_steel_direct_units: i64,
    pub sum_steel_direct_siege: i64,
    /// Units carrying BOTH a direct Steel body need and Siege (informational overlap).
    pub sum_steel_direct_siege_on_steel_unit: i64,
    pub sum_steel_direct_siege_removable: i64,
    pub sum_steel_direct_siege_nonremovable: i64,
    /// Steel reservations held by active city production (`c.producing`), separate from active use.
    pub sum_steel_reserved: i64,
    /// Working Factory cities currently building Haber-Bosch Plant (diverting Forge Steel).
    pub sum_steel_diverting_plant_builds: i64,
    /// Active Machines in use (land + air), separate from reservations.
    pub sum_machines_used: i64,
    pub sum_machines_used_land: i64,
    pub sum_machines_used_air: i64,
    /// Machines reservations held by active city production (land + air).
    pub sum_machines_reserved: i64,
    pub sum_machines_reserved_land: i64,
    pub sum_machines_reserved_air: i64,
    /// Aggregate capacity quantities (explicitly distinct from core-validated actionable options).
    pub sum_steel_committed: i64,
    pub sum_steel_spare: i64,
    pub sum_steel_avail_for_machines_new: i64,
    pub sum_oil_available: i64,
    pub sum_machines_new_cap: i64,
    pub sum_machines_spare_for_new: i64,
    pub sum_machines_supply_effective: i64,
    /// Idle (unsupplied) active users.
    pub sum_steel_idle_unit: i64,
    pub sum_steel_idle_siege: i64,
    pub sum_machines_idle: i64,
    pub sum_machines_idle_bn_factory: i64,
    pub sum_machines_idle_bn_steel: i64,
    pub sum_machines_idle_bn_oil: i64,
    pub sum_machines_idle_bn_other: i64,
}

impl SupplySums {
    fn add_turn(&mut self, s: &TurnSupply) {
        self.turns += 1;
        self.sum_forge_working += i64::from(s.forge_working);
        self.sum_forge_steel_diverted += i64::from(s.forge_steel_diverted);
        self.sum_forge_nonworking += i64::from(s.forge_nonworking);
        self.sum_factory_built += i64::from(s.factory_built);
        self.sum_factory_working += i64::from(s.factory_working);
        self.sum_steel_supply += i64::from(s.steel_supply);
        self.sum_steel_direct_used += i64::from(s.steel_direct_used);
        self.sum_steel_direct_units += i64::from(s.steel_direct_units);
        self.sum_steel_direct_siege += i64::from(s.steel_direct_siege);
        self.sum_steel_direct_siege_on_steel_unit += i64::from(s.steel_direct_siege_on_steel_unit);
        self.sum_steel_direct_siege_removable += i64::from(s.steel_direct_siege_removable);
        self.sum_steel_direct_siege_nonremovable += i64::from(s.steel_direct_siege_nonremovable);
        self.sum_steel_reserved += i64::from(s.steel_reserved);
        self.sum_steel_diverting_plant_builds += i64::from(s.steel_diverting_plant_builds);
        self.sum_machines_used += i64::from(s.machines_used);
        self.sum_machines_used_land += i64::from(s.machines_used_land);
        self.sum_machines_used_air += i64::from(s.machines_used_air);
        self.sum_machines_reserved += i64::from(s.machines_reserved);
        self.sum_machines_reserved_land += i64::from(s.machines_reserved_land);
        self.sum_machines_reserved_air += i64::from(s.machines_reserved_air);
        self.sum_steel_committed += i64::from(s.steel_committed);
        self.sum_steel_spare += i64::from(s.steel_spare);
        self.sum_steel_avail_for_machines_new += i64::from(s.steel_avail_for_machines_new);
        self.sum_oil_available += i64::from(s.oil_available_viewer);
        self.sum_machines_new_cap += i64::from(s.machines_new_cap);
        self.sum_machines_spare_for_new += i64::from(s.machines_spare_for_new);
        self.sum_machines_supply_effective += i64::from(s.machines_supply_effective);
        self.sum_steel_idle_unit += i64::from(s.steel_idle_unit);
        self.sum_steel_idle_siege += i64::from(s.steel_idle_siege);
        self.sum_machines_idle += i64::from(s.machines_idle);
        self.sum_machines_idle_bn_factory += i64::from(s.machines_idle_bn_factory);
        self.sum_machines_idle_bn_steel += i64::from(s.machines_idle_bn_steel);
        self.sum_machines_idle_bn_oil += i64::from(s.machines_idle_bn_oil);
        self.sum_machines_idle_bn_other += i64::from(s.machines_idle_bn_other);
    }
}

/// Steel & Machines capacity/use/reservation accounting across key turn subsets.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteelMachinesAccounting {
    pub industrial_window: SupplySums,
    pub with_working_factory: SupplySums,
    pub with_working_factory_oil_and_unlocked_machine: SupplySums,
    pub max_factory_working: i32,
    pub max_steel_supply: i32,
    pub max_steel_direct_siege: i32,
    pub max_machines_used: i32,
    pub max_machines_used_land: i32,
    pub max_machines_used_air: i32,
    pub max_machines_reserved: i32,
    pub turns_with_any_machines_used: u32,
    pub turns_with_any_machines_reserved: u32,
    pub turns_with_any_siege_active: u32,
    pub turns_with_any_removable_siege: u32,
    /// Mutually exclusive split of `with_working_factory.turns` by sign of `steel_spare`:
    pub turns_with_steel_spare_positive_and_working_factory: u32,
    pub turns_with_steel_spare_zero_and_working_factory: u32,
    pub turns_with_steel_spare_negative_and_working_factory: u32,
}

/// Mutually exclusive 15-bucket histogram of active city builds (`c.producing`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActiveBuildCounts {
    pub city_turns: u32,
    pub factory: u32,
    pub forge: u32,
    pub munitions_works: u32,
    pub haber_bosch_plant: u32,
    pub oil_well_improvement: u32,
    pub other_strategic_improvement: u32,
    pub machines_land_unit: u32,
    pub machines_air_unit: u32,
    pub steel_direct_unit: u32,
    pub munitions_unit: u32,
    pub other_military_unit: u32,
    pub civilian_or_scout: u32,
    pub other_building_or_wonder_or_imp: u32,
    pub project: u32,
    pub idle: u32,
}

impl ActiveBuildCounts {
    fn record(&mut self, state: &GameState, item: Option<ProductionItem>) {
        self.city_turns += 1;
        match item {
            None => self.idle += 1,
            Some(ProductionItem::Building {
                building: BuildingKind::Factory,
            }) => self.factory += 1,
            Some(ProductionItem::Building {
                building: BuildingKind::Forge,
            }) => self.forge += 1,
            Some(ProductionItem::Building {
                building: BuildingKind::MunitionsWorks,
            }) => self.munitions_works += 1,
            Some(ProductionItem::Building {
                building: BuildingKind::HaberBoschPlant,
            }) => self.haber_bosch_plant += 1,
            Some(ProductionItem::Improvement {
                improvement: ImprovementKind::OilWell,
                ..
            }) => self.oil_well_improvement += 1,
            Some(ProductionItem::Improvement { tile, .. }) => {
                let is_other_strategic =
                    state
                        .map
                        .get(tile)
                        .and_then(|t| t.resource)
                        .is_some_and(|r| {
                            matches!(
                                r,
                                Resource::Iron
                                    | Resource::Coal
                                    | Resource::Niter
                                    | Resource::Silicon
                            )
                        });
                if is_other_strategic {
                    self.other_strategic_improvement += 1;
                } else {
                    self.other_building_or_wonder_or_imp += 1;
                }
            }
            Some(ProductionItem::Unit { unit }) if industry::unit_machines_need(unit) => {
                if data::is_aircraft(unit) {
                    self.machines_air_unit += 1;
                } else {
                    self.machines_land_unit += 1;
                }
            }
            Some(ProductionItem::Unit { unit }) if industry::unit_steel_need(unit) => {
                self.steel_direct_unit += 1;
            }
            Some(ProductionItem::Unit { unit }) if industry::unit_munitions_need(unit) => {
                self.munitions_unit += 1;
            }
            Some(ProductionItem::Unit {
                unit: UnitKind::Settler | UnitKind::Scout,
            }) => self.civilian_or_scout += 1,
            Some(ProductionItem::Unit { unit }) if data::unit_stats(unit).military => {
                self.other_military_unit += 1;
            }
            Some(ProductionItem::Unit { .. }) => self.civilian_or_scout += 1,
            Some(ProductionItem::Building { .. } | ProductionItem::Wonder { .. }) => {
                self.other_building_or_wonder_or_imp += 1;
            }
            Some(ProductionItem::Project { .. }) => self.project += 1,
        }
    }

    pub fn bucket_sum(&self) -> u32 {
        self.factory
            + self.forge
            + self.munitions_works
            + self.haber_bosch_plant
            + self.oil_well_improvement
            + self.other_strategic_improvement
            + self.machines_land_unit
            + self.machines_air_unit
            + self.steel_direct_unit
            + self.munitions_unit
            + self.other_military_unit
            + self.civilian_or_scout
            + self.other_building_or_wonder_or_imp
            + self.project
            + self.idle
    }
}

/// Competing shortages, active builds, and correlational flags (non-causal) during industrial window.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompetingContextSummary {
    pub turns_iron_idle: u32,
    pub turns_forge_idle_on_iron: u32,
    pub turns_niter_idle: u32,
    pub turns_coal_idle: u32,
    pub turns_oil_idle: u32,
    pub turns_silicon_idle: u32,
    pub turns_steel_idle: u32,
    pub turns_munitions_idle: u32,
    pub turns_machines_idle: u32,
    pub turns_any_competing_non_machines_shortage: u32,
    pub turns_munitions_spare_nonpositive: u32,
    pub all_cities_industrial_window: ActiveBuildCounts,
    pub working_factory_cities: ActiveBuildCounts,
    pub working_factory_cities_on_actionable_siege_turns: ActiveBuildCounts,
    /// Observational correlational flags (explicitly non-causal) on `industrial_window_turns`:
    pub turns_at_war: u32,
    pub turns_with_active_mission: u32,
    pub turns_with_tomb_work: u32,
    pub turns_below_cheapest_unlocked_machine_buy_gold: u32,
    pub turns_with_cavalry_when_early_tank_unlocked: u32,
    pub turns_with_infantry_when_mech_inf_unlocked: u32,
}

/// Core-validated eligible training/buy/upgrade options vs resource & non-resource blockers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionsAndBlockersSummary {
    pub turns_with_unlocked_machine_type: u32,
    /// Seat-turns with >=1 net-new `SetProduction(Machine)` passing `validate_orders`.
    pub turns_train_net_new_legal_now: u32,
    pub turns_train_net_new_legal_with_spare_machines: u32,
    pub turns_train_net_new_legal_via_local_steel_replace_only: u32,
    /// Seat-turns with >=1 `BuyItem(Machine)` passing `validate_orders`.
    pub turns_buy_legal_now: u32,
    /// Seat-turns with >=1 non-Machine -> Machine `UpgradeUnit` passing `validate_orders`.
    pub turns_upgrade_to_machines_legal_now: u32,
    pub turns_any_direct_machines_action_legal_now: u32,
    /// Seat-turns where aggregate `machines_spare_for_new >= 1`, YET zero net-new train or buy
    /// options pass `validate_orders` (prevents equating aggregate capacity with actionable options).
    pub turns_aggregate_machines_spare_pos_but_no_net_new_train_or_buy: u32,
    pub turns_already_building_machines: u32,

    /// Working-Factory city-turns on turns where >=1 Machine type is unlocked:
    pub working_factory_city_turns_with_unlocked_machine: u32,

    /// Mutually exclusive best-train status per working-Factory city-turn
    /// (sums to `working_factory_city_turns_with_unlocked_machine`):
    pub wf_train_already_building_machine: u32,
    pub wf_train_net_new_legal_now: u32,
    pub wf_train_blocked_oil_not_known: u32,
    pub wf_train_blocked_factory_cap: u32,
    pub wf_train_blocked_steel_short_by_1: u32,
    pub wf_train_blocked_steel_short_by_2_plus: u32,
    pub wf_train_blocked_oil_short_zero: u32,
    pub wf_train_blocked_oil_short_saturated: u32,
    pub wf_train_blocked_silicon_only: u32,
    pub wf_train_blocked_city_or_pop_other: u32,

    /// Orthogonal (non-exclusive) resource-shortage flags on blocked working-Factory train city-turns:
    pub wf_train_blocked_orth_oil_zero: u32,
    pub wf_train_blocked_orth_oil_saturated: u32,
    pub wf_train_blocked_orth_factory_cap: u32,
    pub wf_train_blocked_orth_steel_short_by_1: u32,
    pub wf_train_blocked_orth_steel_short_by_2_plus: u32,
    pub wf_train_blocked_orth_silicon_short: u32,

    /// Mutually exclusive best-buy status per working-Factory city-turn
    /// (sums to `working_factory_city_turns_with_unlocked_machine`):
    pub wf_buy_legal_now: u32,
    pub wf_buy_blocked_no_gold_faction: u32,
    pub wf_buy_blocked_already_bought: u32,
    pub wf_buy_blocked_city_state_or_threat_or_pop: u32,
    pub wf_buy_blocked_no_spawn_or_hangar_full: u32,
    pub wf_buy_blocked_resource_and_affordable: u32,
    pub wf_buy_blocked_resource_and_unaffordable: u32,
    pub wf_buy_blocked_gold_only: u32,
    pub wf_buy_blocked_other: u32,
}

/// Mutually exclusive, exhaustive partition of ALL `living_turns_observed` separating
/// 1-Steel-short + Oil + working Factory + unlocked Machine + core-validated removable Siege
/// from no Oil / no Factory / saturated / no legal affordable option.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiegeShortagePartition {
    /// 1. `factory_working_count == 0`
    pub no_working_factory: u32,
    pub no_factory_pre_industrialization: u32,
    pub no_factory_post_industrialization_not_built: u32,
    pub factory_built_but_nonworking: u32,

    /// 2. `factory_working_count >= 1 && !oil_known`
    pub has_working_factory_no_oil_known: u32,
    pub has_working_factory_no_oil_known_with_hidden_owned_oil: u32,

    /// 3. `factory_working_count >= 1 && oil_known && oil_available_viewer == 0`
    pub has_working_factory_oil_known_zero_available: u32,

    /// 4. `factory_working_count >= 1 && oil_available_viewer >= 1 && unlocked_machine_types == 0`
    pub has_working_factory_and_oil_no_unlocked_machine: u32,

    /// 5. Direct net-new train, buy, or upgrade-to-Machines option ALREADY legal without RemoveSiege
    pub has_working_factory_oil_unlocked_direct_option_legal: u32,
    pub direct_legal_train: u32,
    pub direct_legal_buy: u32,
    pub direct_legal_upgrade: u32,
    pub direct_legal_only_via_local_steel_replace_or_atomic_upgrade: u32,

    /// 6. Factory slots or available Oil already saturated by `machines_used + machines_reserved`
    pub has_working_factory_oil_unlocked_factory_or_oil_saturated: u32,
    pub saturated_factory_only: u32,
    pub saturated_oil_only: u32,
    pub saturated_both_factory_and_oil: u32,

    /// Bucket 7: exact 1 Steel short (`steel_spare == 0`), spare Factory & Oil, unlocked Machine
    /// type, at least 1 core-validated removable Siege, and core
    /// `validate_orders([RemoveSiege, action])` confirms at least 1 legal, affordable net-new
    /// train / buy / upgrade-to-Machines option.
    pub one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable: u32,
    /// Mutually exclusive sub-breakdown summing to bucket 7:
    pub actionable_train_and_buy: u32,
    pub actionable_train_only: u32,
    pub actionable_buy_only: u32,
    pub actionable_upgrade_only: u32,
    /// Observational / correlational flags on bucket 7 turns (non-causal):
    pub actionable_with_zero_machines_used: u32,
    pub actionable_with_zero_machines_used_and_reserved: u32,
    pub actionable_with_other_city_steel_reservation: u32,
    pub actionable_with_non_siege_steel_unit: u32,
    pub actionable_with_all_removable_siege_on_steel_units: u32,
    pub actionable_while_at_war: u32,
    pub actionable_ordered_remove_siege: u32,
    pub actionable_ordered_remove_siege_and_machines: u32,
    pub actionable_ordered_forge_or_factory: u32,

    /// 8. Same aggregate conditions as 7, YET `validate_orders([RemoveSiege, <action>])` finds
    ///    ZERO legal, affordable net-new train / buy / upgrade options.
    pub one_steel_short_with_oil_factory_unlocked_and_removable_siege_no_legal_affordable_option:
        u32,

    /// 9. Exact 1 Steel short (`steel_spare == 0`), spare Factory & Oil, unlocked Machine type,
    ///    ZERO removable Siege units.
    pub one_steel_short_with_oil_factory_unlocked_no_removable_siege: u32,
    pub no_removable_siege_has_nonremovable_siege_only: u32,
    pub no_removable_siege_zero_siege_at_all: u32,

    /// 10. `steel_spare < 0` (at least 2 Steel short of spare >= 1).
    pub steel_short_by_two_or_more: u32,
    pub steel_short_by_two_or_more_removable_siege_ge_deficit_plus_one: u32,

    /// 11. `steel_spare >= 1` (`machines_spare_for_new >= 1`), yet zero direct legal options.
    pub other_non_steel_blocker: u32,
    pub other_non_steel_blocked_by_silicon: u32,
    pub other_non_steel_blocked_by_all_factory_cities_busy_and_buy_blocked: u32,
    pub other_non_steel_blocked_by_other_city_or_pop_gate: u32,
}

impl SiegeShortagePartition {
    pub fn top_level_sum(&self) -> u32 {
        self.no_working_factory
            + self.has_working_factory_no_oil_known
            + self.has_working_factory_oil_known_zero_available
            + self.has_working_factory_and_oil_no_unlocked_machine
            + self.has_working_factory_oil_unlocked_direct_option_legal
            + self.has_working_factory_oil_unlocked_factory_or_oil_saturated
            + self.one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable
            + self.one_steel_short_with_oil_factory_unlocked_and_removable_siege_no_legal_affordable_option
            + self.one_steel_short_with_oil_factory_unlocked_no_removable_siege
            + self.steel_short_by_two_or_more
            + self.other_non_steel_blocker
    }
}

/// Actual submitted orders and resolved completions/events across the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrdersAndCompletionsSummary {
    pub machines_train_starts_ordered_land: u32,
    pub machines_train_starts_ordered_air: u32,
    pub machines_train_swaps_ordered: u32,
    pub machines_train_orders_rejected: u32,
    pub machines_buy_orders_submitted_land: u32,
    pub machines_buy_orders_submitted_air: u32,
    pub machines_buy_orders_rejected: u32,
    pub machines_upgrade_from_non_machine_orders_submitted: u32,
    pub machines_upgrade_from_non_machine_orders_rejected: u32,
    pub machines_upgrade_within_machines_orders_submitted: u32,

    pub remove_siege_orders_submitted: u32,
    pub remove_siege_orders_succeeded: u32,
    pub upgrade_siege_orders_submitted: u32,
    pub upgrade_siege_orders_succeeded: u32,
    pub disband_steel_unit_orders_submitted: u32,
    pub disband_siege_unit_orders_submitted: u32,
    pub disband_machines_unit_orders_submitted: u32,

    pub steel_unit_train_starts_ordered_industrial_window: u32,
    pub steel_unit_train_starts_ordered_with_working_factory: u32,
    pub steel_unit_buy_orders_submitted_industrial_window: u32,
    pub steel_unit_buy_orders_submitted_with_working_factory: u32,

    pub factory_train_starts_ordered: u32,
    pub factory_buy_orders_submitted: u32,
    pub factory_completed_or_bought: u32,
    pub factory_acquired_other_source: u32,
    pub forge_train_starts_ordered: u32,
    pub forge_buy_orders_submitted: u32,
    pub forge_completed_or_bought: u32,
    pub oil_well_starts_ordered: u32,
    pub oil_well_buy_orders_submitted: u32,
    pub oil_well_completed_or_bought: u32,
    pub haber_bosch_starts_ordered: u32,
    pub haber_bosch_completed_or_bought: u32,

    pub machines_completed_production_land: u32,
    pub machines_completed_production_air: u32,
    pub machines_bought_land: u32,
    pub machines_bought_air: u32,
    pub machines_upgraded_from_steel_unit: u32,
    pub machines_upgraded_from_non_steel_unit: u32,
    pub machines_upgraded_within_machines: u32,
    /// Invariant: sum of completed (land+air) + bought (land+air) + upgraded from steel + upgraded from non-steel.
    pub machines_total_new_acquisitions: u32,

    pub machines_shortage_events_emitted: u32,
    pub steel_shortage_events_emitted: u32,
}

/// Compact point-in-time preturn state snapshot at a key milestone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SeatTurnSnapshot {
    pub turn: u32,
    pub era: u8,
    pub gold: i32,
    pub cities: u32,
    pub forge_working: i32,
    pub forge_steel_diverted: i32,
    pub factory_built: i32,
    pub factory_working: i32,
    pub oil_known: bool,
    pub oil_available: i32,
    pub hidden_owned_oil_deposits: u32,
    pub steel_supply: i32,
    pub steel_direct_units: i32,
    pub steel_direct_siege: i32,
    pub steel_direct_siege_removable: i32,
    pub steel_reserved: i32,
    pub machines_used_land: i32,
    pub machines_used_air: i32,
    pub machines_reserved_land: i32,
    pub machines_reserved_air: i32,
    pub steel_spare: i32,
    pub machines_new_cap: i32,
    pub machines_spare_for_new: i32,
    pub unlocked_machine_types: u8,
    pub direct_train_legal: bool,
    pub direct_buy_legal: bool,
    pub direct_upgrade_legal: bool,
    pub post_remove_siege_train_legal: bool,
    pub post_remove_siege_buy_legal: bool,
    pub post_remove_siege_upgrade_legal: bool,
    pub at_war: bool,
    pub partition_bucket: PartitionBucket,
}

/// Up to 5 bounded milestone snapshots per seat.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MilestoneSnapshots {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_working_factory: Option<SeatTurnSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_combustion: Option<SeatTurnSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_working_factory_and_oil: Option<SeatTurnSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_one_steel_short_removable_siege_actionable: Option<SeatTurnSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_machines_used_preturn: Option<SeatTurnSnapshot>,
}

/// Runtime accounting invariant self-checks (all expected to be 0).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountingInvariants {
    pub steel_direct_decomp_mismatches: u32,
    pub siege_removability_mismatches: u32,
    pub forge_steel_supply_mismatches: u32,
    pub machines_decomp_mismatches: u32,
    pub capacity_identity_mismatches: u32,
    pub machines_idle_bottleneck_mismatches: u32,
    pub oil_partition_mismatches: u32,
    pub siege_partition_mismatches: u32,
    pub active_build_sum_mismatches: u32,
    pub option_blocker_sum_mismatches: u32,
    pub acquisition_sum_mismatches: u32,
    pub view_vs_core_steel_mismatches: u32,
}

#[cfg(test)]
impl AccountingInvariants {
    pub fn all_zero(&self) -> bool {
        self.steel_direct_decomp_mismatches == 0
            && self.siege_removability_mismatches == 0
            && self.forge_steel_supply_mismatches == 0
            && self.machines_decomp_mismatches == 0
            && self.capacity_identity_mismatches == 0
            && self.machines_idle_bottleneck_mismatches == 0
            && self.oil_partition_mismatches == 0
            && self.siege_partition_mismatches == 0
            && self.active_build_sum_mismatches == 0
            && self.option_blocker_sum_mismatches == 0
            && self.acquisition_sum_mismatches == 0
            && self.view_vs_core_steel_mismatches == 0
    }
}

/// Per-turn preturn supply metrics for one seat (internal working record).
struct TurnSupply {
    forge_working: i32,
    forge_steel_diverted: i32,
    forge_nonworking: i32,
    factory_built: i32,
    factory_working: i32,
    steel_supply: i32,
    steel_direct_used: i32,
    steel_direct_units: i32,
    steel_direct_siege: i32,
    steel_direct_siege_on_steel_unit: i32,
    steel_direct_siege_removable: i32,
    steel_direct_siege_nonremovable: i32,
    steel_reserved: i32,
    steel_diverting_plant_builds: i32,
    machines_used: i32,
    machines_used_land: i32,
    machines_used_air: i32,
    machines_reserved: i32,
    machines_reserved_land: i32,
    machines_reserved_air: i32,
    steel_committed: i32,
    steel_spare: i32,
    steel_avail_for_machines_new: i32,
    oil_available_viewer: i32,
    machines_new_cap: i32,
    machines_spare_for_new: i32,
    machines_supply_effective: i32,
    steel_idle_unit: i32,
    steel_idle_siege: i32,
    machines_idle: i32,
    machines_idle_bn_factory: i32,
    machines_idle_bn_steel: i32,
    machines_idle_bn_oil: i32,
    machines_idle_bn_other: i32,
    machines_covered: i32,
}

/// Per-seat mutable accumulator during a game.
struct SeatAccumulator {
    data: SeatMachinesSteel,
    in_industrial_window: bool,
    /// Owned cities that already had `BuildingKind::Factory` before the current turn step.
    pre_factory_cities: BTreeSet<CityId>,
    /// Pre-step unit/aircraft kinds (used to classify `Event::UnitUpgraded` accurately).
    pre_unit_kinds: BTreeMap<UnitId, UnitKind>,
    /// Pre-step cities with `ProductionItem::Building { building: Factory }` completed/bought this turn.
    completed_or_bought_factory_cities_this_turn: BTreeSet<CityId>,
}

/// Strictly read-only per-game observer wired into `runner::play_with_brains`.
pub struct Observer {
    industry: bool,
    missions: bool,
    deals: bool,
    players: u8,
    seats: BTreeMap<u8, SeatAccumulator>,
    view_cache: ViewCache,
}

impl Observer {
    /// Returns `Some(Observer)` only when missions, deals, and Industry are all enabled AND at
    /// least one eligible non-human, non-proxy `AiDifficulty::Hard` seat exists.
    pub fn new(
        state: &GameState,
        proxy: Option<(u8, u32)>,
        ignore_missions: &[bool; 8],
    ) -> Option<Self> {
        let rules = state.setup.rule_experiments;
        if !(rules.industry && rules.missions && state.setup.deals) {
            return None;
        }
        let mut seats = BTreeMap::new();
        for p in &state.players {
            let idx = usize::from(p.id.0);
            let setup_player = state.setup.players.get(idx)?;
            let is_proxy = proxy.is_some_and(|(ps, _)| ps == p.id.0);
            if p.is_human || is_proxy || setup_player.difficulty != AiDifficulty::Hard {
                continue;
            }
            seats.insert(
                p.id.0,
                SeatAccumulator {
                    data: SeatMachinesSteel {
                        seat: p.id.0,
                        faction: p.faction,
                        missions_ignored: ignore_missions.get(idx).copied().unwrap_or(false),
                        living_turns_observed: 0,
                        industrial_window_turns: 0,
                        timing: TimingMilestones::default(),
                        oil_availability: OilAvailabilitySummary::default(),
                        steel_and_machines: SteelMachinesAccounting::default(),
                        competing_context: CompetingContextSummary::default(),
                        options_and_blockers: OptionsAndBlockersSummary::default(),
                        siege_shortage_partition: SiegeShortagePartition::default(),
                        orders_and_completions: OrdersAndCompletionsSummary::default(),
                        milestone_snapshots: MilestoneSnapshots::default(),
                        invariants: AccountingInvariants::default(),
                    },
                    in_industrial_window: false,
                    pre_factory_cities: BTreeSet::new(),
                    pre_unit_kinds: BTreeMap::new(),
                    completed_or_bought_factory_cities_this_turn: BTreeSet::new(),
                },
            );
        }
        if seats.is_empty() {
            return None;
        }
        Some(Self {
            industry: rules.industry,
            missions: rules.missions,
            deals: state.setup.deals,
            players: state.players.len() as u8,
            seats,
            view_cache: ViewCache::default(),
        })
    }

    /// Observe preturn `GameState` and submitted `orders` right before `Session::step`.
    pub fn observe_pre_step(&mut self, state: &GameState, orders: &BTreeMap<PlayerId, Vec<Order>>) {
        let rules = state.setup.rule_experiments;
        let turn = state.turn;

        // Build shared `PublicView` at most once per turn, only if any living observed seat knows Oil.
        let any_oil_known = self.seats.keys().any(|&seat| {
            let pid = PlayerId(seat);
            let p = state.player(pid);
            p.alive && resources::known_to(rules, Resource::Oil, &p.techs)
        });
        let public = any_oil_known.then(|| public_view(state));
        let transfers = any_oil_known.then(|| resources::effective_resource_transfers(state));

        let seat_ids: Vec<u8> = self.seats.keys().copied().collect();
        for seat in seat_ids {
            let pid = PlayerId(seat);
            let p = state.player(pid);
            if !p.alive {
                continue;
            }
            let oil_known = resources::known_to(rules, Resource::Oil, &p.techs);
            let view = if oil_known {
                public.as_ref().map(|pub_view| {
                    player_view_cached(
                        state,
                        pid,
                        pub_view,
                        ViewDetail::Decisions,
                        &mut self.view_cache,
                    )
                })
            } else {
                None
            };
            let seat_orders = orders.get(&pid).map(Vec::as_slice).unwrap_or(&[]);
            let acc = self.seats.get_mut(&seat).expect("observed seat");
            observe_seat_pre_step(
                acc,
                state,
                pid,
                turn,
                oil_known,
                view.as_ref(),
                transfers.as_deref(),
                seat_orders,
            );
        }
    }

    /// Observe post-step resolved `Event`s and `state` right after `Session::step`.
    pub fn observe_post_step(&mut self, resolved_turn: u32, state: &GameState, events: &[Event]) {
        for acc in self.seats.values_mut() {
            acc.completed_or_bought_factory_cities_this_turn.clear();
        }
        // Core emits `Event::ItemBought` followed immediately by `Event::ProductionCompleted`
        // inside `complete_item` for every purchased item. Track bought `(city, owner, item)`
        // counts so each purchase is counted once (as Bought) and never double-counted as Trained.
        let mut bought_this_turn: BTreeMap<(CityId, PlayerId, ProductionItem), u32> =
            BTreeMap::new();
        for event in events {
            match *event {
                Event::ProductionCompleted { city, owner, item } => {
                    if let Some(rem) = bought_this_turn.get_mut(&(city, owner, item))
                        && *rem > 0
                    {
                        *rem -= 1;
                        continue;
                    }
                    let Some(acc) = self.seats.get_mut(&owner.0) else {
                        continue;
                    };
                    match item {
                        ProductionItem::Building {
                            building: BuildingKind::Factory,
                        } => {
                            acc.data.orders_and_completions.factory_completed_or_bought += 1;
                            acc.completed_or_bought_factory_cities_this_turn
                                .insert(city);
                            set_first(
                                &mut acc.data.timing.first_factory_completed_or_bought_turn,
                                resolved_turn,
                            );
                        }
                        ProductionItem::Building {
                            building: BuildingKind::Forge,
                        } => {
                            acc.data.orders_and_completions.forge_completed_or_bought += 1;
                        }
                        ProductionItem::Building {
                            building: BuildingKind::HaberBoschPlant,
                        } => {
                            acc.data
                                .orders_and_completions
                                .haber_bosch_completed_or_bought += 1;
                        }
                        ProductionItem::Improvement {
                            improvement: ImprovementKind::OilWell,
                            ..
                        } => {
                            acc.data.orders_and_completions.oil_well_completed_or_bought += 1;
                        }
                        ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
                            if data::is_aircraft(unit) {
                                acc.data
                                    .orders_and_completions
                                    .machines_completed_production_air += 1;
                            } else {
                                acc.data
                                    .orders_and_completions
                                    .machines_completed_production_land += 1;
                            }
                            acc.data
                                .orders_and_completions
                                .machines_total_new_acquisitions += 1;
                            record_first_machine_acquisition(
                                &mut acc.data.timing,
                                resolved_turn,
                                MachineAcquisitionSource::Trained,
                            );
                        }
                        _ => {}
                    }
                }
                Event::ItemBought {
                    city, owner, item, ..
                } => {
                    *bought_this_turn.entry((city, owner, item)).or_insert(0) += 1;
                    let Some(acc) = self.seats.get_mut(&owner.0) else {
                        continue;
                    };
                    match item {
                        ProductionItem::Building {
                            building: BuildingKind::Factory,
                        } => {
                            acc.data.orders_and_completions.factory_completed_or_bought += 1;
                            acc.completed_or_bought_factory_cities_this_turn
                                .insert(city);
                            set_first(
                                &mut acc.data.timing.first_factory_completed_or_bought_turn,
                                resolved_turn,
                            );
                        }
                        ProductionItem::Building {
                            building: BuildingKind::Forge,
                        } => {
                            acc.data.orders_and_completions.forge_completed_or_bought += 1;
                        }
                        ProductionItem::Building {
                            building: BuildingKind::HaberBoschPlant,
                        } => {
                            acc.data
                                .orders_and_completions
                                .haber_bosch_completed_or_bought += 1;
                        }
                        ProductionItem::Improvement {
                            improvement: ImprovementKind::OilWell,
                            ..
                        } => {
                            acc.data.orders_and_completions.oil_well_completed_or_bought += 1;
                        }
                        ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
                            if data::is_aircraft(unit) {
                                acc.data.orders_and_completions.machines_bought_air += 1;
                            } else {
                                acc.data.orders_and_completions.machines_bought_land += 1;
                            }
                            acc.data
                                .orders_and_completions
                                .machines_total_new_acquisitions += 1;
                            record_first_machine_acquisition(
                                &mut acc.data.timing,
                                resolved_turn,
                                MachineAcquisitionSource::Bought,
                            );
                        }
                        _ => {}
                    }
                }
                Event::UnitUpgraded {
                    unit, owner, to, ..
                } => {
                    let Some(acc) = self.seats.get_mut(&owner.0) else {
                        continue;
                    };
                    if industry::unit_machines_need(to) {
                        match acc.pre_unit_kinds.get(&unit).copied() {
                            Some(from) if industry::unit_machines_need(from) => {
                                acc.data
                                    .orders_and_completions
                                    .machines_upgraded_within_machines += 1;
                            }
                            Some(from) if industry::unit_steel_need(from) => {
                                acc.data
                                    .orders_and_completions
                                    .machines_upgraded_from_steel_unit += 1;
                                acc.data
                                    .orders_and_completions
                                    .machines_total_new_acquisitions += 1;
                                record_first_machine_acquisition(
                                    &mut acc.data.timing,
                                    resolved_turn,
                                    MachineAcquisitionSource::UpgradedFromSteel,
                                );
                            }
                            _ => {
                                acc.data
                                    .orders_and_completions
                                    .machines_upgraded_from_non_steel_unit += 1;
                                acc.data
                                    .orders_and_completions
                                    .machines_total_new_acquisitions += 1;
                                record_first_machine_acquisition(
                                    &mut acc.data.timing,
                                    resolved_turn,
                                    MachineAcquisitionSource::UpgradedFromOther,
                                );
                            }
                        }
                    }
                }
                Event::SiegeRemoved { owner, .. } => {
                    if let Some(acc) = self.seats.get_mut(&owner.0) {
                        acc.data
                            .orders_and_completions
                            .remove_siege_orders_succeeded += 1;
                    }
                }
                Event::SiegeBought { owner, .. } => {
                    if let Some(acc) = self.seats.get_mut(&owner.0) {
                        acc.data
                            .orders_and_completions
                            .upgrade_siege_orders_succeeded += 1;
                    }
                }
                Event::MachinesShortage { player, idle, .. } if idle > 0 => {
                    if let Some(acc) = self.seats.get_mut(&player.0) {
                        acc.data
                            .orders_and_completions
                            .machines_shortage_events_emitted += 1;
                    }
                }
                Event::SteelShortage { player, idle, .. } if idle > 0 => {
                    if let Some(acc) = self.seats.get_mut(&player.0) {
                        acc.data
                            .orders_and_completions
                            .steel_shortage_events_emitted += 1;
                    }
                }
                _ => {}
            }
        }

        // Track Factories acquired via non-build/buy sources (e.g. MissionReward, Capture, BuyCity).
        for (&seat, acc) in &mut self.seats {
            let pid = PlayerId(seat);
            if !state.player(pid).alive {
                continue;
            }
            for c in state.cities_of(pid) {
                if c.buildings.has_building(BuildingKind::Factory)
                    && !acc.pre_factory_cities.contains(&c.id)
                    && !acc
                        .completed_or_bought_factory_cities_this_turn
                        .contains(&c.id)
                {
                    acc.data
                        .orders_and_completions
                        .factory_acquired_other_source += 1;
                }
            }
        }
    }

    /// Finalize and verify all end-of-game accounting invariants.
    pub fn finish(self) -> MachinesSteelTelemetry {
        let mut seats = BTreeMap::new();
        for (seat, mut acc) in self.seats {
            verify_final_invariants(&mut acc.data);
            seats.insert(seat, acc.data);
        }
        MachinesSteelTelemetry {
            schema_version: SCHEMA_VERSION,
            rules_version: RULES_VERSION,
            industry: self.industry,
            missions: self.missions,
            deals: self.deals,
            players: self.players,
            seats,
        }
    }
}

fn set_first(slot: &mut Option<u32>, turn: u32) {
    if slot.is_none() {
        *slot = Some(turn);
    }
}

fn record_first_machine_acquisition(
    timing: &mut TimingMilestones,
    turn: u32,
    source: MachineAcquisitionSource,
) {
    if timing.first_machines_acquired_event_turn.is_none() {
        timing.first_machines_acquired_event_turn = Some(turn);
        timing.first_machines_acquired_source = Some(source);
    }
}

/// All currently unlocked and non-obsolete Machines unit types for `player`.
fn unlocked_machine_units(state: &GameState, player: PlayerId) -> Vec<UnitKind> {
    let rules = state.setup.rule_experiments;
    let p = state.player(player);
    let era = state.era_of(player);
    UnitKind::ALL
        .into_iter()
        .filter(|&unit| {
            if !industry::unit_machines_need(unit) {
                return false;
            }
            let item = ProductionItem::Unit { unit };
            data::available_to_player_for(rules, p.faction, era, item)
                && data::item_requires_for_rules(rules, item).is_none_or(|t| p.techs.contains(&t))
        })
        .collect()
}

/// Exact non-Machine -> Machine `UpgradeUnit` check using core `supplied_upgrade_plan` and
/// `validate_orders`.
fn any_direct_upgrade_to_machines_legal(state: &GameState, player: PlayerId) -> bool {
    state.units_of(player).any(|u| {
        if industry::unit_machines_need(u.kind) {
            return false;
        }
        let Some((to, _, _)) =
            legatum_core::rules::units::supplied_upgrade_plan(state, player, u, |_| 0)
        else {
            return false;
        };
        if !industry::unit_machines_need(to) {
            return false;
        }
        validate_orders(state, player, &[Order::UpgradeUnit { unit: u.id }]).is_empty()
    })
}

/// Exact post-`RemoveSiege` non-Machine -> Machine `UpgradeUnit` check.
fn any_post_remove_siege_upgrade_to_machines_legal(
    state: &GameState,
    player: PlayerId,
    removable_siege_units: &[UnitId],
) -> bool {
    if removable_siege_units.is_empty() {
        return false;
    }
    state.units_of(player).any(|u| {
        if industry::unit_machines_need(u.kind) {
            return false;
        }
        let Some(siege_unit) = removable_siege_units
            .iter()
            .copied()
            .find(|&sid| sid != u.id)
        else {
            return false;
        };
        // Project the single Siege removal to confirm `supplied_upgrade_plan` resolves to a
        // Machines unit (not stopping short at a pre-Machine tier like Cavalry).
        let mut proj = state.clone();
        if let Some(su) = proj.units.get_mut(&siege_unit) {
            su.siege = false;
        }
        let Some(u_proj) = proj.units.get(&u.id) else {
            return false;
        };
        let Some((to, _, _)) =
            legatum_core::rules::units::supplied_upgrade_plan(&proj, player, u_proj, |_| 0)
        else {
            return false;
        };
        if !industry::unit_machines_need(to) {
            return false;
        }
        validate_orders(
            state,
            player,
            &[
                Order::RemoveSiege { unit: siege_unit },
                Order::UpgradeUnit { unit: u.id },
            ],
        )
        .is_empty()
    })
}

type ResourceTransfer = (PlayerId, PlayerId, Resource, i32, u32);

#[allow(clippy::too_many_arguments)]
fn observe_seat_pre_step(
    acc: &mut SeatAccumulator,
    state: &GameState,
    pid: PlayerId,
    turn: u32,
    oil_known: bool,
    view: Option<&PlayerView>,
    transfers: Option<&[ResourceTransfer]>,
    seat_orders: &[Order],
) {
    let rules = state.setup.rule_experiments;
    let p = state.player(pid);
    acc.data.living_turns_observed += 1;

    // Snapshot pre-step owned Factories and unit/aircraft kinds for post-step event attribution.
    acc.pre_factory_cities.clear();
    for c in state.cities_of(pid) {
        if c.buildings.has_building(BuildingKind::Factory) {
            acc.pre_factory_cities.insert(c.id);
        }
    }
    acc.pre_unit_kinds.clear();
    for u in state.units_of(pid) {
        acc.pre_unit_kinds.insert(u.id, u.kind);
    }
    for a in &state.aircraft {
        if state.cities.get(&a.city).is_some_and(|c| c.owner == pid) {
            acc.pre_unit_kinds.insert(a.id, a.kind);
        }
    }

    let summary = industry::supply_summary(state, pid);
    let oil_available_truth = summary.oil_available;
    let oil_available_viewer = if oil_known {
        view.and_then(|v| v.industry.as_ref())
            .map_or(oil_available_truth, |iv| iv.oil_available)
    } else {
        0
    };
    if let Some(iv) = view.and_then(|v| v.industry.as_ref())
        && (iv.steel_supply != summary.steel_supply
            || iv.steel_direct_used != summary.steel_direct_used
            || iv.steel_reserved != summary.steel_reserved
            || iv.machines_used != summary.machines_used
            || iv.machines_reserved != summary.machines_reserved)
    {
        acc.data.invariants.view_vs_core_steel_mismatches += 1;
    }

    // --- Oil availability vs hidden/unavailable decomposition ---
    let mut owned_oil_tiles_total = 0u32;
    for t in &state.map.tiles {
        if t.owner == Some(pid) && t.resource == Some(Resource::Oil) {
            owned_oil_tiles_total += 1;
        }
    }
    let hidden_owned_oil_deposits = if oil_known { 0 } else { owned_oil_tiles_total };
    let oil_domestic = if oil_known {
        resources::supplied_ignoring_levy(state, pid, Resource::Oil)
    } else {
        0
    };
    let oil_levied = oil_known && resources::levied(state, pid, Resource::Oil);
    let oil_undelivered_import = oil_known
        && view.is_some_and(|v| {
            v.supply
                .iter()
                .find(|s| s.resource == Resource::Oil)
                .is_some_and(|s| !s.undelivered.is_empty())
        });
    let (oil_in_delivered, oil_out_delivered) = if oil_known {
        transfers.map_or((0, 0), |list| {
            let mut inc = 0i32;
            let mut out = 0i32;
            for &(from, to, r, amt, _) in list {
                if r == Resource::Oil {
                    if to == pid {
                        inc += amt;
                    }
                    if from == pid {
                        out += amt;
                    }
                }
            }
            (inc, out)
        })
    } else {
        (0, 0)
    };
    let oil_net_import = oil_in_delivered - oil_out_delivered;

    {
        let oa = &mut acc.data.oil_availability;
        if !oil_known {
            if hidden_owned_oil_deposits == 0 {
                oa.turns_oil_hidden_no_owned_deposit += 1;
            } else {
                oa.turns_oil_hidden_with_owned_deposit += 1;
                oa.max_hidden_owned_oil_deposits = oa
                    .max_hidden_owned_oil_deposits
                    .max(hidden_owned_oil_deposits);
            }
        } else {
            oa.oil_known_turns += 1;
            if oil_available_viewer != oil_available_truth {
                oa.turns_oil_viewer_vs_truth_mismatch += 1;
            }
            oa.sum_oil_available_on_known_turns += i64::from(oil_available_viewer);
            oa.sum_oil_domestic_on_known_turns += i64::from(oil_domestic);
            oa.sum_oil_net_import_on_known_turns += i64::from(oil_net_import);
            oa.max_oil_available = oa.max_oil_available.max(oil_available_viewer);
            if oil_undelivered_import {
                oa.turns_with_undelivered_oil_import += 1;
            }
            if oil_in_delivered > 0 {
                oa.turns_with_oil_lease_in += 1;
            }
            if oil_out_delivered > 0 {
                oa.turns_with_oil_lease_out += 1;
            }
            let oil_deps: Vec<_> = resources::deposits(state, pid)
                .into_iter()
                .filter(|d| d.resource == Resource::Oil)
                .collect();
            if oil_deps
                .iter()
                .any(|d| !d.mined && !d.blocked && !d.unguarded_outpost)
            {
                oa.turns_with_unmined_owned_oil += 1;
            }
            if oil_deps.iter().any(|d| d.pillaged) {
                oa.turns_with_pillaged_owned_oil += 1;
            }
            if oil_deps.iter().any(|d| d.blocked) {
                oa.turns_with_blocked_owned_oil += 1;
            }

            if oil_available_viewer >= 1 {
                oa.turns_oil_known_available += 1;
            } else if oil_levied {
                oa.turns_oil_known_unavailable_levied += 1;
            } else if oil_domestic >= 1 {
                oa.turns_oil_known_unavailable_all_leased_out += 1;
            } else if owned_oil_tiles_total >= 1 {
                oa.turns_oil_known_unavailable_deposits_blocked_or_outpost += 1;
            } else if oil_undelivered_import {
                oa.turns_oil_known_unavailable_undelivered_import += 1;
            } else {
                oa.turns_oil_known_unavailable_no_deposit_no_import += 1;
            }
        }
    }

    // --- Steel, Forge, Factory, Siege, and Machines preturn accounting ---
    let mut owned_cities: Vec<&City> = state.cities_of(pid).collect();
    owned_cities.sort_by_key(|c| c.id);
    let mut working_factory_cities: Vec<&City> = Vec::new();
    let mut forge_working = 0i32;
    let mut forge_steel_diverted = 0i32;
    let mut forge_nonworking = 0i32;
    let mut factory_built = 0i32;
    let mut steel_diverting_plant_builds = 0i32;
    let mut machines_reserved_land = 0i32;
    let mut machines_reserved_air = 0i32;
    let mut steel_reserved_cities: BTreeSet<CityId> = BTreeSet::new();

    for &c in &owned_cities {
        let has_forge = c.buildings.has_building(BuildingKind::Forge);
        let working_forge = industry::city_has_working_forge(state, c);
        if working_forge {
            forge_working += 1;
            let diverted = industry::steel_diverted_for(
                c.producing,
                c.buildings.has_building(BuildingKind::HaberBoschPlant),
            );
            if diverted {
                forge_steel_diverted += 1;
            }
            if c.producing == Some(industry::PLANT) {
                steel_diverting_plant_builds += 1;
            }
        } else if has_forge {
            forge_nonworking += 1;
        }
        if c.buildings.has_building(BuildingKind::Factory) {
            factory_built += 1;
        }
        if industry::city_has_working_factory(state, c) {
            working_factory_cities.push(c);
        }
        if let Some(item) = c.producing {
            if industry::item_steel_need(item) {
                steel_reserved_cities.insert(c.id);
            } else if let ProductionItem::Unit { unit } = item
                && industry::unit_machines_need(unit)
            {
                if data::is_aircraft(unit) {
                    machines_reserved_air += 1;
                } else {
                    machines_reserved_land += 1;
                }
            }
        }
    }
    let factory_working = working_factory_cities.len() as i32;

    let mut owned_units: Vec<&legatum_core::state::Unit> = state.units_of(pid).collect();
    owned_units.sort_by_key(|u| u.id);
    let mut steel_direct_units = 0i32;
    let mut steel_direct_siege = 0i32;
    let mut steel_direct_siege_on_steel_unit = 0i32;
    let mut removable_siege_units: Vec<UnitId> = Vec::new();
    let mut removable_siege_on_steel_units = 0i32;
    let mut machines_used_land = 0i32;

    for &u in &owned_units {
        let uses_direct_steel = industry::unit_steel_need(u.kind);
        if uses_direct_steel {
            steel_direct_units += 1;
        } else if industry::unit_machines_need(u.kind) {
            machines_used_land += 1;
        }
        if u.siege && data::SIEGE_USES_IRON {
            steel_direct_siege += 1;
            if uses_direct_steel {
                steel_direct_siege_on_steel_unit += 1;
            }
            if validate_orders(state, pid, &[Order::RemoveSiege { unit: u.id }]).is_empty() {
                removable_siege_units.push(u.id);
                if uses_direct_steel {
                    removable_siege_on_steel_units += 1;
                }
            }
        }
    }
    let steel_direct_siege_removable = removable_siege_units.len() as i32;
    let steel_direct_siege_nonremovable = steel_direct_siege - steel_direct_siege_removable;

    let mut machines_used_air = 0i32;
    for a in &state.aircraft {
        if state.cities.get(&a.city).is_some_and(|c| c.owner == pid)
            && industry::unit_machines_need(a.kind)
        {
            machines_used_air += 1;
        }
    }

    let mut steel_idle_unit = 0i32;
    let mut steel_idle_siege = 0i32;
    let mut machines_idle = 0i32;
    let mut machines_idle_bn_factory = 0i32;
    let mut machines_idle_bn_steel = 0i32;
    let mut machines_idle_bn_oil = 0i32;
    let mut machines_idle_bn_other = 0i32;
    let mut machines_covered = 0i32;
    let mut munitions_idle = 0i32;
    for r in &p.industry_supply {
        match r.material {
            ManufacturedGood::Steel if r.idle => match r.user {
                SupplyUser::Siege { .. } => steel_idle_siege += 1,
                _ => steel_idle_unit += 1,
            },
            ManufacturedGood::Munitions if r.idle => {
                munitions_idle += 1;
            }
            ManufacturedGood::Machines => {
                if r.idle {
                    machines_idle += 1;
                    match r.bottleneck {
                        Some(SupplyBottleneck::Factory) => machines_idle_bn_factory += 1,
                        Some(SupplyBottleneck::Steel) => machines_idle_bn_steel += 1,
                        Some(SupplyBottleneck::Oil) => machines_idle_bn_oil += 1,
                        _ => machines_idle_bn_other += 1,
                    }
                } else {
                    machines_covered += 1;
                }
            }
            _ => {}
        }
    }

    let steel_avail_for_machines_new =
        (summary.steel_supply - summary.steel_direct_used - summary.steel_reserved).max(0);
    let machines_new_cap = factory_working
        .min(steel_avail_for_machines_new)
        .min(oil_available_viewer);
    let machines_spare_for_new =
        machines_new_cap - summary.machines_used - summary.machines_reserved;
    let steel_committed = summary.steel_committed();
    let steel_spare = summary.steel_spare();

    let ts = TurnSupply {
        forge_working,
        forge_steel_diverted,
        forge_nonworking,
        factory_built,
        factory_working,
        steel_supply: summary.steel_supply,
        steel_direct_used: summary.steel_direct_used,
        steel_direct_units,
        steel_direct_siege,
        steel_direct_siege_on_steel_unit,
        steel_direct_siege_removable,
        steel_direct_siege_nonremovable,
        steel_reserved: summary.steel_reserved,
        steel_diverting_plant_builds,
        machines_used: summary.machines_used,
        machines_used_land,
        machines_used_air,
        machines_reserved: summary.machines_reserved,
        machines_reserved_land,
        machines_reserved_air,
        steel_committed,
        steel_spare,
        steel_avail_for_machines_new,
        oil_available_viewer,
        machines_new_cap,
        machines_spare_for_new,
        machines_supply_effective: view
            .and_then(|v| v.industry.as_ref())
            .map_or(summary.machines_supply, |iv| iv.machines_supply),
        steel_idle_unit,
        steel_idle_siege,
        machines_idle,
        machines_idle_bn_factory,
        machines_idle_bn_steel,
        machines_idle_bn_oil,
        machines_idle_bn_other,
        machines_covered,
    };

    // --- Per-turn accounting invariant self-checks ---
    if ts.steel_direct_used != ts.steel_direct_units + ts.steel_direct_siege {
        acc.data.invariants.steel_direct_decomp_mismatches += 1;
    }
    if ts.steel_direct_siege != ts.steel_direct_siege_removable + ts.steel_direct_siege_nonremovable
    {
        acc.data.invariants.siege_removability_mismatches += 1;
    }
    if ts.forge_working != ts.steel_supply + ts.forge_steel_diverted {
        acc.data.invariants.forge_steel_supply_mismatches += 1;
    }
    if ts.machines_used != ts.machines_used_land + ts.machines_used_air
        || ts.machines_reserved != ts.machines_reserved_land + ts.machines_reserved_air
        || ts.factory_working != summary.factory_count
    {
        acc.data.invariants.machines_decomp_mismatches += 1;
    }
    if ts.steel_committed
        != ts.steel_direct_used + ts.steel_reserved + ts.machines_used + ts.machines_reserved
        || ts.steel_spare != ts.steel_supply - ts.steel_committed
        || ts.machines_spare_for_new
            != ts.machines_new_cap - ts.machines_used - ts.machines_reserved
        || summary.steel_used != ts.steel_direct_used + ts.machines_used
    {
        acc.data.invariants.capacity_identity_mismatches += 1;
    }
    if ts.machines_idle
        != ts.machines_idle_bn_factory
            + ts.machines_idle_bn_steel
            + ts.machines_idle_bn_oil
            + ts.machines_idle_bn_other
    {
        acc.data.invariants.machines_idle_bottleneck_mismatches += 1;
    }

    // --- Timing milestones & industrial window entry ---
    let knows_industrialization = p.techs.contains(&TechId::Industrialization);
    let knows_combustion = p.techs.contains(&TechId::Combustion);
    let unlocked_machines = unlocked_machine_units(state, pid);
    let has_unlocked_machine = !unlocked_machines.is_empty();

    if knows_industrialization {
        set_first(
            &mut acc.data.timing.first_industrialization_preturn_turn,
            turn,
        );
    }
    if knows_combustion {
        set_first(&mut acc.data.timing.first_combustion_preturn_turn, turn);
    }
    if oil_known && ts.oil_available_viewer >= 1 {
        set_first(&mut acc.data.timing.first_oil_available_preturn_turn, turn);
    }
    if ts.factory_built >= 1 {
        set_first(&mut acc.data.timing.first_factory_built_preturn_turn, turn);
    }
    if ts.factory_working >= 1 {
        set_first(
            &mut acc.data.timing.first_working_factory_preturn_turn,
            turn,
        );
    }
    if ts.factory_working >= 1 && ts.oil_available_viewer >= 1 {
        set_first(
            &mut acc.data.timing.first_working_factory_and_oil_preturn_turn,
            turn,
        );
    }
    if has_unlocked_machine {
        set_first(
            &mut acc.data.timing.first_unlocked_machine_type_preturn_turn,
            turn,
        );
    }
    if ts.machines_reserved >= 1 {
        set_first(
            &mut acc.data.timing.first_machines_reserved_preturn_turn,
            turn,
        );
    }
    if ts.machines_used >= 1 {
        set_first(&mut acc.data.timing.first_machines_used_preturn_turn, turn);
        if acc.data.timing.first_machines_acquired_event_turn.is_none() {
            // Only sets source if Machines somehow existed without an observed acquisition event.
            acc.data.timing.first_machines_acquired_source =
                Some(MachineAcquisitionSource::PreExistingOrOther);
        }
    }
    if ts.machines_covered >= 1 {
        set_first(
            &mut acc.data.timing.first_machines_covered_preturn_turn,
            turn,
        );
    }

    if knows_industrialization
        || knows_combustion
        || ts.factory_built >= 1
        || has_unlocked_machine
        || ts.machines_used >= 1
        || ts.machines_reserved >= 1
    {
        acc.in_industrial_window = true;
    }

    // --- Core-validated direct options & blockers (only when Machine types are unlocked) ---
    let mut direct_train_legal = false;
    let mut direct_buy_legal = false;
    let mut direct_upgrade_legal = false;
    let mut all_unlocked_need_silicon = false;
    let mut all_wf_cities_already_building_machines = false;
    let mut cheapest_unlocked_machine_buy_gold: Option<i32> = None;

    if has_unlocked_machine {
        acc.data
            .options_and_blockers
            .turns_with_unlocked_machine_type += 1;
        all_unlocked_need_silicon = unlocked_machines
            .iter()
            .all(|&u| industry::unit_direct_raw_need(u) == Some(Resource::Silicon));
        let any_city_already_building_machines = owned_cities
            .iter()
            .any(|c| c.producing.is_some_and(industry::item_machines_need));
        if any_city_already_building_machines {
            acc.data
                .options_and_blockers
                .turns_already_building_machines += 1;
        }
        all_wf_cities_already_building_machines = !working_factory_cities.is_empty()
            && working_factory_cities
                .iter()
                .all(|c| c.producing.is_some_and(industry::item_machines_need));

        for &c in &working_factory_cities {
            acc.data
                .options_and_blockers
                .working_factory_city_turns_with_unlocked_machine += 1;

            let mut city_train_legal = false;
            let mut city_buy_legal = false;
            let city_already_machine = c.producing.is_some_and(industry::item_machines_need);

            for &u in &unlocked_machines {
                let item = ProductionItem::Unit { unit: u };
                if let Some(cost) = economy::buy_cost_for(state, c, item) {
                    cheapest_unlocked_machine_buy_gold =
                        Some(cheapest_unlocked_machine_buy_gold.map_or(cost, |cur| cur.min(cost)));
                }
                if !city_already_machine
                    && !city_train_legal
                    && validate_orders(state, pid, &[Order::SetProduction { city: c.id, item }])
                        .is_empty()
                {
                    city_train_legal = true;
                }
                if !city_buy_legal
                    && validate_orders(state, pid, &[Order::BuyItem { city: c.id, item }])
                        .is_empty()
                {
                    city_buy_legal = true;
                }
            }

            if city_train_legal {
                direct_train_legal = true;
            }
            if city_buy_legal {
                direct_buy_legal = true;
            }

            classify_wf_city_train_status(
                &mut acc.data.options_and_blockers,
                state,
                pid,
                c,
                &unlocked_machines,
                city_already_machine,
                city_train_legal,
                oil_known,
                &ts,
            );
            classify_wf_city_buy_status(
                &mut acc.data.options_and_blockers,
                state,
                pid,
                c,
                &unlocked_machines,
                city_buy_legal,
                view,
            );
        }

        direct_upgrade_legal = any_direct_upgrade_to_machines_legal(state, pid);

        let ob = &mut acc.data.options_and_blockers;
        if direct_train_legal {
            ob.turns_train_net_new_legal_now += 1;
            if ts.machines_spare_for_new >= 1 {
                ob.turns_train_net_new_legal_with_spare_machines += 1;
            } else {
                ob.turns_train_net_new_legal_via_local_steel_replace_only += 1;
            }
            set_first(
                &mut acc.data.timing.first_machines_train_legal_preturn_turn,
                turn,
            );
        }
        if direct_buy_legal {
            ob.turns_buy_legal_now += 1;
            set_first(
                &mut acc.data.timing.first_machines_buy_legal_preturn_turn,
                turn,
            );
        }
        if direct_upgrade_legal {
            ob.turns_upgrade_to_machines_legal_now += 1;
            set_first(
                &mut acc.data.timing.first_machines_upgrade_legal_preturn_turn,
                turn,
            );
        }
        if direct_train_legal || direct_buy_legal || direct_upgrade_legal {
            ob.turns_any_direct_machines_action_legal_now += 1;
        }
        if ts.machines_spare_for_new >= 1 && !direct_train_legal && !direct_buy_legal {
            ob.turns_aggregate_machines_spare_pos_but_no_net_new_train_or_buy += 1;
        }
    }

    // --- Post-RemoveSiege core-validated counterfactual (only when exact 1 Steel short with spare Factory & Oil, unlocked Machine, no direct option, and >=1 removable Siege) ---
    let any_direct_legal = direct_train_legal || direct_buy_legal || direct_upgrade_legal;
    let machines_committed = ts.machines_used + ts.machines_reserved;
    let spare_factory = ts.factory_working > machines_committed;
    let spare_oil = ts.oil_available_viewer > machines_committed;

    let mut post_remove_siege_train_legal = false;
    let mut post_remove_siege_buy_legal = false;
    let mut post_remove_siege_upgrade_legal = false;

    if ts.factory_working >= 1
        && oil_known
        && ts.oil_available_viewer >= 1
        && has_unlocked_machine
        && !any_direct_legal
        && spare_factory
        && spare_oil
        && ts.steel_spare == 0
        && let Some(&first_siege) = removable_siege_units.first()
    {
        for &c in &working_factory_cities {
            let city_already_machine = c.producing.is_some_and(industry::item_machines_need);
            for &u in &unlocked_machines {
                let item = ProductionItem::Unit { unit: u };
                if !city_already_machine
                    && !post_remove_siege_train_legal
                    && validate_orders(
                        state,
                        pid,
                        &[
                            Order::RemoveSiege { unit: first_siege },
                            Order::SetProduction { city: c.id, item },
                        ],
                    )
                    .is_empty()
                {
                    post_remove_siege_train_legal = true;
                }
                if !post_remove_siege_buy_legal
                    && validate_orders(
                        state,
                        pid,
                        &[
                            Order::RemoveSiege { unit: first_siege },
                            Order::BuyItem { city: c.id, item },
                        ],
                    )
                    .is_empty()
                {
                    post_remove_siege_buy_legal = true;
                }
            }
        }
        post_remove_siege_upgrade_legal =
            any_post_remove_siege_upgrade_to_machines_legal(state, pid, &removable_siege_units);
    }

    // --- Correlational context flags ---
    let at_war = state
        .players
        .iter()
        .any(|other| other.alive && other.id != pid && state.at_war(pid, other.id));

    // --- Mutually exclusive, exhaustive Siege/Shortage partition ---
    let partition_bucket = if ts.factory_working == 0 {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.no_working_factory += 1;
        if ts.factory_built >= 1 {
            sp.factory_built_but_nonworking += 1;
        } else if knows_industrialization {
            sp.no_factory_post_industrialization_not_built += 1;
        } else {
            sp.no_factory_pre_industrialization += 1;
        }
        PartitionBucket::NoWorkingFactory
    } else if !oil_known {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.has_working_factory_no_oil_known += 1;
        if hidden_owned_oil_deposits >= 1 {
            sp.has_working_factory_no_oil_known_with_hidden_owned_oil += 1;
        }
        PartitionBucket::HasWorkingFactoryNoOilKnown
    } else if ts.oil_available_viewer == 0 {
        acc.data
            .siege_shortage_partition
            .has_working_factory_oil_known_zero_available += 1;
        PartitionBucket::HasWorkingFactoryOilKnownZeroAvailable
    } else if !has_unlocked_machine {
        acc.data
            .siege_shortage_partition
            .has_working_factory_and_oil_no_unlocked_machine += 1;
        PartitionBucket::HasWorkingFactoryAndOilNoUnlockedMachine
    } else if any_direct_legal {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.has_working_factory_oil_unlocked_direct_option_legal += 1;
        if direct_train_legal {
            sp.direct_legal_train += 1;
        }
        if direct_buy_legal {
            sp.direct_legal_buy += 1;
        }
        if direct_upgrade_legal {
            sp.direct_legal_upgrade += 1;
        }
        if ts.machines_spare_for_new <= 0 {
            sp.direct_legal_only_via_local_steel_replace_or_atomic_upgrade += 1;
        }
        PartitionBucket::HasWorkingFactoryOilUnlockedDirectOptionLegal
    } else if !spare_factory || !spare_oil {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.has_working_factory_oil_unlocked_factory_or_oil_saturated += 1;
        match (!spare_factory, !spare_oil) {
            (true, true) => sp.saturated_both_factory_and_oil += 1,
            (true, false) => sp.saturated_factory_only += 1,
            (false, true) => sp.saturated_oil_only += 1,
            (false, false) => unreachable!(),
        }
        PartitionBucket::HasWorkingFactoryOilUnlockedFactoryOrOilSaturated
    } else if ts.steel_spare > 0 {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.other_non_steel_blocker += 1;
        if all_unlocked_need_silicon
            && working_factory_cities
                .iter()
                .all(|c| silicon_start_blocked(state, c))
        {
            sp.other_non_steel_blocked_by_silicon += 1;
        } else if all_wf_cities_already_building_machines {
            sp.other_non_steel_blocked_by_all_factory_cities_busy_and_buy_blocked += 1;
        } else {
            sp.other_non_steel_blocked_by_other_city_or_pop_gate += 1;
        }
        PartitionBucket::OtherNonSteelBlocker
    } else if ts.steel_spare < 0 {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.steel_short_by_two_or_more += 1;
        let needed_to_free = 1 - ts.steel_spare;
        if ts.steel_direct_siege_removable >= needed_to_free {
            sp.steel_short_by_two_or_more_removable_siege_ge_deficit_plus_one += 1;
        }
        PartitionBucket::SteelShortByTwoOrMore
    } else if removable_siege_units.is_empty() {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.one_steel_short_with_oil_factory_unlocked_no_removable_siege += 1;
        if ts.steel_direct_siege >= 1 {
            sp.no_removable_siege_has_nonremovable_siege_only += 1;
        } else {
            sp.no_removable_siege_zero_siege_at_all += 1;
        }
        PartitionBucket::OneSteelShortWithOilFactoryUnlockedNoRemovableSiege
    } else if post_remove_siege_train_legal
        || post_remove_siege_buy_legal
        || post_remove_siege_upgrade_legal
    {
        set_first(
            &mut acc
                .data
                .timing
                .first_one_steel_short_removable_siege_actionable_turn,
            turn,
        );
        let sp = &mut acc.data.siege_shortage_partition;
        sp.one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable += 1;
        match (post_remove_siege_train_legal, post_remove_siege_buy_legal) {
            (true, true) => sp.actionable_train_and_buy += 1,
            (true, false) => sp.actionable_train_only += 1,
            (false, true) => sp.actionable_buy_only += 1,
            (false, false) => sp.actionable_upgrade_only += 1,
        }
        if ts.machines_used == 0 {
            sp.actionable_with_zero_machines_used += 1;
            if ts.machines_reserved == 0 {
                sp.actionable_with_zero_machines_used_and_reserved += 1;
            }
        }
        let wf_ids: BTreeSet<CityId> = working_factory_cities.iter().map(|c| c.id).collect();
        if steel_reserved_cities.iter().any(|id| !wf_ids.contains(id)) {
            sp.actionable_with_other_city_steel_reservation += 1;
        }
        if ts.steel_direct_units >= 1 {
            sp.actionable_with_non_siege_steel_unit += 1;
        }
        if removable_siege_on_steel_units == ts.steel_direct_siege_removable {
            sp.actionable_with_all_removable_siege_on_steel_units += 1;
        }
        if at_war {
            sp.actionable_while_at_war += 1;
        }
        for &c in &working_factory_cities {
            acc.data
                .competing_context
                .working_factory_cities_on_actionable_siege_turns
                .record(state, c.producing);
        }
        PartitionBucket::OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeActionable
    } else {
        acc.data
            .siege_shortage_partition
            .one_steel_short_with_oil_factory_unlocked_and_removable_siege_no_legal_affordable_option +=
            1;
        PartitionBucket::OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeNoLegalAffordableOption
    };

    // --- SupplySums & CompetingContext accumulations ---
    {
        let sm = &mut acc.data.steel_and_machines;
        sm.max_factory_working = sm.max_factory_working.max(ts.factory_working);
        sm.max_steel_supply = sm.max_steel_supply.max(ts.steel_supply);
        sm.max_steel_direct_siege = sm.max_steel_direct_siege.max(ts.steel_direct_siege);
        sm.max_machines_used = sm.max_machines_used.max(ts.machines_used);
        sm.max_machines_used_land = sm.max_machines_used_land.max(ts.machines_used_land);
        sm.max_machines_used_air = sm.max_machines_used_air.max(ts.machines_used_air);
        sm.max_machines_reserved = sm.max_machines_reserved.max(ts.machines_reserved);
        if ts.machines_used >= 1 {
            sm.turns_with_any_machines_used += 1;
        }
        if ts.machines_reserved >= 1 {
            sm.turns_with_any_machines_reserved += 1;
        }
        if ts.steel_direct_siege >= 1 {
            sm.turns_with_any_siege_active += 1;
        }
        if ts.steel_direct_siege_removable >= 1 {
            sm.turns_with_any_removable_siege += 1;
        }
        if acc.in_industrial_window {
            acc.data.industrial_window_turns += 1;
            sm.industrial_window.add_turn(&ts);
        }
        if ts.factory_working >= 1 {
            sm.with_working_factory.add_turn(&ts);
            match ts.steel_spare.cmp(&0) {
                std::cmp::Ordering::Greater => {
                    sm.turns_with_steel_spare_positive_and_working_factory += 1;
                }
                std::cmp::Ordering::Equal => {
                    sm.turns_with_steel_spare_zero_and_working_factory += 1;
                }
                std::cmp::Ordering::Less => {
                    sm.turns_with_steel_spare_negative_and_working_factory += 1;
                }
            }
            if ts.oil_available_viewer >= 1 && has_unlocked_machine {
                sm.with_working_factory_oil_and_unlocked_machine
                    .add_turn(&ts);
            }
        }
    }

    if acc.in_industrial_window {
        let cc = &mut acc.data.competing_context;
        let has_raw_idle = |res: Resource| p.supply.iter().any(|r| r.resource == res && r.idle);
        let iron_idle = has_raw_idle(Resource::Iron);
        let forge_idle_iron = p.supply.iter().any(|r| {
            r.resource == Resource::Iron
                && r.idle
                && matches!(
                    r.user,
                    SupplyUser::Building {
                        building: BuildingKind::Forge,
                        ..
                    }
                )
        });
        let niter_idle = has_raw_idle(Resource::Niter);
        let coal_idle = has_raw_idle(Resource::Coal);
        let oil_idle = has_raw_idle(Resource::Oil);
        let silicon_idle = has_raw_idle(Resource::Silicon);
        let steel_idle = ts.steel_idle_unit + ts.steel_idle_siege > 0;
        let mun_idle = munitions_idle > 0;
        let mach_idle = ts.machines_idle > 0;

        if iron_idle {
            cc.turns_iron_idle += 1;
        }
        if forge_idle_iron {
            cc.turns_forge_idle_on_iron += 1;
        }
        if niter_idle {
            cc.turns_niter_idle += 1;
        }
        if coal_idle {
            cc.turns_coal_idle += 1;
        }
        if oil_idle {
            cc.turns_oil_idle += 1;
        }
        if silicon_idle {
            cc.turns_silicon_idle += 1;
        }
        if steel_idle {
            cc.turns_steel_idle += 1;
        }
        if mun_idle {
            cc.turns_munitions_idle += 1;
        }
        if mach_idle {
            cc.turns_machines_idle += 1;
        }
        if iron_idle || niter_idle || coal_idle || silicon_idle || steel_idle || mun_idle {
            cc.turns_any_competing_non_machines_shortage += 1;
        }
        if (summary.munitions_works_count >= 1 || p.techs.contains(&TechId::Rifling))
            && summary.munitions_spare_for_new <= 0
        {
            cc.turns_munitions_spare_nonpositive += 1;
        }

        for &c in &owned_cities {
            cc.all_cities_industrial_window.record(state, c.producing);
        }
        for &c in &working_factory_cities {
            cc.working_factory_cities.record(state, c.producing);
        }
        if at_war {
            cc.turns_at_war += 1;
        }
        if p.missions.values().any(|m| m.active) {
            cc.turns_with_active_mission += 1;
        }
        if p.tomb_work {
            cc.turns_with_tomb_work += 1;
        }
        if let Some(min_gold) = cheapest_unlocked_machine_buy_gold
            && p.gold < min_gold
        {
            cc.turns_below_cheapest_unlocked_machine_buy_gold += 1;
        }
        if unlocked_machines.contains(&UnitKind::EarlyTank)
            && owned_units.iter().any(|u| u.kind == UnitKind::Cavalry)
        {
            cc.turns_with_cavalry_when_early_tank_unlocked += 1;
        }
        if unlocked_machines.contains(&UnitKind::MechanisedInfantry)
            && owned_units.iter().any(|u| u.kind == UnitKind::Infantry)
        {
            cc.turns_with_infantry_when_mech_inf_unlocked += 1;
        }
    }

    // --- Milestone snapshots (bounded at 5 per seat) ---
    let make_snapshot = || SeatTurnSnapshot {
        turn,
        era: state.era_of(pid),
        gold: p.gold,
        cities: owned_cities.len() as u32,
        forge_working: ts.forge_working,
        forge_steel_diverted: ts.forge_steel_diverted,
        factory_built: ts.factory_built,
        factory_working: ts.factory_working,
        oil_known,
        oil_available: ts.oil_available_viewer,
        hidden_owned_oil_deposits,
        steel_supply: ts.steel_supply,
        steel_direct_units: ts.steel_direct_units,
        steel_direct_siege: ts.steel_direct_siege,
        steel_direct_siege_removable: ts.steel_direct_siege_removable,
        steel_reserved: ts.steel_reserved,
        machines_used_land: ts.machines_used_land,
        machines_used_air: ts.machines_used_air,
        machines_reserved_land: ts.machines_reserved_land,
        machines_reserved_air: ts.machines_reserved_air,
        steel_spare: ts.steel_spare,
        machines_new_cap: ts.machines_new_cap,
        machines_spare_for_new: ts.machines_spare_for_new,
        unlocked_machine_types: unlocked_machines.len() as u8,
        direct_train_legal,
        direct_buy_legal,
        direct_upgrade_legal,
        post_remove_siege_train_legal,
        post_remove_siege_buy_legal,
        post_remove_siege_upgrade_legal,
        at_war,
        partition_bucket,
    };
    if ts.factory_working >= 1
        && acc
            .data
            .milestone_snapshots
            .at_first_working_factory
            .is_none()
    {
        acc.data.milestone_snapshots.at_first_working_factory = Some(make_snapshot());
    }
    if knows_combustion && acc.data.milestone_snapshots.at_first_combustion.is_none() {
        acc.data.milestone_snapshots.at_first_combustion = Some(make_snapshot());
    }
    if ts.factory_working >= 1
        && ts.oil_available_viewer >= 1
        && acc
            .data
            .milestone_snapshots
            .at_first_working_factory_and_oil
            .is_none()
    {
        acc.data
            .milestone_snapshots
            .at_first_working_factory_and_oil = Some(make_snapshot());
    }
    if partition_bucket
        == PartitionBucket::OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeActionable
        && acc
            .data
            .milestone_snapshots
            .at_first_one_steel_short_removable_siege_actionable
            .is_none()
    {
        acc.data
            .milestone_snapshots
            .at_first_one_steel_short_removable_siege_actionable = Some(make_snapshot());
    }
    if ts.machines_used >= 1
        && acc
            .data
            .milestone_snapshots
            .at_first_machines_used_preturn
            .is_none()
    {
        acc.data.milestone_snapshots.at_first_machines_used_preturn = Some(make_snapshot());
    }

    // --- Actual submitted orders this turn ---
    observe_submitted_orders(
        acc,
        state,
        pid,
        turn,
        ts.factory_working >= 1,
        partition_bucket
            == PartitionBucket::OneSteelShortWithOilFactoryUnlockedAndRemovableSiegeActionable,
        seat_orders,
    );
    let _ = rules;
}

#[allow(clippy::too_many_arguments)]
fn classify_wf_city_train_status(
    ob: &mut OptionsAndBlockersSummary,
    state: &GameState,
    pid: PlayerId,
    city: &City,
    unlocked_machines: &[UnitKind],
    city_already_machine: bool,
    city_train_legal: bool,
    oil_known: bool,
    ts: &TurnSupply,
) {
    if city_already_machine {
        ob.wf_train_already_building_machine += 1;
        return;
    }
    if city_train_legal {
        ob.wf_train_net_new_legal_now += 1;
        return;
    }

    // Check whether ANY unlocked Machine unit passes non-resource `production_check` at this city.
    let eligible_for_prod: Vec<UnitKind> = unlocked_machines
        .iter()
        .copied()
        .filter(|&u| {
            economy::production_check::<economy::Blocked>(
                state,
                city,
                ProductionItem::Unit { unit: u },
                true,
            )
            .is_none()
        })
        .collect();
    if eligible_for_prod.is_empty() {
        ob.wf_train_blocked_city_or_pop_other += 1;
        return;
    }

    if !oil_known {
        ob.wf_train_blocked_oil_not_known += 1;
        return;
    }

    let steel_supply_after = ts.steel_supply
        + i32::from(
            city.producing == Some(industry::PLANT)
                && industry::city_has_working_forge(state, city),
        );
    let steel_reserved_after =
        ts.steel_reserved - i32::from(city.producing.is_some_and(industry::item_steel_need));
    // Keep signed Steel availability so deficits >= 2 are never collapsed to 1 by clamping at 0.
    let steel_avail_signed = steel_supply_after - ts.steel_direct_used - steel_reserved_after;
    let needed = ts.machines_used + ts.machines_reserved + 1;
    let factory_short = ts.factory_working < needed;
    let steel_gap = needed - steel_avail_signed;
    let oil_zero = ts.oil_available_viewer == 0;
    let oil_short = ts.oil_available_viewer < needed;
    let all_need_silicon = eligible_for_prod
        .iter()
        .all(|&u| industry::unit_direct_raw_need(u) == Some(Resource::Silicon));
    let silicon_short = all_need_silicon && silicon_start_blocked(state, city);
    let _ = pid;

    // Orthogonal (non-exclusive) flags so precedence order is never mistaken for single-cause.
    if oil_zero {
        ob.wf_train_blocked_orth_oil_zero += 1;
    } else if oil_short {
        ob.wf_train_blocked_orth_oil_saturated += 1;
    }
    if factory_short {
        ob.wf_train_blocked_orth_factory_cap += 1;
    }
    if steel_gap == 1 {
        ob.wf_train_blocked_orth_steel_short_by_1 += 1;
    } else if steel_gap >= 2 {
        ob.wf_train_blocked_orth_steel_short_by_2_plus += 1;
    }
    if silicon_short {
        ob.wf_train_blocked_orth_silicon_short += 1;
    }

    // Mutually exclusive primary blocker matching core `machines_shortage` precedence.
    if factory_short {
        ob.wf_train_blocked_factory_cap += 1;
    } else if steel_gap == 1 {
        ob.wf_train_blocked_steel_short_by_1 += 1;
    } else if steel_gap >= 2 {
        ob.wf_train_blocked_steel_short_by_2_plus += 1;
    } else if oil_zero {
        ob.wf_train_blocked_oil_short_zero += 1;
    } else if oil_short {
        ob.wf_train_blocked_oil_short_saturated += 1;
    } else if silicon_short {
        ob.wf_train_blocked_silicon_only += 1;
    } else {
        ob.wf_train_blocked_city_or_pop_other += 1;
    }
}

fn silicon_start_blocked(state: &GameState, city: &City) -> bool {
    // Use core `resources::start_check` on `CombatDrone` (which requires Silicon only, not Machines)
    // or direct Silicon supply check: check `resources::known_to` and spare Silicon cleanly.
    let p = state.player(city.owner);
    let rules = state.setup.rule_experiments;
    if !resources::known_to(rules, Resource::Silicon, &p.techs) {
        return true;
    }
    let supplied = resources::supplied(state, city.owner, Resource::Silicon);
    let in_use: i32 = state
        .units_of(city.owner)
        .filter(|u| industry::unit_direct_raw_need(u.kind) == Some(Resource::Silicon))
        .count() as i32
        + state
            .aircraft
            .iter()
            .filter(|a| {
                state
                    .cities
                    .get(&a.city)
                    .is_some_and(|c| c.owner == city.owner)
                    && industry::unit_direct_raw_need(a.kind) == Some(Resource::Silicon)
            })
            .count() as i32;
    let reserved: i32 = state
        .cities_of(city.owner)
        .filter(|c| c.id != city.id)
        .filter(|c| {
            matches!(
                c.producing,
                Some(ProductionItem::Unit { unit })
                    if industry::unit_direct_raw_need(unit) == Some(Resource::Silicon)
            )
        })
        .count() as i32;
    supplied - in_use - reserved < 1
}

fn classify_wf_city_buy_status(
    ob: &mut OptionsAndBlockersSummary,
    state: &GameState,
    pid: PlayerId,
    city: &City,
    unlocked_machines: &[UnitKind],
    city_buy_legal: bool,
    view: Option<&PlayerView>,
) {
    if city_buy_legal {
        ob.wf_buy_legal_now += 1;
        return;
    }
    let p = state.player(pid);
    if data::no_gold_rules(state.setup.rule_experiments.faction_rules_off, p.faction) {
        ob.wf_buy_blocked_no_gold_faction += 1;
        return;
    }
    if city.last_purchase_turn == Some(state.turn) {
        ob.wf_buy_blocked_already_bought += 1;
        return;
    }

    // Inspect each unlocked Machine unit's `BuyBlock` from `PlayerView` (when available) or core `buy_check`.
    let view_options = view.and_then(|v| {
        v.cities
            .iter()
            .find(|cv| cv.id == city.id)
            .and_then(|cv| cv.detail.as_ref())
            .map(|d| d.options.as_slice())
    });

    let mut any_gold_only = false;
    let mut any_resource_affordable = false;
    let mut any_resource_unaffordable = false;
    let mut any_no_spawn = false;
    let mut any_city_state = false;

    for &u in unlocked_machines {
        let item = ProductionItem::Unit { unit: u };
        let buy_cost = economy::buy_cost_for(state, city, item);
        let block = view_options
            .and_then(|opts| opts.iter().find(|o| o.item == item))
            .and_then(|o| o.buy_block)
            .or_else(|| {
                economy::buy_check::<economy::Blocked>(state, city, item, buy_cost).map(|(b, _)| b)
            });
        match block {
            Some(BuyBlock::NotEnoughGold) => any_gold_only = true,
            Some(BuyBlock::Resource) => {
                if buy_cost.is_some_and(|cost| p.gold >= cost) {
                    any_resource_affordable = true;
                } else {
                    any_resource_unaffordable = true;
                }
            }
            Some(BuyBlock::NoSpawnTile) => any_no_spawn = true,
            Some(BuyBlock::Resistance | BuyBlock::UnderThreat | BuyBlock::SettlerPopulation) => {
                any_city_state = true
            }
            _ => {}
        }
    }

    // Best-option precedence across unlocked Machine types in this city:
    // Gold-only > Resource+Affordable > Resource+Unaffordable > NoSpawn/Hangar > CityState/Pop > Other.
    if any_gold_only {
        ob.wf_buy_blocked_gold_only += 1;
    } else if any_resource_affordable {
        ob.wf_buy_blocked_resource_and_affordable += 1;
    } else if any_resource_unaffordable {
        ob.wf_buy_blocked_resource_and_unaffordable += 1;
    } else if any_no_spawn {
        ob.wf_buy_blocked_no_spawn_or_hangar_full += 1;
    } else if any_city_state {
        ob.wf_buy_blocked_city_state_or_threat_or_pop += 1;
    } else {
        ob.wf_buy_blocked_other += 1;
    }
}

fn observe_submitted_orders(
    acc: &mut SeatAccumulator,
    state: &GameState,
    pid: PlayerId,
    turn: u32,
    has_working_factory: bool,
    is_actionable_siege_turn: bool,
    seat_orders: &[Order],
) {
    if seat_orders.is_empty() {
        return;
    }
    let errors = validate_orders(state, pid, seat_orders);
    let rejected_indices: BTreeSet<usize> = errors.into_iter().map(|e| e.index).collect();

    let mut ordered_remove_siege = false;
    let mut ordered_machines_any = false;
    let mut ordered_forge_or_factory = false;
    let mut removed_siege_so_far: Vec<UnitId> = Vec::new();

    for (idx, order) in seat_orders.iter().enumerate() {
        let rejected = rejected_indices.contains(&idx);
        match *order {
            Order::SetProduction { city, item } => {
                record_train_order(
                    acc,
                    state,
                    city,
                    item,
                    turn,
                    has_working_factory,
                    rejected,
                    &mut ordered_machines_any,
                    &mut ordered_forge_or_factory,
                );
            }
            Order::SetProductionQueue { city, ref queue } => {
                if let Some(&head) = queue.first() {
                    record_train_order(
                        acc,
                        state,
                        city,
                        head,
                        turn,
                        has_working_factory,
                        rejected,
                        &mut ordered_machines_any,
                        &mut ordered_forge_or_factory,
                    );
                }
            }
            Order::BuyItem { city: _, item } => {
                let oc = &mut acc.data.orders_and_completions;
                match item {
                    ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
                        ordered_machines_any = true;
                        set_first(&mut acc.data.timing.first_machines_order_turn, turn);
                        set_first(&mut acc.data.timing.first_machines_buy_order_turn, turn);
                        if data::is_aircraft(unit) {
                            oc.machines_buy_orders_submitted_air += 1;
                        } else {
                            oc.machines_buy_orders_submitted_land += 1;
                        }
                        if rejected {
                            oc.machines_buy_orders_rejected += 1;
                        }
                    }
                    ProductionItem::Unit { unit } if industry::unit_steel_need(unit) => {
                        if acc.in_industrial_window {
                            oc.steel_unit_buy_orders_submitted_industrial_window += 1;
                        }
                        if has_working_factory {
                            oc.steel_unit_buy_orders_submitted_with_working_factory += 1;
                        }
                    }
                    ProductionItem::Building {
                        building: BuildingKind::Factory,
                    } => {
                        ordered_forge_or_factory = true;
                        oc.factory_buy_orders_submitted += 1;
                    }
                    ProductionItem::Building {
                        building: BuildingKind::Forge,
                    } => {
                        ordered_forge_or_factory = true;
                        oc.forge_buy_orders_submitted += 1;
                    }
                    ProductionItem::Improvement {
                        improvement: ImprovementKind::OilWell,
                        ..
                    } => {
                        oc.oil_well_buy_orders_submitted += 1;
                    }
                    _ => {}
                }
            }
            Order::UpgradeUnit { unit } => {
                if let Some(u) = state.units.get(&unit) {
                    let target_is_machines = if removed_siege_so_far.is_empty() {
                        legatum_core::rules::units::supplied_upgrade_plan(state, pid, u, |_| 0)
                            .is_some_and(|(to, _, _)| industry::unit_machines_need(to))
                    } else {
                        let mut proj = state.clone();
                        for &sid in &removed_siege_so_far {
                            if let Some(su) = proj.units.get_mut(&sid) {
                                su.siege = false;
                            }
                        }
                        proj.units.get(&unit).is_some_and(|up| {
                            legatum_core::rules::units::supplied_upgrade_plan(&proj, pid, up, |_| 0)
                                .is_some_and(|(to, _, _)| industry::unit_machines_need(to))
                        })
                    };
                    if target_is_machines {
                        ordered_machines_any = true;
                        set_first(&mut acc.data.timing.first_machines_order_turn, turn);
                        set_first(&mut acc.data.timing.first_machines_upgrade_order_turn, turn);
                        if industry::unit_machines_need(u.kind) {
                            acc.data
                                .orders_and_completions
                                .machines_upgrade_within_machines_orders_submitted += 1;
                        } else {
                            acc.data
                                .orders_and_completions
                                .machines_upgrade_from_non_machine_orders_submitted += 1;
                            if rejected {
                                acc.data
                                    .orders_and_completions
                                    .machines_upgrade_from_non_machine_orders_rejected += 1;
                            }
                        }
                    }
                }
            }
            Order::UpgradeAircraft { .. } => {
                acc.data
                    .orders_and_completions
                    .machines_upgrade_within_machines_orders_submitted += 1;
            }
            Order::RemoveSiege { unit } => {
                ordered_remove_siege = true;
                if !rejected {
                    removed_siege_so_far.push(unit);
                }
                set_first(&mut acc.data.timing.first_remove_siege_order_turn, turn);
                acc.data
                    .orders_and_completions
                    .remove_siege_orders_submitted += 1;
            }
            Order::UpgradeSiege { .. } => {
                acc.data
                    .orders_and_completions
                    .upgrade_siege_orders_submitted += 1;
            }
            Order::DisbandUnit { unit } => {
                if let Some(u) = state.units.get(&unit) {
                    if industry::unit_steel_need(u.kind) {
                        acc.data
                            .orders_and_completions
                            .disband_steel_unit_orders_submitted += 1;
                    }
                    if u.siege && data::SIEGE_USES_IRON {
                        acc.data
                            .orders_and_completions
                            .disband_siege_unit_orders_submitted += 1;
                    }
                    if industry::unit_machines_need(u.kind) {
                        acc.data
                            .orders_and_completions
                            .disband_machines_unit_orders_submitted += 1;
                    }
                } else if state.aircraft.iter().any(|a| a.id == unit) {
                    acc.data
                        .orders_and_completions
                        .disband_machines_unit_orders_submitted += 1;
                }
            }
            _ => {}
        }
    }

    if is_actionable_siege_turn {
        let sp = &mut acc.data.siege_shortage_partition;
        if ordered_remove_siege {
            sp.actionable_ordered_remove_siege += 1;
            if ordered_machines_any {
                sp.actionable_ordered_remove_siege_and_machines += 1;
            }
        }
        if ordered_forge_or_factory {
            sp.actionable_ordered_forge_or_factory += 1;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_train_order(
    acc: &mut SeatAccumulator,
    state: &GameState,
    city: CityId,
    item: ProductionItem,
    turn: u32,
    has_working_factory: bool,
    rejected: bool,
    ordered_machines_any: &mut bool,
    ordered_forge_or_factory: &mut bool,
) {
    let pre_producing = state.cities.get(&city).and_then(|c| c.producing);
    if pre_producing == Some(item) {
        return;
    }
    let oc = &mut acc.data.orders_and_completions;
    match item {
        ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
            *ordered_machines_any = true;
            set_first(&mut acc.data.timing.first_machines_order_turn, turn);
            set_first(&mut acc.data.timing.first_machines_train_order_turn, turn);
            if pre_producing.is_some_and(industry::item_machines_need) {
                oc.machines_train_swaps_ordered += 1;
            } else if data::is_aircraft(unit) {
                oc.machines_train_starts_ordered_air += 1;
            } else {
                oc.machines_train_starts_ordered_land += 1;
            }
            if rejected {
                oc.machines_train_orders_rejected += 1;
            }
        }
        ProductionItem::Unit { unit } if industry::unit_steel_need(unit) => {
            if acc.in_industrial_window {
                oc.steel_unit_train_starts_ordered_industrial_window += 1;
            }
            if has_working_factory {
                oc.steel_unit_train_starts_ordered_with_working_factory += 1;
            }
        }
        ProductionItem::Building {
            building: BuildingKind::Factory,
        } => {
            *ordered_forge_or_factory = true;
            oc.factory_train_starts_ordered += 1;
        }
        ProductionItem::Building {
            building: BuildingKind::Forge,
        } => {
            *ordered_forge_or_factory = true;
            oc.forge_train_starts_ordered += 1;
        }
        ProductionItem::Building {
            building: BuildingKind::HaberBoschPlant,
        } => {
            oc.haber_bosch_starts_ordered += 1;
        }
        ProductionItem::Improvement {
            improvement: ImprovementKind::OilWell,
            ..
        } => {
            oc.oil_well_starts_ordered += 1;
        }
        _ => {}
    }
}

fn verify_final_invariants(seat: &mut SeatMachinesSteel) {
    // 1. Oil regime partition sums to living_turns_observed.
    let oa = &seat.oil_availability;
    let oil_sum = oa.turns_oil_hidden_no_owned_deposit
        + oa.turns_oil_hidden_with_owned_deposit
        + oa.turns_oil_known_available
        + oa.turns_oil_known_unavailable_no_deposit_no_import
        + oa.turns_oil_known_unavailable_undelivered_import
        + oa.turns_oil_known_unavailable_levied
        + oa.turns_oil_known_unavailable_deposits_blocked_or_outpost
        + oa.turns_oil_known_unavailable_all_leased_out;
    let oil_known_check = oa.oil_known_turns
        + oa.turns_oil_hidden_no_owned_deposit
        + oa.turns_oil_hidden_with_owned_deposit;
    if oil_sum != seat.living_turns_observed || oil_known_check != seat.living_turns_observed {
        seat.invariants.oil_partition_mismatches += 1;
    }

    // 2. Siege/shortage partition & all sub-partitions sum accurately.
    let sp = &seat.siege_shortage_partition;
    let no_wf_sub = sp.no_factory_pre_industrialization
        + sp.no_factory_post_industrialization_not_built
        + sp.factory_built_but_nonworking;
    let sat_sub =
        sp.saturated_factory_only + sp.saturated_oil_only + sp.saturated_both_factory_and_oil;
    let act_sub = sp.actionable_train_and_buy
        + sp.actionable_train_only
        + sp.actionable_buy_only
        + sp.actionable_upgrade_only;
    let no_rem_sub =
        sp.no_removable_siege_has_nonremovable_siege_only + sp.no_removable_siege_zero_siege_at_all;
    let other_sub = sp.other_non_steel_blocked_by_silicon
        + sp.other_non_steel_blocked_by_all_factory_cities_busy_and_buy_blocked
        + sp.other_non_steel_blocked_by_other_city_or_pop_gate;
    let steel_sign_sum = seat
        .steel_and_machines
        .turns_with_steel_spare_positive_and_working_factory
        + seat
            .steel_and_machines
            .turns_with_steel_spare_zero_and_working_factory
        + seat
            .steel_and_machines
            .turns_with_steel_spare_negative_and_working_factory;
    if sp.top_level_sum() != seat.living_turns_observed
        || no_wf_sub != sp.no_working_factory
        || sat_sub != sp.has_working_factory_oil_unlocked_factory_or_oil_saturated
        || act_sub != sp.one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable
        || no_rem_sub != sp.one_steel_short_with_oil_factory_unlocked_no_removable_siege
        || other_sub != sp.other_non_steel_blocker
        || steel_sign_sum != seat.steel_and_machines.with_working_factory.turns
    {
        seat.invariants.siege_partition_mismatches += 1;
    }

    // 3. Active build histogram sums match city_turns.
    let cc = &seat.competing_context;
    if cc.all_cities_industrial_window.bucket_sum() != cc.all_cities_industrial_window.city_turns
        || cc.working_factory_cities.bucket_sum() != cc.working_factory_cities.city_turns
        || cc
            .working_factory_cities_on_actionable_siege_turns
            .bucket_sum()
            != cc
                .working_factory_cities_on_actionable_siege_turns
                .city_turns
    {
        seat.invariants.active_build_sum_mismatches += 1;
    }

    // 4. Working-Factory train & buy blocker histograms match denominator, and net-new train split matches.
    let ob = &seat.options_and_blockers;
    let wf_train_sum = ob.wf_train_already_building_machine
        + ob.wf_train_net_new_legal_now
        + ob.wf_train_blocked_oil_not_known
        + ob.wf_train_blocked_factory_cap
        + ob.wf_train_blocked_steel_short_by_1
        + ob.wf_train_blocked_steel_short_by_2_plus
        + ob.wf_train_blocked_oil_short_zero
        + ob.wf_train_blocked_oil_short_saturated
        + ob.wf_train_blocked_silicon_only
        + ob.wf_train_blocked_city_or_pop_other;
    let wf_buy_sum = ob.wf_buy_legal_now
        + ob.wf_buy_blocked_no_gold_faction
        + ob.wf_buy_blocked_already_bought
        + ob.wf_buy_blocked_city_state_or_threat_or_pop
        + ob.wf_buy_blocked_no_spawn_or_hangar_full
        + ob.wf_buy_blocked_resource_and_affordable
        + ob.wf_buy_blocked_resource_and_unaffordable
        + ob.wf_buy_blocked_gold_only
        + ob.wf_buy_blocked_other;
    if wf_train_sum != ob.working_factory_city_turns_with_unlocked_machine
        || wf_buy_sum != ob.working_factory_city_turns_with_unlocked_machine
        || ob.turns_train_net_new_legal_now
            != ob.turns_train_net_new_legal_with_spare_machines
                + ob.turns_train_net_new_legal_via_local_steel_replace_only
    {
        seat.invariants.option_blocker_sum_mismatches += 1;
    }

    // 5. Total new Machines acquisitions sum.
    let oc = &seat.orders_and_completions;
    let acq_sum = oc.machines_completed_production_land
        + oc.machines_completed_production_air
        + oc.machines_bought_land
        + oc.machines_bought_air
        + oc.machines_upgraded_from_steel_unit
        + oc.machines_upgraded_from_non_steel_unit;
    if acq_sum != oc.machines_total_new_acquisitions {
        seat.invariants.acquisition_sum_mismatches += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legatum_core::diplomacy::{ActiveResourceDeal, RelationState};
    use legatum_core::objectives::Levy;
    use legatum_core::state::{BattleRecord, Unit};
    use legatum_core::types::Terrain;
    use legatum_core::{Hex, resolve_turn};

    /// Build a 6-player random-all-factions setup using the standing #3919 protocol
    /// (`players = 6`, `random_all_factions = true`, never forcing or excluding any faction).
    fn six_player_random_setup(seed: u64) -> legatum_core::GameSetup {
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

        let setup = crate::runner::setup_for(seed, &opts);
        assert_eq!(setup.players.len(), 6);
        let distinct: BTreeSet<Faction> = setup.players.iter().map(|p| p.faction).collect();
        assert_eq!(
            distinct.len(),
            6,
            "seed {seed} must draw 6 distinct factions from Faction::ALL"
        );
        setup
    }

    /// Build a clean controlled synthetic world on top of a 6-player random-all-factions setup.
    fn synthetic_six_player_state(seed: u64) -> GameState {
        let setup = six_player_random_setup(seed);
        let mut s = legatum_core::new_game(&setup);
        let city_template = s
            .cities
            .values()
            .next()
            .expect("new_game creates capitals")
            .clone();
        s.units.clear();
        s.aircraft.clear();
        s.cities.clear();
        for t in &mut s.map.tiles {
            t.terrain = Terrain::Grassland;
            t.resource = None;
            t.owner = None;
            t.city = None;
            t.improved = false;
            t.terrain_improvement = None;
            t.pillaged = false;
            t.ruin = false;
            t.wonder = None;
            t.landmark = None;
            t.road = 0;
        }
        s.map.roaded = false;
        // Seat all 6 living capitals well apart on the 48x32 map.
        let positions = [
            Hex::from_offset(4, 4),
            Hex::from_offset(20, 4),
            Hex::from_offset(36, 4),
            Hex::from_offset(4, 20),
            Hex::from_offset(20, 20),
            Hex::from_offset(36, 20),
        ];
        for (i, pos) in positions.into_iter().enumerate() {
            let cid = CityId((i + 1) as u32);
            let owner = PlayerId(i as u8);
            let mut c = city_template.clone();
            c.id = cid;
            c.owner = owner;
            c.founder = owner;
            c.name = format!("City{}", i + 1);
            c.pos = pos;
            c.is_capital = true;
            c.original_capital = true;
            c.population = 5;
            c.resistance = 0;
            c.producing = None;
            c.production_queue.clear();
            c.buildings.clear();
            c.buildings.insert(BuildingKind::Workshop);
            s.cities.insert(cid, c);
            claim_radius_1(&mut s, cid, owner, pos);
            s.player_mut(owner).gold = 2000;
            // Mark whole map explored for clean synthetic visibility.
            for idx in 0..s.map.tiles.len() {
                s.player_mut(owner).explored.set(idx);
            }
        }
        s.next_city_id = 10;
        s.next_unit_id = 100;
        s
    }

    fn claim_radius_1(s: &mut GameState, cid: CityId, owner: PlayerId, center: Hex) {
        for idx in 0..s.map.tiles.len() {
            let h = s.map.hex_at(idx);
            if h.distance(center) <= 1 {
                s.map.tiles[idx].owner = Some(owner);
                s.map.tiles[idx].city = Some(cid);
            }
        }
    }

    fn add_unit(s: &mut GameState, owner: PlayerId, kind: UnitKind, pos: Hex) -> UnitId {
        let id = UnitId(s.next_unit_id);
        s.next_unit_id += 1;
        s.units.insert(
            id,
            Unit {
                id,
                owner,
                kind,
                pos,
                hp: 100,
                moves_left: data::unit_stats(kind).moves,
                goto: None,
                path: Vec::new(),
                path_stop_on_block: false,
                automation: None,
                standing_order: None,
                needs_orders: false,
                blocked_turns: 0,
                attack_target: None,
                siege: false,
                xp: 0,
                promotions: Vec::new(),
                name: None,
                record: BattleRecord::default(),
                fortify: 0,
                acted: false,
                created_turn: s.turn,
                attack_revealed_to: BTreeSet::new(),
                attack_revealed_turn: None,
            },
        );
        id
    }

    fn lay_road_between(s: &mut GameState, from: Hex, to: Hex) {
        let linked = legatum_core::roads::connect(&mut s.map, from, &[to]);
        assert!(linked >= 1, "road must connect {from:?} to {to:?}");
    }

    fn grant_techs_through_era(s: &mut GameState, pid: PlayerId, max_era: u8) {
        let p = s.player_mut(pid);
        for &tech in TechId::ALL.iter() {
            if legatum_core::eras::era_of_tech(tech) <= max_era {
                p.techs.insert(tech);
            }
        }
    }

    /// Pick a naturally drawn non-Inca seat (without modifying `setup.players`).
    fn first_gold_using_seat(s: &GameState) -> PlayerId {
        s.players
            .iter()
            .find(|p| !data::no_gold_rules(s.setup.rule_experiments.faction_rules_off, p.faction))
            .expect("6 distinct factions always include >=5 gold-using factions")
            .id
    }

    fn place_resource(
        s: &mut GameState,
        pos: Hex,
        owner: Option<PlayerId>,
        city: Option<CityId>,
        res: Resource,
        improved: bool,
    ) {
        let idx = s.map.index(pos).expect("in bounds");
        let t = &mut s.map.tiles[idx];
        t.owner = owner;
        t.city = city;
        t.resource = Some(res);
        t.improved = improved;
        t.pillaged = false;
    }

    fn set_relation(s: &mut GameState, a: PlayerId, b: PlayerId, state: RelationState) {
        let ta = s.team_of(a);
        let tb = s.team_of(b);
        if let Some(d) = s.diplomacy.as_mut()
            && let Some(rel) = d
                .relations
                .iter_mut()
                .find(|r| (r.a == ta && r.b == tb) || (r.a == tb && r.b == ta))
        {
            rel.state = state;
        }
    }

    fn set_war(s: &mut GameState, a: PlayerId, b: PlayerId) {
        set_relation(s, a, b, RelationState::War);
    }

    #[test]
    fn six_player_random_roster_gating_and_zero_gameplay_mutation() {
        let s = synthetic_six_player_state(60001);
        let no_ignore = [false; 8];

        // Enabled when industry + missions + deals + Hard seats exist.
        let obs = Observer::new(&s, None, &no_ignore).expect("observer active");
        assert_eq!(obs.seats.len(), 6);

        // Excludes a Proxy seat when present.
        let obs_proxy = Observer::new(&s, Some((2, 7)), &no_ignore).expect("observer active");
        assert_eq!(obs_proxy.seats.len(), 5);
        assert!(!obs_proxy.seats.contains_key(&2));

        // Disabled when Industry, missions, or deals is off.
        let mut s_no_ind = s.clone();
        s_no_ind.setup.rule_experiments.industry = false;
        assert!(Observer::new(&s_no_ind, None, &no_ignore).is_none());
        let mut s_no_mis = s.clone();
        s_no_mis.setup.rule_experiments.missions = false;
        assert!(Observer::new(&s_no_mis, None, &no_ignore).is_none());
        let mut s_no_deals = s.clone();
        s_no_deals.setup.deals = false;
        assert!(Observer::new(&s_no_deals, None, &no_ignore).is_none());

        // Zero gameplay mutation: hash with observer == hash without observer.
        let empty = BTreeMap::new();
        let (plain_next, _) = resolve_turn(&s, &empty);
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();
        let hash_before = s.hash();
        obs.observe_pre_step(&s, &empty);
        assert_eq!(s.hash(), hash_before);
        let (obs_next, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(s.turn, &obs_next, &ev);
        assert_eq!(obs_next.hash(), plain_next.hash());
        let tel = obs.finish();
        assert_eq!(tel.schema_version, SCHEMA_VERSION);
        assert_eq!(tel.rules_version, RULES_VERSION);
        assert_eq!(tel.players, 6);
        assert_eq!(tel.seats.len(), 6);
        for seat in tel.seats.values() {
            assert!(seat.invariants.all_zero());
            assert_eq!(seat.living_turns_observed, 1);
        }
    }

    #[test]
    fn oil_hidden_vs_available_vs_unavailable_regimes() {
        let s = synthetic_six_player_state(60002);
        let me = first_gold_using_seat(&s);
        let other = PlayerId((me.0 + 1) % 6);
        let friend = PlayerId((me.0 + 3) % 6);
        let my_city_id = CityId(u32::from(me.0) + 1);
        let my_pos = s.cities[&my_city_id].pos;
        let friend_city = CityId(u32::from(friend.0) + 1);
        let friend_pos = s.cities[&friend_city].pos;
        let oil_tile = Hex::from_offset(my_pos.to_offset().0 + 1, my_pos.to_offset().1);
        let no_ignore = [false; 8];
        let empty = BTreeMap::new();

        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: pre-Combustion, NO owned Oil deposit -> hidden_no_owned_deposit.
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s, &ev);

        // Turn 2: pre-Combustion, WITH an owned Oil deposit -> hidden_with_owned_deposit (NOT available!).
        place_resource(
            &mut s,
            oil_tile,
            Some(me),
            Some(my_city_id),
            Resource::Oil,
            false,
        );
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(2, &s, &ev);

        // Turn 3: Combustion known, remove deposit -> known_unavailable_no_deposit_no_import.
        s.player_mut(me).techs.insert(TechId::Combustion);
        let idx = s.map.index(oil_tile).unwrap();
        s.map.tiles[idx].resource = None;
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(3, &s, &ev);

        // Turn 4: Combustion known, no own Oil deposit, active Oil import from peaceful friend with NO road ->
        // known_unavailable_undelivered_import!
        set_relation(&mut s, me, friend, RelationState::Peace);
        s.player_mut(friend).techs.insert(TechId::Combustion);
        if let Some(d) = s.diplomacy.as_mut() {
            d.resource_deals.push(ActiveResourceDeal {
                from: friend,
                to: me,
                resource: Resource::Oil,
                amount: 1,
                turns_left: 20,
            });
        }
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(4, &s, &ev);
        if let Some(d) = s.diplomacy.as_mut() {
            d.resource_deals.clear();
        }

        // Turn 5: Combustion known, owned Oil deposit occupied by at-War enemy unit -> deposits_blocked_or_outpost.
        place_resource(
            &mut s,
            oil_tile,
            Some(me),
            Some(my_city_id),
            Resource::Oil,
            false,
        );
        set_war(&mut s, me, other);
        let blocker_unit = add_unit(&mut s, other, UnitKind::Spearman, oil_tile);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(5, &s, &ev);

        // Turn 6: Remove enemy blocker -> Oil is available!
        s.units.remove(&blocker_unit);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(6, &s, &ev);

        // Turn 7: Oil Levy active -> known_unavailable_levied.
        s.player_mut(me).levy = Some(Levy {
            resources: vec![Resource::Oil],
            until: s.turn + 10,
        });
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(7, &s, &ev);

        // Turn 8: Lift Levy, lease out all domestic Oil to peaceful road-connected friend -> known_unavailable_all_leased_out.
        s.player_mut(me).levy = None;
        lay_road_between(&mut s, my_pos, friend_pos);
        let domestic = resources::supplied_ignoring_levy(&s, me, Resource::Oil);
        assert!(domestic >= 2);
        if let Some(d) = s.diplomacy.as_mut() {
            d.resource_deals.push(ActiveResourceDeal {
                from: me,
                to: friend,
                resource: Resource::Oil,
                amount: domestic,
                turns_left: 20,
            });
        }
        assert_eq!(
            resources::supplied(&s, me, Resource::Oil),
            0,
            "all domestic Oil must be delivered out via the road-connected lease"
        );
        obs.observe_pre_step(&s, &empty);
        let (s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(8, &s, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        assert_eq!(seat.living_turns_observed, 8);
        assert_eq!(seat.oil_availability.turns_oil_hidden_no_owned_deposit, 1);
        assert_eq!(seat.oil_availability.turns_oil_hidden_with_owned_deposit, 1);
        assert_eq!(seat.oil_availability.max_hidden_owned_oil_deposits, 1);
        assert_eq!(
            seat.oil_availability
                .turns_oil_known_unavailable_no_deposit_no_import,
            1
        );
        assert_eq!(
            seat.oil_availability
                .turns_oil_known_unavailable_undelivered_import,
            1
        );
        assert_eq!(
            seat.oil_availability
                .turns_oil_known_unavailable_deposits_blocked_or_outpost,
            1
        );
        assert_eq!(seat.oil_availability.turns_oil_known_available, 1);
        assert_eq!(seat.oil_availability.turns_oil_known_unavailable_levied, 1);
        assert_eq!(
            seat.oil_availability
                .turns_oil_known_unavailable_all_leased_out,
            1
        );
        assert_eq!(seat.timing.first_combustion_preturn_turn, Some(3));
        assert_eq!(seat.timing.first_oil_available_preturn_turn, Some(6));
    }

    #[test]
    fn one_steel_short_removable_siege_actionable_vs_nonactionable_and_orders() {
        let mut s = synthetic_six_player_state(60003);
        let me = first_gold_using_seat(&s);
        let cid = CityId(u32::from(me.0) + 1);
        let cpos = s.cities[&cid].pos;
        let off = cpos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);
        let outside_tile = Hex::from_offset(off.0 + 4, off.1 + 4);

        // Industrial + Machine Age techs (Combustion + Automobile -> EarlyTank unlocked).
        grant_techs_through_era(&mut s, me, 5);
        s.player_mut(me).techs.insert(TechId::Combustion);
        s.player_mut(me).techs.insert(TechId::Automobile);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        {
            let c = s.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        // Add 1 Spearman with Siege inside own territory -> steel_supply = 1, steel_direct_siege = 1, steel_spare = 0.
        let siege_spear = add_unit(&mut s, me, UnitKind::Spearman, iron_tile);
        s.units.get_mut(&siege_spear).unwrap().siege = true;

        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Actionable Train + Buy via RemoveSiege (plenty of Gold, free spawn tile).
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s, &ev);

        // Turn 2: Gold = 0 -> Actionable Train-Only via RemoveSiege (Buy unaffordable!).
        s.player_mut(me).gold = 0;
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(2, &s, &ev);

        // Turn 3: Move Siege Spearman outside own territory -> non-removable Siege only!
        s.player_mut(me).gold = 2000;
        s.units.get_mut(&siege_spear).unwrap().pos = outside_tile;
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(3, &s, &ev);

        // Turn 4: Remove Siege, add 1 Howitzer (direct Steel user that does NOT upgrade into
        // Machines) -> 1 Steel short with ZERO Siege at all.
        s.units.get_mut(&siege_spear).unwrap().siege = false;
        let howitzer1 = add_unit(&mut s, me, UnitKind::Howitzer, oil_tile);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(4, &s, &ev);

        // Turn 5: Add a 2nd Howitzer -> 2 Steel short (steel_spare = -1).
        let howitzer2 = add_unit(&mut s, me, UnitKind::Howitzer, iron_tile);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(5, &s, &ev);

        // Turn 6: Future era with AutonomousSystems ONLY (no Robotics, no Silicon) + 1 removable Siege ->
        // aggregate looks 1 Steel short with Oil, working Factory, unlocked Machine type (AutonomousArmour)
        // and removable Siege, YET ZERO legal affordable options after RemoveSiege (Silicon blocks!).
        s.units.remove(&howitzer1);
        s.units.remove(&howitzer2);
        s.units.get_mut(&siege_spear).unwrap().pos = iron_tile;
        s.units.get_mut(&siege_spear).unwrap().siege = true;
        let mut s_silicon = synthetic_six_player_state(60003);
        s_silicon.turn = s.turn;
        s_silicon.player_mut(me).techs.insert(TechId::IronWorking);
        s_silicon
            .player_mut(me)
            .techs
            .insert(TechId::Industrialization);
        s_silicon.player_mut(me).techs.insert(TechId::Combustion);
        s_silicon
            .player_mut(me)
            .techs
            .insert(TechId::Semiconductors);
        s_silicon
            .player_mut(me)
            .techs
            .insert(TechId::AutonomousSystems);
        place_resource(
            &mut s_silicon,
            iron_tile,
            Some(me),
            Some(cid),
            Resource::Iron,
            true,
        );
        place_resource(
            &mut s_silicon,
            oil_tile,
            Some(me),
            Some(cid),
            Resource::Oil,
            true,
        );
        {
            let c = s_silicon.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        let sil_siege = add_unit(&mut s_silicon, me, UnitKind::Spearman, iron_tile);
        s_silicon.units.get_mut(&sil_siege).unwrap().siege = true;
        obs.observe_pre_step(&s_silicon, &empty);
        let (mut s_sil_next, ev) = resolve_turn(&s_silicon, &empty);
        obs.observe_post_step(6, &s_sil_next, &ev);

        // Turn 7: Same Silicon-blocked state, now remove the Siege so steel_spare == +1 (`machines_spare_for_new == 1`),
        // YET zero net-new train or buy legal -> bucket `other_non_steel_blocker` + anti-conflation counter!
        s_sil_next.units.get_mut(&sil_siege).unwrap().siege = false;
        obs.observe_pre_step(&s_sil_next, &empty);
        let (_, ev) = resolve_turn(&s_sil_next, &empty);
        obs.observe_post_step(7, &s_sil_next, &ev);

        // Turn 8: Back on the Machine-Age state (`s`), actually issue RemoveSiege + BuyItem(EarlyTank)!
        s.turn = 8;
        // Reset techs cleanly to Machine Age so EarlyTank is available and affordable.
        s.player_mut(me).techs.clear();
        grant_techs_through_era(&mut s, me, 4);
        s.player_mut(me).techs.insert(TechId::Combustion);
        s.player_mut(me).techs.insert(TechId::Automobile);
        s.player_mut(me).gold = 2000;
        let mut orders = BTreeMap::new();
        orders.insert(
            me,
            vec![
                Order::RemoveSiege { unit: siege_spear },
                Order::BuyItem {
                    city: cid,
                    item: ProductionItem::Unit {
                        unit: UnitKind::EarlyTank,
                    },
                },
            ],
        );
        assert!(
            validate_orders(&s, me, &orders[&me]).is_empty(),
            "RemoveSiege + BuyItem(EarlyTank) must pass core validation: {:?}",
            validate_orders(&s, me, &orders[&me])
        );
        obs.observe_pre_step(&s, &orders);
        let (s_after_buy, ev) = resolve_turn(&s, &orders);
        obs.observe_post_step(8, &s_after_buy, &ev);

        // Turn 9: Preturn now observes `machines_used == 1` (land) and Factory saturated!
        obs.observe_pre_step(&s_after_buy, &empty);
        let (s_end, ev) = resolve_turn(&s_after_buy, &empty);
        obs.observe_post_step(9, &s_end, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        assert_eq!(seat.living_turns_observed, 9);

        let sp = &seat.siege_shortage_partition;
        // Turns 1, 2, 8 were actionable 1-Steel-short with removable Siege.
        assert_eq!(
            sp.one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable,
            3
        );
        assert_eq!(sp.actionable_train_and_buy, 2); // Turns 1 & 8
        assert_eq!(sp.actionable_train_only, 1); // Turn 2 (gold = 0)
        assert_eq!(sp.actionable_ordered_remove_siege, 1); // Turn 8
        assert_eq!(sp.actionable_ordered_remove_siege_and_machines, 1); // Turn 8
        // Turn 3: non-removable Siege only. Turn 4: zero Siege at all.
        assert_eq!(
            sp.one_steel_short_with_oil_factory_unlocked_no_removable_siege,
            2
        );
        assert_eq!(sp.no_removable_siege_has_nonremovable_siege_only, 1);
        assert_eq!(sp.no_removable_siege_zero_siege_at_all, 1);
        // Turn 5: 2 Howitzers -> steel_spare = -1 (2 Steel short; never collapsed to 1-short!).
        assert_eq!(sp.steel_short_by_two_or_more, 1);
        assert_eq!(
            seat.options_and_blockers
                .wf_train_blocked_steel_short_by_2_plus,
            1
        );
        assert_eq!(
            seat.options_and_blockers.wf_train_blocked_steel_short_by_1,
            6 // Turns 1, 2, 3, 4, 6 (with orthogonal Silicon), 8
        );
        assert_eq!(
            seat.options_and_blockers
                .wf_train_blocked_orth_silicon_short,
            2 // Turns 6 and 7
        );
        // Turn 6: 1 Steel short + removable Siege, YET Silicon blocks all options -> NOT actionable!
        assert_eq!(
            sp.one_steel_short_with_oil_factory_unlocked_and_removable_siege_no_legal_affordable_option,
            1
        );
        // Turn 7: steel_spare == +1 (`machines_spare_for_new == 1`), YET Silicon blocks -> other_non_steel_blocker + anti-conflation!
        assert_eq!(sp.other_non_steel_blocker, 1);
        assert_eq!(sp.other_non_steel_blocked_by_silicon, 1);
        assert_eq!(
            seat.options_and_blockers
                .turns_aggregate_machines_spare_pos_but_no_net_new_train_or_buy,
            1
        );
        // Turn 9: 1 working Factory, 1 EarlyTank active -> Factory saturated!
        assert_eq!(
            sp.has_working_factory_oil_unlocked_factory_or_oil_saturated,
            1
        );
        assert_eq!(sp.saturated_factory_only, 1);

        // Actual orders & completions:
        assert_eq!(seat.orders_and_completions.remove_siege_orders_submitted, 1);
        assert_eq!(seat.orders_and_completions.remove_siege_orders_succeeded, 1);
        assert_eq!(
            seat.orders_and_completions
                .machines_buy_orders_submitted_land,
            1
        );
        assert_eq!(seat.orders_and_completions.machines_bought_land, 1);
        assert_eq!(
            seat.orders_and_completions.machines_total_new_acquisitions,
            1
        );
        assert_eq!(seat.timing.first_working_factory_preturn_turn, Some(1));
        assert_eq!(
            seat.timing
                .first_one_steel_short_removable_siege_actionable_turn,
            Some(1)
        );
        assert_eq!(seat.timing.first_machines_order_turn, Some(8));
        assert_eq!(seat.timing.first_machines_acquired_event_turn, Some(8));
        assert_eq!(
            seat.timing.first_machines_acquired_source,
            Some(MachineAcquisitionSource::Bought)
        );
        assert_eq!(seat.timing.first_machines_used_preturn_turn, Some(9));
        assert!(
            seat.milestone_snapshots
                .at_first_one_steel_short_removable_siege_actionable
                .is_some()
        );
        assert!(
            seat.milestone_snapshots
                .at_first_machines_used_preturn
                .is_some()
        );
    }

    #[test]
    fn local_steel_replace_and_cavalry_atomic_upgrade_not_misclassified_as_siege_blocked() {
        let mut s = synthetic_six_player_state(60004);
        let me = first_gold_using_seat(&s);
        let cid = CityId(u32::from(me.0) + 1);
        let cpos = s.cities[&cid].pos;
        let off = cpos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);

        grant_techs_through_era(&mut s, me, 4);
        s.player_mut(me).techs.insert(TechId::Combustion);
        s.player_mut(me).techs.insert(TechId::Automobile);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        {
            let c = s.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
            // City 1 itself is producing Cavalry (direct Steel reservation): steel_spare == 0,
            // YET SetProduction(EarlyTank) at City 1 releases that local Steel reservation directly!
            c.producing = Some(ProductionItem::Unit {
                unit: UnitKind::Cavalry,
            });
        }
        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Local Steel reservation in working-Factory city -> direct option legal!
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s, &ev);

        // Turn 2: Clear city production, add 1 Cavalry in own territory -> steel_spare == 0,
        // YET Cavalry -> EarlyTank atomically reuses Steel! Direct upgrade legal!
        s.cities.get_mut(&cid).unwrap().producing = None;
        let cav = add_unit(&mut s, me, UnitKind::Cavalry, iron_tile);
        let mut upg_orders = BTreeMap::new();
        upg_orders.insert(me, vec![Order::UpgradeUnit { unit: cav }]);
        obs.observe_pre_step(&s, &upg_orders);
        let (s_after, ev) = resolve_turn(&s, &upg_orders);
        obs.observe_post_step(2, &s_after, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        let sp = &seat.siege_shortage_partition;
        assert_eq!(sp.has_working_factory_oil_unlocked_direct_option_legal, 2);
        assert_eq!(sp.direct_legal_train, 1);
        assert_eq!(sp.direct_legal_upgrade, 1);
        assert_eq!(
            sp.direct_legal_only_via_local_steel_replace_or_atomic_upgrade,
            2
        );
        assert_eq!(
            sp.one_steel_short_with_oil_factory_unlocked_and_removable_siege_actionable,
            0
        );
        assert_eq!(
            seat.options_and_blockers
                .turns_train_net_new_legal_via_local_steel_replace_only,
            1
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_upgraded_from_steel_unit,
            1
        );
        assert_eq!(
            seat.timing.first_machines_acquired_source,
            Some(MachineAcquisitionSource::UpgradedFromSteel)
        );
    }

    #[test]
    fn determinism_and_serde_roundtrip() {
        let s = synthetic_six_player_state(60005);
        let no_ignore = [false; 8];
        let empty = BTreeMap::new();

        let run_once = || {
            let mut cur = s.clone();
            let mut obs = Observer::new(&cur, None, &no_ignore).unwrap();
            for t in 1..=3 {
                obs.observe_pre_step(&cur, &empty);
                let (next, ev) = resolve_turn(&cur, &empty);
                obs.observe_post_step(t, &next, &ev);
                cur = next;
            }
            obs.finish()
        };

        let a = run_once();
        let b = run_once();
        assert_eq!(a, b);
        let json = serde_json::to_string(&a).expect("serialize");
        let parsed: MachinesSteelTelemetry = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, a);
        for seat in parsed.seats.values() {
            assert!(seat.invariants.all_zero());
        }
    }
}
