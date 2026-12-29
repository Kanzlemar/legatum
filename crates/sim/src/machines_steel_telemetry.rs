//! Read-only Machines & Steel allocation diagnostic (#3894).
//!
//! Strictly observational: reads preturn `GameState`, each observed living Hard seat's
//! own `PlayerView` (`ViewDetail::Decisions`, via an observer-local `ViewCache` when Oil
//! is known), submitted `Order`s, core `validate_orders`, and post-step `Event`s.
//! Never mutates `GameState`, orders, RNG, saves, hashes, or AI memory.
//!
//! Interpretive notes:
//! - "Legal" means the tested order(s) pass `legatum_core::validate_orders` on their own
//!   against the preturn state; it does not model interactions with other orders that turn
//!   or simultaneous turn resolution.
//! - On unmodified rules-186 `crates/ai`, there is no AI code that emits `Order::RemoveSiege`,
//!   so `remove_siege_orders_*` and `actionable_*_remove_siege*` counters are expected to be 0
//!   by construction and must NOT be interpreted as Hard declining `RemoveSiege`.
//! - Resolved `Event::UnitUpgraded` counts are ground truth for completed Machines upgrades;
//!   submitted upgrade order counters use preturn intra-player projection and are explicitly
//!   labeled `*_preturn_proj`, with any per-turn disagreement counted in
//!   `turns_submitted_vs_resolved_machines_upgrade_mismatch`.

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

pub const SCHEMA_VERSION: u32 = 2;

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

/// How a seat first acquired or was first observed holding a Machines-using unit/aircraft.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MachineAcquisitionSource {
    Trained,
    Bought,
    UpgradedFromSteel,
    UpgradedFromOther,
    PreExistingOrOther,
}

/// Mutually exclusive 11-bucket seat-turn classification of Machines readiness and Steel/Siege
/// blockage. Bucket 7 (`OneRemoveSiegeActionable`) is defined strictly by core `validate_orders`
/// after one `RemoveSiege` and is evaluated BEFORE the aggregate `steel_spare` split (buckets 8–11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartitionBucket {
    NoWorkingFactory,
    HasWorkingFactoryNoOilKnown,
    HasWorkingFactoryOilKnownZeroAvailable,
    HasWorkingFactoryAndOilNoUnlockedMachine,
    HasWorkingFactoryOilUnlockedDirectOptionLegal,
    HasWorkingFactoryOilUnlockedFactoryOrOilSaturated,
    OneRemoveSiegeActionable,
    OneSteelShortWithRemovableSiegeNoLegalAffordableOption,
    OneSteelShortNoRemovableSiege,
    SteelSpareNegativeNotUnlockedByOneRemoveSiege,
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
    pub first_one_remove_siege_actionable_turn: Option<u32>,
    pub first_machines_reserved_preturn_turn: Option<u32>,
    pub first_machines_used_preturn_turn: Option<u32>,
    pub first_machines_covered_preturn_turn: Option<u32>,
    pub first_factory_completed_or_bought_turn: Option<u32>,
    /// First turn with an accepted net-new Machines order (explicit train start, buy, or
    /// non-Machine -> Machine upgrade; excludes rejected orders and Machines-to-Machines swaps/upgrades).
    pub first_machines_net_new_accepted_order_turn: Option<u32>,
    /// First turn with any raw submitted net-new Machines order intention (even if rejected).
    pub first_machines_raw_submitted_order_turn: Option<u32>,
    pub first_machines_train_accepted_order_turn: Option<u32>,
    pub first_machines_buy_accepted_order_turn: Option<u32>,
    pub first_machines_upgrade_accepted_order_turn: Option<u32>,
    /// Expected `None` on unmodified rules-186 `crates/ai` (no AI `RemoveSiege` emitter).
    pub first_remove_siege_accepted_order_turn: Option<u32>,
    /// First resolved turn with an explicit Machines acquisition event (`ProductionCompleted`,
    /// `ItemBought`, or non-Machine `UnitUpgraded`).
    pub first_machines_acquired_event_turn: Option<u32>,
    /// Source of `first_machines_acquired_event_turn` (never `PreExistingOrOther`; sticky once set).
    pub first_machines_acquired_event_source: Option<MachineAcquisitionSource>,
    /// Sticky first observed source of any Machines unit (set once by whichever occurs first:
    /// an acquisition event or a preturn `machines_used >= 1` as `PreExistingOrOther`; never overwritten).
    pub first_machines_source_sticky: Option<MachineAcquisitionSource>,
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
    /// Covered and idle (unsupplied) active users.
    pub sum_steel_idle_unit: i64,
    pub sum_steel_idle_siege: i64,
    pub sum_machines_covered: i64,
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
        self.sum_machines_covered += i64::from(s.machines_covered);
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
    /// Mutually exclusive split of `with_working_factory.turns` by sign of aggregate `steel_spare`:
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

/// Core-validated eligible training/buy/upgrade options vs resource & non-resource blockers,
/// plus explicit aggregate-vs-local/order-vs-event disagreement counters.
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
    /// Disagreement: aggregate `machines_spare_for_new >= 1`, yet zero net-new train or buy
    /// options pass `validate_orders` (prevents equating aggregate capacity with actionable options).
    pub turns_aggregate_machines_spare_pos_but_no_net_new_train_or_buy: u32,
    /// Disagreement: at least one working-Factory city has local post-replacement `steel_gap == 1`
    /// while empire-wide aggregate `steel_spare < 0` (e.g. city building Cavalry or Haber-Bosch Plant).
    pub turns_city_steel_gap_1_while_aggregate_steel_spare_negative: u32,
    /// Disagreement: resolved non-Machine -> Machine `Event::UnitUpgraded` count differed from
    /// accepted preturn-projected non-Machine -> Machine `Order::UpgradeUnit` count on that turn.
    pub turns_submitted_vs_resolved_machines_upgrade_mismatch: u32,
    pub turns_already_building_machines: u32,

    /// Working-Factory city-turns on turns where >=1 Machine type is unlocked:
    pub working_factory_city_turns_with_unlocked_machine: u32,

    /// Mutually exclusive best-train status per working-Factory city-turn
    /// (sums to `working_factory_city_turns_with_unlocked_machine`; fixed core precedence, not causal):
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

/// Mutually exclusive, exhaustive 11-bucket partition of ALL `living_turns_observed`.
/// Bucket 7 (`one_remove_siege_actionable`) is defined strictly by core validation after one
/// `RemoveSiege` and checked BEFORE the aggregate `steel_spare` split (buckets 8–11).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiegeShortagePartition {
    /// Bucket 1: `factory_working == 0`.
    pub no_working_factory: u32,
    pub no_factory_pre_industrialization: u32,
    pub no_factory_post_industrialization_not_built: u32,
    pub factory_built_but_nonworking: u32,

    /// Bucket 2: `factory_working >= 1 && !oil_known`.
    pub has_working_factory_no_oil_known: u32,
    pub has_working_factory_no_oil_known_with_hidden_owned_oil: u32,

    /// Bucket 3: `factory_working >= 1 && oil_known && oil_available_viewer == 0`.
    pub has_working_factory_oil_known_zero_available: u32,

    /// Bucket 4: `factory_working >= 1 && oil_available_viewer >= 1 && unlocked_machine_types == 0`.
    pub has_working_factory_and_oil_no_unlocked_machine: u32,

    /// Bucket 5: direct net-new train, buy, or upgrade-to-Machines option ALREADY legal without `RemoveSiege`.
    pub has_working_factory_oil_unlocked_direct_option_legal: u32,
    pub direct_legal_train: u32,
    pub direct_legal_buy: u32,
    pub direct_legal_upgrade: u32,
    pub direct_legal_only_via_local_steel_replace_or_atomic_upgrade: u32,

    /// Bucket 6: Factory slots or available Oil already saturated by `machines_used + machines_reserved`.
    pub has_working_factory_oil_unlocked_factory_or_oil_saturated: u32,
    pub saturated_factory_only: u32,
    pub saturated_oil_only: u32,
    pub saturated_both_factory_and_oil: u32,

    /// Bucket 7: spare Factory & Oil, unlocked Machine type, no direct legal option, at least 1
    /// core-validated removable Siege, and core `validate_orders([RemoveSiege, action])` confirms
    /// at least 1 legal, affordable net-new train / buy / upgrade-to-Machines option (checked
    /// regardless of aggregate `steel_spare`, capturing local Steel build replacement and atomic
    /// Steel unit upgrades when aggregate `steel_spare < 0`).
    pub one_remove_siege_actionable: u32,
    /// Mutually exclusive split of Bucket 7 by sign of aggregate `steel_spare`:
    pub actionable_with_steel_spare_negative: u32,
    pub actionable_with_steel_spare_zero: u32,
    pub actionable_with_steel_spare_positive: u32,
    /// Three independent (non-exclusive) legal option flags on Bucket 7 turns:
    pub actionable_train_legal: u32,
    pub actionable_buy_legal: u32,
    pub actionable_upgrade_legal: u32,
    /// All 7 mutually exclusive non-empty `(train, buy, upgrade)` combinations summing to Bucket 7:
    pub actionable_combo_train_only: u32,
    pub actionable_combo_buy_only: u32,
    pub actionable_combo_upgrade_only: u32,
    pub actionable_combo_train_and_buy_only: u32,
    pub actionable_combo_train_and_upgrade_only: u32,
    pub actionable_combo_buy_and_upgrade_only: u32,
    pub actionable_combo_train_buy_and_upgrade: u32,
    /// Observational / correlational flags on Bucket 7 turns (explicitly non-causal):
    pub actionable_with_zero_machines_used: u32,
    pub actionable_with_zero_machines_used_and_reserved: u32,
    pub actionable_with_other_city_steel_reservation: u32,
    pub actionable_with_non_siege_steel_unit: u32,
    pub actionable_with_all_removable_siege_on_steel_units: u32,
    pub actionable_while_at_war: u32,
    /// Accepted vs raw submitted order flags on Bucket 7 turns (excluding Machines-to-Machines swaps/upgrades).
    /// Note: `RemoveSiege` counts are expected 0 by construction on unmodified rules-186 `crates/ai`.
    pub actionable_accepted_remove_siege: u32,
    pub actionable_accepted_remove_siege_and_net_new_machines: u32,
    pub actionable_raw_submitted_remove_siege: u32,
    pub actionable_raw_submitted_remove_siege_and_net_new_machines: u32,
    pub actionable_accepted_forge_or_factory: u32,
    pub actionable_raw_submitted_forge_or_factory: u32,

    /// Bucket 8: aggregate `steel_spare == 0`, spare Factory & Oil, unlocked Machine type,
    /// at least 1 removable Siege, YET `validate_orders([RemoveSiege, action])` finds ZERO legal,
    /// affordable net-new train / buy / upgrade options.
    pub one_steel_short_with_removable_siege_no_legal_affordable_option: u32,

    /// Bucket 9: aggregate `steel_spare == 0`, spare Factory & Oil, unlocked Machine type,
    /// ZERO removable Siege units.
    pub one_steel_short_no_removable_siege: u32,
    pub no_removable_siege_has_nonremovable_siege_only: u32,
    pub no_removable_siege_zero_siege_at_all: u32,

    /// Bucket 10: aggregate `steel_spare < 0` AND NOT unlocked by any single `RemoveSiege`
    /// (turns with `steel_spare < 0` that ARE unlocked by 1 `RemoveSiege` land in Bucket 7).
    pub steel_spare_negative_not_unlocked_by_one_remove_siege: u32,
    pub steel_spare_negative_has_removable_siege: u32,
    pub steel_spare_negative_no_removable_siege: u32,
    /// Observational: `removable_siege >= 1 - steel_spare` (multi-Siege removal could reach spare >= 1).
    pub steel_spare_negative_removable_siege_ge_deficit_plus_one: u32,

    /// Bucket 11: aggregate `steel_spare > 0` (`machines_spare_for_new >= 1`), yet zero direct
    /// legal options and zero options unlocked by 1 `RemoveSiege`.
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
            + self.one_remove_siege_actionable
            + self.one_steel_short_with_removable_siege_no_legal_affordable_option
            + self.one_steel_short_no_removable_siege
            + self.steel_spare_negative_not_unlocked_by_one_remove_siege
            + self.other_non_steel_blocker
    }
}

/// Actual submitted orders (split accepted vs rejected; explicit orders vs auto-queue starts)
/// and resolved completions/events across the game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrdersAndCompletionsSummary {
    /// Explicit `SetProduction` / `SetProductionQueue` head net-new Machines starts (accepted vs rejected).
    pub machines_train_explicit_starts_accepted_land: u32,
    pub machines_train_explicit_starts_accepted_air: u32,
    pub machines_train_explicit_starts_rejected_land: u32,
    pub machines_train_explicit_starts_rejected_air: u32,
    /// Automatic production-queue pops into a Machines build observed in post-step resolution
    /// (requires pre-owned non-transferred city, new start or exact-item completion for repeat
    /// same unit, and `eff_queue_count > post_queue_count`). Note: never add explicit starts and
    /// queue auto-starts together as distinct builds (a paused/deferred build re-popped from the
    /// queue can count again); scripted AI submits empty queues and missions only auto-build for
    /// human seats, so expect ~0 on Hard AI runs.
    pub machines_train_queue_auto_starts_resolved_land: u32,
    pub machines_train_queue_auto_starts_resolved_air: u32,
    /// Switching an already-Machines build to a different Machines unit (excluded from net-new starts).
    pub machines_train_swaps_accepted: u32,
    pub machines_train_swaps_rejected: u32,

    /// Explicit `BuyItem` Machines orders (accepted vs rejected).
    pub machines_buy_orders_accepted_land: u32,
    pub machines_buy_orders_accepted_air: u32,
    pub machines_buy_orders_rejected_land: u32,
    pub machines_buy_orders_rejected_air: u32,

    /// Submitted `Order::UpgradeUnit` / `Order::UpgradeAircraft` classified via intra-player preturn
    /// projection (includes earlier accepted `RemoveSiege`, `UpgradeSiege`, `DisbandUnit`, and
    /// `UpgradeUnit`). Trust resolved `machines_upgraded_*` events below as ground truth.
    pub machines_upgrade_from_non_machine_orders_accepted_preturn_proj: u32,
    pub machines_upgrade_from_non_machine_orders_rejected_preturn_proj: u32,
    pub machines_upgrade_within_machines_orders_accepted_preturn_proj: u32,
    pub machines_upgrade_within_machines_orders_rejected_preturn_proj: u32,

    /// `Order::RemoveSiege` counts (expected 0 by construction on unmodified rules-186 `crates/ai`).
    pub remove_siege_orders_accepted: u32,
    pub remove_siege_orders_rejected: u32,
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

    /// Ground-truth resolved acquisitions from core `Event`s (`ItemBought` deduplicated against `ProductionCompleted`).
    pub machines_completed_production_land: u32,
    pub machines_completed_production_air: u32,
    pub machines_bought_land: u32,
    pub machines_bought_air: u32,
    pub machines_upgraded_from_steel_unit: u32,
    pub machines_upgraded_from_non_steel_unit: u32,
    pub machines_upgraded_within_machines: u32,
    /// Invariant: sum of completed (land+air) + bought (land+air) + upgraded from steel + upgraded from non-steel.
    pub machines_total_new_acquisitions: u32,

    /// Core shortage change events (fire when idle count changes; supply may update multiple times
    /// per turn, so these are NOT shortage turns; see `competing_context.turns_*_idle` for preturn
    /// shortage turns, and `turns_with_*_shortage_change_event` for deduplicated resolved turns).
    pub machines_shortage_change_events_emitted: u32,
    pub turns_with_machines_shortage_change_event: u32,
    pub steel_shortage_change_events_emitted: u32,
    pub turns_with_steel_shortage_change_event: u32,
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
    pub at_first_one_remove_siege_actionable: Option<SeatTurnSnapshot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_first_machines_used_preturn: Option<SeatTurnSnapshot>,
}

/// Runtime accounting invariant self-checks (all 14 counters must equal 0).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountingInvariants {
    pub steel_direct_decomp_mismatches: u32,
    pub siege_removability_mismatches: u32,
    pub forge_steel_supply_mismatches: u32,
    pub machines_decomp_mismatches: u32,
    pub capacity_identity_mismatches: u32,
    /// Checks `machines_covered + machines_idle == machines_used` on every observed preturn.
    pub machines_coverage_identity_mismatches: u32,
    pub machines_idle_bottleneck_mismatches: u32,
    pub oil_partition_mismatches: u32,
    pub siege_partition_mismatches: u32,
    /// Checks Bucket 7 7-combo sum, 3-sign `steel_spare` sum, 3 independent train/buy/upgrade
    /// cross-checks, and Bucket 10 removable/no-removable split.
    pub actionable_subpartition_mismatches: u32,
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
            && self.machines_coverage_identity_mismatches == 0
            && self.machines_idle_bottleneck_mismatches == 0
            && self.oil_partition_mismatches == 0
            && self.siege_partition_mismatches == 0
            && self.actionable_subpartition_mismatches == 0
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
    /// Pre-step city `producing` items (used to detect automatic queue starts into Machines).
    pre_city_producing: BTreeMap<CityId, Option<ProductionItem>>,
    /// Effective pre-resolution `production_queue` per owned city (starts from preturn queue;
    /// updated by accepted `Order::SetProductionQueue` orders on that turn).
    effective_city_queues: BTreeMap<CityId, Vec<ProductionItem>>,
    /// Cities that received an accepted explicit `SetProduction`/`SetProductionQueue` order setting a Machines head this turn.
    explicit_machines_train_cities_this_turn: BTreeMap<CityId, UnitKind>,
    /// Accepted preturn-projected non-Machine -> Machine `UpgradeUnit` count this turn (for disagreement check).
    accepted_non_machine_upgrades_this_turn: u32,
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
                    pre_city_producing: BTreeMap::new(),
                    effective_city_queues: BTreeMap::new(),
                    explicit_machines_train_cities_this_turn: BTreeMap::new(),
                    accepted_non_machine_upgrades_this_turn: 0,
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
        let mut resolved_non_machine_upgrades_by_seat: BTreeMap<u8, u32> = BTreeMap::new();
        let mut machines_shortage_event_seats: BTreeSet<u8> = BTreeSet::new();
        let mut steel_shortage_event_seats: BTreeSet<u8> = BTreeSet::new();
        let mut completed_production_items: BTreeSet<(PlayerId, CityId, ProductionItem)> =
            BTreeSet::new();
        let mut transferred_cities: BTreeSet<CityId> = BTreeSet::new();

        for event in events {
            match *event {
                Event::CityCaptured { city, .. } | Event::CityBought { city, .. } => {
                    transferred_cities.insert(city);
                }
                Event::ProductionCompleted { city, owner, item } => {
                    if let Some(rem) = bought_this_turn.get_mut(&(city, owner, item))
                        && *rem > 0
                    {
                        *rem -= 1;
                        continue;
                    }
                    completed_production_items.insert((owner, city, item));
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
                                *resolved_non_machine_upgrades_by_seat
                                    .entry(owner.0)
                                    .or_insert(0) += 1;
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
                                *resolved_non_machine_upgrades_by_seat
                                    .entry(owner.0)
                                    .or_insert(0) += 1;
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
                            .machines_shortage_change_events_emitted += 1;
                        machines_shortage_event_seats.insert(player.0);
                    }
                }
                Event::SteelShortage { player, idle, .. } if idle > 0 => {
                    if let Some(acc) = self.seats.get_mut(&player.0) {
                        acc.data
                            .orders_and_completions
                            .steel_shortage_change_events_emitted += 1;
                        steel_shortage_event_seats.insert(player.0);
                    }
                }
                _ => {}
            }
        }

        for seat in machines_shortage_event_seats {
            if let Some(acc) = self.seats.get_mut(&seat) {
                acc.data
                    .orders_and_completions
                    .turns_with_machines_shortage_change_event += 1;
            }
        }
        for seat in steel_shortage_event_seats {
            if let Some(acc) = self.seats.get_mut(&seat) {
                acc.data
                    .orders_and_completions
                    .turns_with_steel_shortage_change_event += 1;
            }
        }

        // Post-step checks per observed seat:
        // 1. One-time consume of per-turn transient state (`std::mem::take`) so an eliminated
        //    seat (skipped by future `observe_pre_step` calls) is checked once on its elimination
        //    turn and never leaks stale per-turn counts into subsequent dead turns.
        // 2. Factories acquired via non-build/buy sources (MissionReward, Capture, BuyCity).
        // 3. Automatic production-queue pops into a Machines build (strictly requires pre-owned,
        //    non-transferred city, no explicit Machines order for that item, new start or exact-item
        //    production completion for repeat-same-unit, AND strictly fewer copies of that item in
        //    post-step `production_queue` than in `effective_city_queues`).
        for (&seat, acc) in &mut self.seats {
            let pid = PlayerId(seat);
            let accepted_upgrades =
                std::mem::take(&mut acc.accepted_non_machine_upgrades_this_turn);
            let pre_factory_cities = std::mem::take(&mut acc.pre_factory_cities);
            let pre_city_producing = std::mem::take(&mut acc.pre_city_producing);
            let effective_city_queues = std::mem::take(&mut acc.effective_city_queues);
            let explicit_machines_train_cities =
                std::mem::take(&mut acc.explicit_machines_train_cities_this_turn);
            let completed_or_bought_factory_cities =
                std::mem::take(&mut acc.completed_or_bought_factory_cities_this_turn);
            acc.pre_unit_kinds.clear();

            let resolved_upgrades = resolved_non_machine_upgrades_by_seat
                .get(&seat)
                .copied()
                .unwrap_or(0);
            if accepted_upgrades != resolved_upgrades {
                acc.data
                    .options_and_blockers
                    .turns_submitted_vs_resolved_machines_upgrade_mismatch += 1;
            }
            if !state.player(pid).alive {
                continue;
            }
            for c in state.cities_of(pid) {
                if c.buildings.has_building(BuildingKind::Factory)
                    && !pre_factory_cities.contains(&c.id)
                    && !completed_or_bought_factory_cities.contains(&c.id)
                {
                    acc.data
                        .orders_and_completions
                        .factory_acquired_other_source += 1;
                }
                if let Some(item @ ProductionItem::Unit { unit }) = c.producing
                    && industry::unit_machines_need(unit)
                {
                    if !pre_city_producing.contains_key(&c.id) || transferred_cities.contains(&c.id)
                    {
                        continue;
                    }
                    let pre_item = pre_city_producing.get(&c.id).copied().flatten();
                    let had_explicit = explicit_machines_train_cities.get(&c.id) == Some(&unit);
                    let completed_same_unit =
                        completed_production_items.contains(&(pid, c.id, item));
                    let started_new_in_resolution =
                        (!had_explicit && pre_item != Some(item)) || completed_same_unit;
                    let eff_queue_count = effective_city_queues
                        .get(&c.id)
                        .map_or(0, |q| q.iter().filter(|&&q_item| q_item == item).count());
                    let post_queue_count = c
                        .production_queue
                        .iter()
                        .filter(|&&q_item| q_item == item)
                        .count();
                    let popped_from_queue = eff_queue_count > post_queue_count;
                    if started_new_in_resolution && popped_from_queue {
                        if data::is_aircraft(unit) {
                            acc.data
                                .orders_and_completions
                                .machines_train_queue_auto_starts_resolved_air += 1;
                        } else {
                            acc.data
                                .orders_and_completions
                                .machines_train_queue_auto_starts_resolved_land += 1;
                        }
                    }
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

fn set_sticky_source(
    slot: &mut Option<MachineAcquisitionSource>,
    source: MachineAcquisitionSource,
) {
    if slot.is_none() {
        *slot = Some(source);
    }
}

fn record_first_machine_acquisition(
    timing: &mut TimingMilestones,
    turn: u32,
    source: MachineAcquisitionSource,
) {
    if timing.first_machines_acquired_event_turn.is_none() {
        timing.first_machines_acquired_event_turn = Some(turn);
        timing.first_machines_acquired_event_source = Some(source);
    }
    // Sticky: if `first_machines_source_sticky` was already set to `PreExistingOrOther`, never overwrite.
    set_sticky_source(&mut timing.first_machines_source_sticky, source);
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
    let p = state.player(pid);
    acc.data.living_turns_observed += 1;
    acc.explicit_machines_train_cities_this_turn.clear();
    acc.accepted_non_machine_upgrades_this_turn = 0;

    // Snapshot pre-step owned Factories, city production, queues, and unit/aircraft kinds for post-step attribution.
    acc.pre_factory_cities.clear();
    acc.pre_city_producing.clear();
    acc.effective_city_queues.clear();
    for c in state.cities_of(pid) {
        if c.buildings.has_building(BuildingKind::Factory) {
            acc.pre_factory_cities.insert(c.id);
        }
        acc.pre_city_producing.insert(c.id, c.producing);
        acc.effective_city_queues
            .insert(c.id, c.production_queue.clone());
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

    // --- Steel, Forge, Factory, Siege, and Machines preturn accounting (counted independently from state) ---
    let mut owned_cities: Vec<&City> = state.cities_of(pid).collect();
    owned_cities.sort_by_key(|c| c.id);
    let mut working_factory_cities: Vec<&City> = Vec::new();
    let mut forge_working = 0i32;
    let mut forge_steel_diverted = 0i32;
    let mut forge_nonworking = 0i32;
    let mut factory_built = 0i32;
    let mut steel_diverting_plant_builds = 0i32;
    let mut steel_reserved_manual = 0i32;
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
                steel_reserved_manual += 1;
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
    let mut steel_direct_siege_nonremovable = 0i32;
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
            } else {
                // Count non-removable Siege independently (never by subtraction).
                steel_direct_siege_nonremovable += 1;
            }
        }
    }
    let steel_direct_siege_removable = removable_siege_units.len() as i32;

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

    // --- Per-turn independent accounting invariant self-checks ---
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
    let expected_steel_supply = (forge_working - forge_steel_diverted) * industry::STEEL_PER_FORGE;
    let expected_steel_direct = steel_direct_units + steel_direct_siege;
    let expected_machines_used = machines_used_land + machines_used_air;
    let expected_machines_reserved = machines_reserved_land + machines_reserved_air;
    let expected_steel_committed = expected_steel_direct
        + steel_reserved_manual
        + expected_machines_used
        + expected_machines_reserved;
    if summary.steel_supply != expected_steel_supply
        || summary.steel_reserved != steel_reserved_manual
        || summary.steel_committed() != expected_steel_committed
        || ts.steel_spare != expected_steel_supply - expected_steel_committed
        || ts.machines_spare_for_new
            != ts.machines_new_cap - expected_machines_used - expected_machines_reserved
        || summary.steel_used != expected_steel_direct + expected_machines_used
    {
        acc.data.invariants.capacity_identity_mismatches += 1;
    }
    if ts.machines_covered + ts.machines_idle != ts.machines_used {
        acc.data.invariants.machines_coverage_identity_mismatches += 1;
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
        // Sticky: records `PreExistingOrOther` only if no prior acquisition event already set it;
        // once set, later acquisition events never overwrite it.
        set_sticky_source(
            &mut acc.data.timing.first_machines_source_sticky,
            MachineAcquisitionSource::PreExistingOrOther,
        );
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
    let mut any_city_steel_gap_1_while_agg_neg = false;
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

            let city_gap_1_with_agg_neg = classify_wf_city_train_status(
                &mut acc.data.options_and_blockers,
                state,
                c,
                &unlocked_machines,
                city_already_machine,
                city_train_legal,
                oil_known,
                &ts,
            );
            if city_gap_1_with_agg_neg {
                any_city_steel_gap_1_while_agg_neg = true;
            }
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
        if any_city_steel_gap_1_while_agg_neg {
            ob.turns_city_steel_gap_1_while_aggregate_steel_spare_negative += 1;
        }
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

    // --- Post-RemoveSiege core-validated counterfactual ---
    // Run whenever no direct option is legal, Factory and Oil have room, and >=1 removable Siege
    // exists, REGARDLESS of aggregate `steel_spare` (captures local Steel build replacement and
    // atomic Steel unit upgrades when aggregate `steel_spare < 0`).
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

    // --- Mutually exclusive, exhaustive 11-bucket Siege/Shortage partition ---
    // Bucket 7 (`OneRemoveSiegeActionable`) is evaluated BEFORE the aggregate `steel_spare` split.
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
    } else if post_remove_siege_train_legal
        || post_remove_siege_buy_legal
        || post_remove_siege_upgrade_legal
    {
        set_first(
            &mut acc.data.timing.first_one_remove_siege_actionable_turn,
            turn,
        );
        let sp = &mut acc.data.siege_shortage_partition;
        sp.one_remove_siege_actionable += 1;
        match ts.steel_spare.cmp(&0) {
            std::cmp::Ordering::Less => sp.actionable_with_steel_spare_negative += 1,
            std::cmp::Ordering::Equal => sp.actionable_with_steel_spare_zero += 1,
            std::cmp::Ordering::Greater => sp.actionable_with_steel_spare_positive += 1,
        }
        if post_remove_siege_train_legal {
            sp.actionable_train_legal += 1;
        }
        if post_remove_siege_buy_legal {
            sp.actionable_buy_legal += 1;
        }
        if post_remove_siege_upgrade_legal {
            sp.actionable_upgrade_legal += 1;
        }
        match (
            post_remove_siege_train_legal,
            post_remove_siege_buy_legal,
            post_remove_siege_upgrade_legal,
        ) {
            (true, false, false) => sp.actionable_combo_train_only += 1,
            (false, true, false) => sp.actionable_combo_buy_only += 1,
            (false, false, true) => sp.actionable_combo_upgrade_only += 1,
            (true, true, false) => sp.actionable_combo_train_and_buy_only += 1,
            (true, false, true) => sp.actionable_combo_train_and_upgrade_only += 1,
            (false, true, true) => sp.actionable_combo_buy_and_upgrade_only += 1,
            (true, true, true) => sp.actionable_combo_train_buy_and_upgrade += 1,
            (false, false, false) => unreachable!(),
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
        PartitionBucket::OneRemoveSiegeActionable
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
        sp.steel_spare_negative_not_unlocked_by_one_remove_siege += 1;
        if removable_siege_units.is_empty() {
            sp.steel_spare_negative_no_removable_siege += 1;
        } else {
            sp.steel_spare_negative_has_removable_siege += 1;
        }
        let needed_to_free = 1 - ts.steel_spare;
        if ts.steel_direct_siege_removable >= needed_to_free {
            sp.steel_spare_negative_removable_siege_ge_deficit_plus_one += 1;
        }
        PartitionBucket::SteelSpareNegativeNotUnlockedByOneRemoveSiege
    } else if removable_siege_units.is_empty() {
        let sp = &mut acc.data.siege_shortage_partition;
        sp.one_steel_short_no_removable_siege += 1;
        if ts.steel_direct_siege >= 1 {
            sp.no_removable_siege_has_nonremovable_siege_only += 1;
        } else {
            sp.no_removable_siege_zero_siege_at_all += 1;
        }
        PartitionBucket::OneSteelShortNoRemovableSiege
    } else {
        acc.data
            .siege_shortage_partition
            .one_steel_short_with_removable_siege_no_legal_affordable_option += 1;
        PartitionBucket::OneSteelShortWithRemovableSiegeNoLegalAffordableOption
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
    if partition_bucket == PartitionBucket::OneRemoveSiegeActionable
        && acc
            .data
            .milestone_snapshots
            .at_first_one_remove_siege_actionable
            .is_none()
    {
        acc.data
            .milestone_snapshots
            .at_first_one_remove_siege_actionable = Some(make_snapshot());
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
        partition_bucket == PartitionBucket::OneRemoveSiegeActionable,
        seat_orders,
    );
}

/// Returns `true` when this working-Factory city has local post-replacement `steel_gap == 1`
/// while empire-wide aggregate `steel_spare < 0` (disagreement counter).
#[allow(clippy::too_many_arguments)]
fn classify_wf_city_train_status(
    ob: &mut OptionsAndBlockersSummary,
    state: &GameState,
    city: &City,
    unlocked_machines: &[UnitKind],
    city_already_machine: bool,
    city_train_legal: bool,
    oil_known: bool,
    ts: &TurnSupply,
) -> bool {
    if city_already_machine {
        ob.wf_train_already_building_machine += 1;
        return false;
    }
    if city_train_legal {
        ob.wf_train_net_new_legal_now += 1;
        return false;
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
        return false;
    }

    if !oil_known {
        ob.wf_train_blocked_oil_not_known += 1;
        return false;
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

    steel_gap == 1 && ts.steel_spare < 0
}

fn silicon_start_blocked(state: &GameState, city: &City) -> bool {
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
                any_city_state = true;
            }
            _ => {}
        }
    }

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

    let mut accepted_remove_siege = false;
    let mut raw_submitted_remove_siege = false;
    let mut accepted_net_new_machines = false;
    let mut raw_submitted_net_new_machines = false;
    let mut accepted_forge_or_factory = false;
    let mut raw_submitted_forge_or_factory = false;

    // Lazily cloned intra-player projection covering earlier accepted `RemoveSiege`,
    // `UpgradeSiege`, `DisbandUnit`, and `UpgradeUnit` orders so submitted `UpgradeUnit` target
    // classification reflects earlier accepted supply changes in the same order list.
    let mut unit_proj: Option<GameState> = None;

    for (idx, order) in seat_orders.iter().enumerate() {
        let rejected = rejected_indices.contains(&idx);
        match *order {
            Order::SetProduction { city, item } => {
                if !rejected
                    && !matches!(item, ProductionItem::Unit { unit } if industry::unit_machines_need(unit))
                {
                    acc.explicit_machines_train_cities_this_turn.remove(&city);
                }
                record_train_order(
                    acc,
                    state,
                    city,
                    item,
                    turn,
                    has_working_factory,
                    rejected,
                    &mut accepted_net_new_machines,
                    &mut raw_submitted_net_new_machines,
                    &mut accepted_forge_or_factory,
                    &mut raw_submitted_forge_or_factory,
                );
            }
            Order::SetProductionQueue { city, ref queue } => {
                if !rejected {
                    acc.effective_city_queues
                        .insert(city, queue.iter().skip(1).copied().collect());
                    if !matches!(queue.first(), Some(ProductionItem::Unit { unit }) if industry::unit_machines_need(*unit))
                    {
                        acc.explicit_machines_train_cities_this_turn.remove(&city);
                    }
                }
                if let Some(&head) = queue.first() {
                    record_train_order(
                        acc,
                        state,
                        city,
                        head,
                        turn,
                        has_working_factory,
                        rejected,
                        &mut accepted_net_new_machines,
                        &mut raw_submitted_net_new_machines,
                        &mut accepted_forge_or_factory,
                        &mut raw_submitted_forge_or_factory,
                    );
                }
            }
            Order::BuyItem { city: _, item } => {
                let oc = &mut acc.data.orders_and_completions;
                match item {
                    ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
                        raw_submitted_net_new_machines = true;
                        set_first(
                            &mut acc.data.timing.first_machines_raw_submitted_order_turn,
                            turn,
                        );
                        if rejected {
                            if data::is_aircraft(unit) {
                                oc.machines_buy_orders_rejected_air += 1;
                            } else {
                                oc.machines_buy_orders_rejected_land += 1;
                            }
                        } else {
                            accepted_net_new_machines = true;
                            set_first(
                                &mut acc.data.timing.first_machines_net_new_accepted_order_turn,
                                turn,
                            );
                            set_first(
                                &mut acc.data.timing.first_machines_buy_accepted_order_turn,
                                turn,
                            );
                            if data::is_aircraft(unit) {
                                oc.machines_buy_orders_accepted_air += 1;
                            } else {
                                oc.machines_buy_orders_accepted_land += 1;
                            }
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
                        raw_submitted_forge_or_factory = true;
                        if !rejected {
                            accepted_forge_or_factory = true;
                        }
                        oc.factory_buy_orders_submitted += 1;
                    }
                    ProductionItem::Building {
                        building: BuildingKind::Forge,
                    } => {
                        raw_submitted_forge_or_factory = true;
                        if !rejected {
                            accepted_forge_or_factory = true;
                        }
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
                let cur = unit_proj.as_ref().unwrap_or(state);
                if let Some(u) = cur.units.get(&unit) {
                    let from_kind = u.kind;
                    let target =
                        legatum_core::rules::units::supplied_upgrade_plan(cur, pid, u, |_| 0)
                            .map(|(to, _, _)| to);
                    if let Some(to) = target {
                        if industry::unit_machines_need(to) {
                            if industry::unit_machines_need(from_kind) {
                                if rejected {
                                    acc.data
                                        .orders_and_completions
                                        .machines_upgrade_within_machines_orders_rejected_preturn_proj +=
                                        1;
                                } else {
                                    acc.data
                                        .orders_and_completions
                                        .machines_upgrade_within_machines_orders_accepted_preturn_proj +=
                                        1;
                                }
                            } else {
                                raw_submitted_net_new_machines = true;
                                set_first(
                                    &mut acc.data.timing.first_machines_raw_submitted_order_turn,
                                    turn,
                                );
                                if rejected {
                                    acc.data
                                        .orders_and_completions
                                        .machines_upgrade_from_non_machine_orders_rejected_preturn_proj +=
                                        1;
                                } else {
                                    accepted_net_new_machines = true;
                                    acc.accepted_non_machine_upgrades_this_turn += 1;
                                    set_first(
                                        &mut acc
                                            .data
                                            .timing
                                            .first_machines_net_new_accepted_order_turn,
                                        turn,
                                    );
                                    set_first(
                                        &mut acc
                                            .data
                                            .timing
                                            .first_machines_upgrade_accepted_order_turn,
                                        turn,
                                    );
                                    acc.data
                                        .orders_and_completions
                                        .machines_upgrade_from_non_machine_orders_accepted_preturn_proj +=
                                        1;
                                }
                            }
                        }
                        if !rejected {
                            let proj = unit_proj.get_or_insert_with(|| state.clone());
                            if let Some(up) = proj.units.get_mut(&unit) {
                                up.kind = to;
                                if data::built_in_siege(to) {
                                    up.siege = false;
                                }
                            }
                        }
                    }
                }
            }
            Order::UpgradeAircraft { .. } => {
                if rejected {
                    acc.data
                        .orders_and_completions
                        .machines_upgrade_within_machines_orders_rejected_preturn_proj += 1;
                } else {
                    acc.data
                        .orders_and_completions
                        .machines_upgrade_within_machines_orders_accepted_preturn_proj += 1;
                }
            }
            Order::RemoveSiege { unit } => {
                raw_submitted_remove_siege = true;
                if rejected {
                    acc.data.orders_and_completions.remove_siege_orders_rejected += 1;
                } else {
                    accepted_remove_siege = true;
                    set_first(
                        &mut acc.data.timing.first_remove_siege_accepted_order_turn,
                        turn,
                    );
                    acc.data.orders_and_completions.remove_siege_orders_accepted += 1;
                    let proj = unit_proj.get_or_insert_with(|| state.clone());
                    if let Some(su) = proj.units.get_mut(&unit) {
                        su.siege = false;
                    }
                }
            }
            Order::UpgradeSiege { unit } => {
                acc.data
                    .orders_and_completions
                    .upgrade_siege_orders_submitted += 1;
                if !rejected {
                    let proj = unit_proj.get_or_insert_with(|| state.clone());
                    if let Some(su) = proj.units.get_mut(&unit) {
                        su.siege = true;
                    }
                }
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
                if !rejected {
                    let proj = unit_proj.get_or_insert_with(|| state.clone());
                    proj.units.remove(&unit);
                    proj.aircraft.retain(|a| a.id != unit);
                }
            }
            _ => {}
        }
    }

    if is_actionable_siege_turn {
        let sp = &mut acc.data.siege_shortage_partition;
        if accepted_remove_siege {
            sp.actionable_accepted_remove_siege += 1;
            if accepted_net_new_machines {
                sp.actionable_accepted_remove_siege_and_net_new_machines += 1;
            }
        }
        if raw_submitted_remove_siege {
            sp.actionable_raw_submitted_remove_siege += 1;
            if raw_submitted_net_new_machines {
                sp.actionable_raw_submitted_remove_siege_and_net_new_machines += 1;
            }
        }
        if accepted_forge_or_factory {
            sp.actionable_accepted_forge_or_factory += 1;
        }
        if raw_submitted_forge_or_factory {
            sp.actionable_raw_submitted_forge_or_factory += 1;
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
    accepted_net_new_machines: &mut bool,
    raw_submitted_net_new_machines: &mut bool,
    accepted_forge_or_factory: &mut bool,
    raw_submitted_forge_or_factory: &mut bool,
) {
    let pre_producing = state.cities.get(&city).and_then(|c| c.producing);
    if pre_producing == Some(item) {
        return;
    }
    let oc = &mut acc.data.orders_and_completions;
    match item {
        ProductionItem::Unit { unit } if industry::unit_machines_need(unit) => {
            if pre_producing.is_some_and(industry::item_machines_need) {
                // Machines-to-Machines swap: excluded from net-new starts and net-new timing.
                if rejected {
                    oc.machines_train_swaps_rejected += 1;
                } else {
                    oc.machines_train_swaps_accepted += 1;
                    acc.explicit_machines_train_cities_this_turn
                        .insert(city, unit);
                }
            } else {
                *raw_submitted_net_new_machines = true;
                set_first(
                    &mut acc.data.timing.first_machines_raw_submitted_order_turn,
                    turn,
                );
                if rejected {
                    if data::is_aircraft(unit) {
                        oc.machines_train_explicit_starts_rejected_air += 1;
                    } else {
                        oc.machines_train_explicit_starts_rejected_land += 1;
                    }
                } else {
                    *accepted_net_new_machines = true;
                    acc.explicit_machines_train_cities_this_turn
                        .insert(city, unit);
                    set_first(
                        &mut acc.data.timing.first_machines_net_new_accepted_order_turn,
                        turn,
                    );
                    set_first(
                        &mut acc.data.timing.first_machines_train_accepted_order_turn,
                        turn,
                    );
                    if data::is_aircraft(unit) {
                        oc.machines_train_explicit_starts_accepted_air += 1;
                    } else {
                        oc.machines_train_explicit_starts_accepted_land += 1;
                    }
                }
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
            *raw_submitted_forge_or_factory = true;
            if !rejected {
                *accepted_forge_or_factory = true;
            }
            oc.factory_train_starts_ordered += 1;
        }
        ProductionItem::Building {
            building: BuildingKind::Forge,
        } => {
            *raw_submitted_forge_or_factory = true;
            if !rejected {
                *accepted_forge_or_factory = true;
            }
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

    // 2. Siege/shortage top-level partition & sub-partitions sum accurately.
    let sp = &seat.siege_shortage_partition;
    let no_wf_sub = sp.no_factory_pre_industrialization
        + sp.no_factory_post_industrialization_not_built
        + sp.factory_built_but_nonworking;
    let sat_sub =
        sp.saturated_factory_only + sp.saturated_oil_only + sp.saturated_both_factory_and_oil;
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
        || no_rem_sub != sp.one_steel_short_no_removable_siege
        || other_sub != sp.other_non_steel_blocker
        || steel_sign_sum != seat.steel_and_machines.with_working_factory.turns
    {
        seat.invariants.siege_partition_mismatches += 1;
    }

    // 3. Bucket 7 (7-way combinations, 3-sign steel_spare, 3 independent train/buy/upgrade) and Bucket 10 sub-partitions.
    let combo_sum = sp.actionable_combo_train_only
        + sp.actionable_combo_buy_only
        + sp.actionable_combo_upgrade_only
        + sp.actionable_combo_train_and_buy_only
        + sp.actionable_combo_train_and_upgrade_only
        + sp.actionable_combo_buy_and_upgrade_only
        + sp.actionable_combo_train_buy_and_upgrade;
    let spare_split_sum = sp.actionable_with_steel_spare_negative
        + sp.actionable_with_steel_spare_zero
        + sp.actionable_with_steel_spare_positive;
    let train_from_combos = sp.actionable_combo_train_only
        + sp.actionable_combo_train_and_buy_only
        + sp.actionable_combo_train_and_upgrade_only
        + sp.actionable_combo_train_buy_and_upgrade;
    let buy_from_combos = sp.actionable_combo_buy_only
        + sp.actionable_combo_train_and_buy_only
        + sp.actionable_combo_buy_and_upgrade_only
        + sp.actionable_combo_train_buy_and_upgrade;
    let upgrade_from_combos = sp.actionable_combo_upgrade_only
        + sp.actionable_combo_train_and_upgrade_only
        + sp.actionable_combo_buy_and_upgrade_only
        + sp.actionable_combo_train_buy_and_upgrade;
    let neg_sub =
        sp.steel_spare_negative_has_removable_siege + sp.steel_spare_negative_no_removable_siege;
    if combo_sum != sp.one_remove_siege_actionable
        || spare_split_sum != sp.one_remove_siege_actionable
        || sp.actionable_train_legal != train_from_combos
        || sp.actionable_buy_legal != buy_from_combos
        || sp.actionable_upgrade_legal != upgrade_from_combos
        || neg_sub != sp.steel_spare_negative_not_unlocked_by_one_remove_siege
    {
        seat.invariants.actionable_subpartition_mismatches += 1;
    }

    // 4. Active build histogram sums match city_turns.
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

    // 5. Working-Factory train & buy blocker histograms match denominator, and net-new train split matches.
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

    // 6. Total new Machines acquisitions sum.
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
    /// (`players = 6`, `random_all_factions = true`, never forcing or excluding any faction),
    /// with missions, Industry, deals, and Live Hard search enabled.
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
        opts.tuning.rival_search = Some(legatum_ai::search::SearchConfig::live_hard());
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

    /// Pick a naturally drawn seat that uses Gold and can train horse-mounted Cavalry (excludes Inca & Aztecs).
    fn first_gold_and_cavalry_seat(s: &GameState) -> PlayerId {
        s.players
            .iter()
            .find(|p| {
                !data::no_gold_rules(s.setup.rule_experiments.faction_rules_off, p.faction)
                    && p.faction != Faction::Aztecs
            })
            .expect("6 distinct factions always include >=4 gold+cavalry factions")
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

        let obs = Observer::new(&s, None, &no_ignore).expect("observer active");
        assert_eq!(obs.seats.len(), 6);

        let obs_proxy = Observer::new(&s, Some((2, 7)), &no_ignore).expect("observer active");
        assert_eq!(obs_proxy.seats.len(), 5);
        assert!(!obs_proxy.seats.contains_key(&2));

        let mut s_no_ind = s.clone();
        s_no_ind.setup.rule_experiments.industry = false;
        assert!(Observer::new(&s_no_ind, None, &no_ignore).is_none());
        let mut s_no_mis = s.clone();
        s_no_mis.setup.rule_experiments.missions = false;
        assert!(Observer::new(&s_no_mis, None, &no_ignore).is_none());
        let mut s_no_deals = s.clone();
        s_no_deals.setup.deals = false;
        assert!(Observer::new(&s_no_deals, None, &no_ignore).is_none());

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

        // Turn 2: pre-Combustion, WITH an owned Oil deposit -> hidden_with_owned_deposit.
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

        // Turn 4: Combustion known, no own deposit, undelivered Oil import (no road).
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

        // Turn 5: Combustion known, owned Oil deposit blocked by at-War enemy unit.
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

        // Turn 6: Remove enemy blocker -> Oil is available.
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

        // Turn 8: Lift Levy, lease out all domestic Oil via road-connected deal -> all_leased_out.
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
        assert_eq!(resources::supplied(&s, me, Resource::Oil), 0);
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
        let siege_spear = add_unit(&mut s, me, UnitKind::Spearman, iron_tile);
        s.units.get_mut(&siege_spear).unwrap().siege = true;

        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Actionable Train + Buy via RemoveSiege (steel_spare == 0).
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s, &ev);

        // Turn 2: Gold = 0 -> Actionable Train-Only via RemoveSiege.
        s.player_mut(me).gold = 0;
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(2, &s, &ev);

        // Turn 3: Move Siege outside own territory -> non-removable Siege only.
        s.player_mut(me).gold = 2000;
        s.units.get_mut(&siege_spear).unwrap().pos = outside_tile;
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(3, &s, &ev);

        // Turn 4: Remove Siege, add 1 Howitzer -> 1 Steel short with ZERO Siege.
        s.units.get_mut(&siege_spear).unwrap().siege = false;
        let howitzer1 = add_unit(&mut s, me, UnitKind::Howitzer, oil_tile);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(4, &s, &ev);

        // Turn 5: Add 2nd Howitzer -> steel_spare = -1, NOT unlocked by 1 RemoveSiege (no Siege).
        let howitzer2 = add_unit(&mut s, me, UnitKind::Howitzer, iron_tile);
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(5, &s, &ev);

        // Turn 6: Silicon-only Future unlock + 1 removable Siege -> NOT actionable (Silicon blocks).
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

        // Turn 7: Remove Siege so steel_spare == +1, YET Silicon blocks -> other_non_steel_blocker + anti-conflation.
        s_sil_next.units.get_mut(&sil_siege).unwrap().siege = false;
        obs.observe_pre_step(&s_sil_next, &empty);
        let (_, ev) = resolve_turn(&s_sil_next, &empty);
        obs.observe_post_step(7, &s_sil_next, &ev);

        // Turn 8: Issue accepted RemoveSiege + BuyItem(EarlyTank).
        s.turn = 8;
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
        assert!(validate_orders(&s, me, &orders[&me]).is_empty());
        obs.observe_pre_step(&s, &orders);
        let (mut s_after_buy, ev) = resolve_turn(&s, &orders);
        obs.observe_post_step(8, &s_after_buy, &ev);

        // Turn 9: Preturn observes `machines_used == 1` (covered == 1, idle == 0) and Factory saturated.
        obs.observe_pre_step(&s_after_buy, &empty);
        let (mut s_t10, ev) = resolve_turn(&s_after_buy, &empty);
        obs.observe_post_step(9, &s_t10, &ev);

        // Turn 10: Apply Oil Levy and step once so EarlyTank goes idle, then observe Turn 11 preturn:
        // verifies `machines_covered (0) + machines_idle (1) == machines_used (1)`.
        s_after_buy.player_mut(me).levy = Some(Levy {
            resources: vec![Resource::Oil],
            until: s_after_buy.turn + 5,
        });
        let (s_idle, _) = resolve_turn(&s_after_buy, &empty);
        s_t10 = s_idle;
        obs.observe_pre_step(&s_t10, &empty);
        let (s_end, ev) = resolve_turn(&s_t10, &empty);
        obs.observe_post_step(10, &s_end, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        assert_eq!(seat.living_turns_observed, 10);

        let sp = &seat.siege_shortage_partition;
        assert_eq!(sp.one_remove_siege_actionable, 3);
        assert_eq!(sp.actionable_with_steel_spare_zero, 3);
        assert_eq!(sp.actionable_with_steel_spare_negative, 0);
        assert_eq!(sp.actionable_combo_train_and_buy_only, 2); // Turns 1 & 8
        assert_eq!(sp.actionable_combo_train_only, 1); // Turn 2
        assert_eq!(sp.actionable_train_legal, 3);
        assert_eq!(sp.actionable_buy_legal, 2);
        assert_eq!(sp.actionable_upgrade_legal, 0);
        assert_eq!(sp.actionable_accepted_remove_siege, 1);
        assert_eq!(sp.actionable_accepted_remove_siege_and_net_new_machines, 1);

        assert_eq!(sp.one_steel_short_no_removable_siege, 2);
        assert_eq!(sp.no_removable_siege_has_nonremovable_siege_only, 1);
        assert_eq!(sp.no_removable_siege_zero_siege_at_all, 1);
        assert_eq!(sp.steel_spare_negative_not_unlocked_by_one_remove_siege, 1);
        assert_eq!(sp.steel_spare_negative_no_removable_siege, 1);
        assert_eq!(
            seat.options_and_blockers
                .wf_train_blocked_steel_short_by_2_plus,
            1
        );
        assert_eq!(
            seat.options_and_blockers.wf_train_blocked_steel_short_by_1,
            6
        );
        assert_eq!(
            seat.options_and_blockers
                .wf_train_blocked_orth_silicon_short,
            2
        );
        assert_eq!(
            sp.one_steel_short_with_removable_siege_no_legal_affordable_option,
            1
        );
        assert_eq!(sp.other_non_steel_blocker, 1);
        assert_eq!(sp.other_non_steel_blocked_by_silicon, 1);
        assert_eq!(
            seat.options_and_blockers
                .turns_aggregate_machines_spare_pos_but_no_net_new_train_or_buy,
            1
        );
        assert_eq!(
            sp.has_working_factory_oil_unlocked_factory_or_oil_saturated,
            1
        );
        assert_eq!(sp.saturated_factory_only, 1);
        assert_eq!(sp.has_working_factory_oil_known_zero_available, 1); // Turn 10 (Oil Levy)
        assert_eq!(
            seat.steel_and_machines
                .industrial_window
                .sum_machines_covered,
            1
        );
        assert_eq!(
            seat.steel_and_machines.industrial_window.sum_machines_idle,
            1
        );

        assert_eq!(seat.orders_and_completions.remove_siege_orders_accepted, 1);
        assert_eq!(seat.orders_and_completions.remove_siege_orders_rejected, 0);
        assert_eq!(seat.orders_and_completions.remove_siege_orders_succeeded, 1);
        assert_eq!(
            seat.orders_and_completions
                .machines_buy_orders_accepted_land,
            1
        );
        assert_eq!(seat.orders_and_completions.machines_bought_land, 1);
        assert_eq!(
            seat.orders_and_completions.machines_total_new_acquisitions,
            1
        );
        assert_eq!(seat.timing.first_working_factory_preturn_turn, Some(1));
        assert_eq!(seat.timing.first_one_remove_siege_actionable_turn, Some(1));
        assert_eq!(
            seat.timing.first_machines_net_new_accepted_order_turn,
            Some(8)
        );
        assert_eq!(seat.timing.first_machines_acquired_event_turn, Some(8));
        assert_eq!(
            seat.timing.first_machines_acquired_event_source,
            Some(MachineAcquisitionSource::Bought)
        );
        assert_eq!(
            seat.timing.first_machines_source_sticky,
            Some(MachineAcquisitionSource::Bought)
        );
        assert_eq!(seat.timing.first_machines_used_preturn_turn, Some(9));
        assert!(
            seat.milestone_snapshots
                .at_first_one_remove_siege_actionable
                .is_some()
        );
        assert!(
            seat.milestone_snapshots
                .at_first_machines_used_preturn
                .is_some()
        );
    }

    /// Blocker 1 regression test (both real cases confirmed by independent review):
    /// 1 Steel supply, 1 removable Siege, aggregate `steel_spare == -1`:
    /// - Case 1: Factory city is building Cavalry; switching to EarlyTank is refused alone, legal with `RemoveSiege`.
    /// - Case 2: Existing Cavalry upgrades to EarlyTank; refused alone, legal with `RemoveSiege`.
    #[test]
    fn blocker1_steel_spare_negative_unlocked_by_one_remove_siege_both_cases() {
        let mut s = synthetic_six_player_state(60006);
        let me = first_gold_and_cavalry_seat(&s);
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
            c.producing = Some(ProductionItem::Unit {
                unit: UnitKind::Cavalry,
            });
        }
        let siege_spear = add_unit(&mut s, me, UnitKind::Spearman, iron_tile);
        s.units.get_mut(&siege_spear).unwrap().siege = true;

        // Verify Case 1 preconditions against core directly:
        // steel_supply = 1, steel_direct_siege = 1, steel_reserved = 1 -> steel_spare = -1.
        assert_eq!(industry::supply_summary(&s, me).steel_spare(), -1);
        let early_tank_item = ProductionItem::Unit {
            unit: UnitKind::EarlyTank,
        };
        assert!(
            !validate_orders(
                &s,
                me,
                &[Order::SetProduction {
                    city: cid,
                    item: early_tank_item
                }]
            )
            .is_empty(),
            "Case 1: SetProduction(EarlyTank) alone must be refused"
        );
        assert!(
            validate_orders(
                &s,
                me,
                &[
                    Order::RemoveSiege { unit: siege_spear },
                    Order::SetProduction {
                        city: cid,
                        item: early_tank_item
                    }
                ]
            )
            .is_empty(),
            "Case 1: RemoveSiege + SetProduction(EarlyTank) must be legal"
        );

        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Case 1 (Factory city building Cavalry + 1 removable Siege -> steel_spare == -1).
        obs.observe_pre_step(&s, &empty);
        let (mut s2, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s2, &ev);

        // Turn 2: Case 2 (clear Cavalry build, add existing Cavalry in own territory + 1 removable Siege -> steel_spare == -1).
        s2.cities.get_mut(&cid).unwrap().producing = None;
        let cav = add_unit(&mut s2, me, UnitKind::Cavalry, oil_tile);
        assert_eq!(industry::supply_summary(&s2, me).steel_spare(), -1);
        assert!(
            !validate_orders(&s2, me, &[Order::UpgradeUnit { unit: cav }]).is_empty(),
            "Case 2: UpgradeUnit(Cavalry -> EarlyTank) alone must be refused"
        );
        assert!(
            validate_orders(
                &s2,
                me,
                &[
                    Order::RemoveSiege { unit: siege_spear },
                    Order::UpgradeUnit { unit: cav }
                ]
            )
            .is_empty(),
            "Case 2: RemoveSiege + UpgradeUnit(Cavalry -> EarlyTank) must be legal"
        );
        obs.observe_pre_step(&s2, &empty);
        let (s3, ev) = resolve_turn(&s2, &empty);
        obs.observe_post_step(2, &s3, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        let sp = &seat.siege_shortage_partition;
        assert_eq!(sp.one_remove_siege_actionable, 2);
        assert_eq!(sp.actionable_with_steel_spare_negative, 2);
        assert_eq!(sp.actionable_with_steel_spare_zero, 0);
        assert_eq!(sp.actionable_with_steel_spare_positive, 0);
        assert_eq!(sp.steel_spare_negative_not_unlocked_by_one_remove_siege, 0);
        // Case 1 unlocked train only; Case 2 unlocked upgrade only.
        assert_eq!(sp.actionable_train_legal, 1);
        assert_eq!(sp.actionable_buy_legal, 0);
        assert_eq!(sp.actionable_upgrade_legal, 1);
        assert_eq!(sp.actionable_combo_train_only, 1);
        assert_eq!(sp.actionable_combo_upgrade_only, 1);
        // Disagreement counter caught Case 1 (city steel_gap == 1 while aggregate steel_spare < 0).
        assert_eq!(
            seat.options_and_blockers
                .turns_city_steel_gap_1_while_aggregate_steel_spare_negative,
            1
        );
    }

    /// Blocker 2 overlap test: verifies 3 independent counters and exact 7-way combinations when
    /// train + buy + upgrade (and train + upgrade only) are simultaneously legal after 1 RemoveSiege.
    #[test]
    fn blocker2_overlapping_train_buy_upgrade_after_remove_siege() {
        let mut s = synthetic_six_player_state(60007);
        let me = first_gold_using_seat(&s);
        let cid = CityId(u32::from(me.0) + 1);
        let cpos = s.cities[&cid].pos;
        let off = cpos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);

        // World War + MechanisedWarfare (Infantry -> MechanisedInfantry needs 1 spare Steel -> Machines).
        grant_techs_through_era(&mut s, me, 6);
        s.player_mut(me).techs.insert(TechId::MechanisedWarfare);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        {
            let c = s.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        // Use an Archer (ranged line has no Machines upgrades) for removable Siege so the Siege
        // unit itself cannot atomically drop Siege by upgrading into MechanisedInfantry.
        let siege_unit = add_unit(&mut s, me, UnitKind::Archer, iron_tile);
        s.units.get_mut(&siege_unit).unwrap().siege = true;
        let inf = add_unit(&mut s, me, UnitKind::Infantry, oil_tile);

        // Determine Infantry -> MechanisedInfantry upgrade cost vs cheapest Machine buy cost.
        let mut proj = s.clone();
        proj.units.get_mut(&siege_unit).unwrap().siege = false;
        let (upg_to, _, upg_price) =
            legatum_core::rules::units::supplied_upgrade_plan(&proj, me, &proj.units[&inf], |_| 0)
                .expect("Infantry upgrades to MechanisedInfantry");
        assert_eq!(upg_to, UnitKind::MechanisedInfantry);

        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Rich treasury -> Train + Buy + Upgrade ALL 3 simultaneously legal after RemoveSiege!
        s.player_mut(me).gold = 5000;
        let t1_errs = validate_orders(
            &s,
            me,
            &[
                Order::RemoveSiege { unit: siege_unit },
                Order::UpgradeUnit { unit: inf },
            ],
        );
        assert!(t1_errs.is_empty(), "Turn 1 upgrade errs: {t1_errs:?}");
        obs.observe_pre_step(&s, &empty);
        let (mut s2, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s2, &ev);

        // Turn 2: Treasury covers upgrade cost ONLY (below cheapest Machine buy cost) -> Train + Upgrade only!
        let min_buy_cost = unlocked_machine_units(&s2, me)
            .into_iter()
            .filter_map(|u| {
                economy::buy_cost_for(&s2, &s2.cities[&cid], ProductionItem::Unit { unit: u })
            })
            .min()
            .expect("unlocked machine buy cost");
        assert!(
            upg_price.total < min_buy_cost,
            "upgrade price {} should be below full buy cost {}",
            upg_price.total,
            min_buy_cost
        );
        s2.player_mut(me).gold = upg_price.total;
        let t2_errs = validate_orders(
            &s2,
            me,
            &[
                Order::RemoveSiege { unit: siege_unit },
                Order::UpgradeUnit { unit: inf },
            ],
        );
        assert!(t2_errs.is_empty(), "Turn 2 upgrade errs: {t2_errs:?}");
        obs.observe_pre_step(&s2, &empty);
        let (s3, ev) = resolve_turn(&s2, &empty);
        obs.observe_post_step(2, &s3, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        let sp = &seat.siege_shortage_partition;
        assert_eq!(sp.one_remove_siege_actionable, 2);
        assert_eq!(sp.actionable_train_legal, 2);
        assert_eq!(sp.actionable_buy_legal, 1);
        assert_eq!(sp.actionable_upgrade_legal, 2);
        assert_eq!(sp.actionable_combo_train_buy_and_upgrade, 1);
        assert_eq!(sp.actionable_combo_train_and_upgrade_only, 1);
        assert_eq!(sp.actionable_combo_train_only, 0);
        assert_eq!(sp.actionable_combo_buy_only, 0);
        assert_eq!(sp.actionable_combo_upgrade_only, 0);
        assert_eq!(sp.actionable_combo_train_and_buy_only, 0);
        assert_eq!(sp.actionable_combo_buy_and_upgrade_only, 0);
    }

    /// Amendments 1, 3, 4, 6: rejected orders do NOT count as accepted action, Machines swaps/within-upgrades
    /// do NOT count as net-new, auto-queue starts are separated from explicit starts, and sticky
    /// `first_machines_source_sticky` is never overwritten by a later acquisition event.
    #[test]
    fn amendments_invalid_orders_swaps_auto_queue_and_sticky_source() {
        let mut s = synthetic_six_player_state(60008);
        let me = first_gold_using_seat(&s);
        let cid = CityId(u32::from(me.0) + 1);
        let cpos = s.cities[&cid].pos;
        let off = cpos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);

        grant_techs_through_era(&mut s, me, 4);
        s.player_mut(me).techs.insert(TechId::Combustion);
        s.player_mut(me).techs.insert(TechId::Automobile);
        s.player_mut(me).techs.insert(TechId::Flight);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        {
            let c = s.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        let siege_spear = add_unit(&mut s, me, UnitKind::Spearman, iron_tile);
        s.units.get_mut(&siege_spear).unwrap().siege = true;

        let no_ignore = [false; 8];
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1 (actionable RemoveSiege turn): submit accepted RemoveSiege + REJECTED BuyItem(EarlyTank)
        // because Gold = 0! Must NOT count as accepted net-new Machines action!
        s.player_mut(me).gold = 0;
        let mut orders1 = BTreeMap::new();
        orders1.insert(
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
        obs.observe_pre_step(&s, &orders1);
        let (mut s2, ev) = resolve_turn(&s, &orders1);
        obs.observe_post_step(1, &s2, &ev);

        // Turn 2: Auto-queue advance into EarlyTank (city finishes Granary this turn with EarlyTank queued,
        // NO explicit SetProduction order this turn!).
        s2.player_mut(me).gold = 2000;
        {
            let granary = ProductionItem::Building {
                building: BuildingKind::Granary,
            };
            let cost = economy::city_production_cost(&s2, &s2.cities[&cid], granary);
            let c = s2.cities.get_mut(&cid).unwrap();
            c.producing = Some(granary);
            c.production_stored = cost; // Completes immediately on Turn 2 resolution!
            c.production_queue = vec![ProductionItem::Unit {
                unit: UnitKind::EarlyTank,
            }];
        }
        let empty = BTreeMap::new();
        obs.observe_pre_step(&s2, &empty);
        let (s3, ev) = resolve_turn(&s2, &empty);
        obs.observe_post_step(2, &s3, &ev);
        assert_eq!(
            s3.cities[&cid].producing,
            Some(ProductionItem::Unit {
                unit: UnitKind::EarlyTank
            })
        );

        // Turn 3: Machines-to-Machines swap (`EarlyTank -> Biplane`): must count as swap, NOT net-new!
        let mut orders3 = BTreeMap::new();
        orders3.insert(
            me,
            vec![Order::SetProduction {
                city: cid,
                item: ProductionItem::Unit {
                    unit: UnitKind::Biplane,
                },
            }],
        );
        obs.observe_pre_step(&s3, &orders3);
        let (s4, ev) = resolve_turn(&s3, &orders3);
        obs.observe_post_step(3, &s4, &ev);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        let sp = &seat.siege_shortage_partition;
        assert_eq!(sp.one_remove_siege_actionable, 1);
        assert_eq!(sp.actionable_accepted_remove_siege, 1);
        assert_eq!(sp.actionable_accepted_remove_siege_and_net_new_machines, 0);
        assert_eq!(sp.actionable_raw_submitted_remove_siege, 1);
        assert_eq!(
            sp.actionable_raw_submitted_remove_siege_and_net_new_machines,
            1
        );
        assert_eq!(seat.timing.first_machines_net_new_accepted_order_turn, None);
        assert_eq!(seat.timing.first_machines_raw_submitted_order_turn, Some(1));
        assert_eq!(
            seat.orders_and_completions
                .machines_buy_orders_accepted_land,
            0
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_buy_orders_rejected_land,
            1
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_train_explicit_starts_accepted_land,
            0
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_train_queue_auto_starts_resolved_land,
            1
        );
        assert_eq!(seat.orders_and_completions.machines_train_swaps_accepted, 1);

        // Separate observer starting AFTER an EarlyTank already exists: verifies sticky
        // `first_machines_source_sticky == PreExistingOrOther` is NOT overwritten by a later Buy!
        let mut s_pre = synthetic_six_player_state(60009);
        let me2 = first_gold_using_seat(&s_pre);
        let cid2 = CityId(u32::from(me2.0) + 1);
        let off2 = s_pre.cities[&cid2].pos.to_offset();
        let iron2 = Hex::from_offset(off2.0 + 1, off2.1);
        let oil2 = Hex::from_offset(off2.0, off2.1 + 1);
        grant_techs_through_era(&mut s_pre, me2, 4);
        s_pre.player_mut(me2).techs.insert(TechId::Combustion);
        s_pre.player_mut(me2).techs.insert(TechId::Automobile);
        place_resource(
            &mut s_pre,
            iron2,
            Some(me2),
            Some(cid2),
            Resource::Iron,
            true,
        );
        place_resource(&mut s_pre, oil2, Some(me2), Some(cid2), Resource::Oil, true);
        // Add a second city with Forge + Factory so we can hold 2 Machines cleanly.
        let cid2b = CityId(20);
        let pos2b = Hex::from_offset(off2.0 + 3, off2.1);
        let mut c2b = s_pre.cities[&cid2].clone();
        c2b.id = cid2b;
        c2b.name = "SecondCity".into();
        c2b.pos = pos2b;
        c2b.is_capital = false;
        c2b.original_capital = false;
        s_pre.cities.insert(cid2b, c2b);
        claim_radius_1(&mut s_pre, cid2b, me2, pos2b);
        for cid_cur in [cid2, cid2b] {
            let c = s_pre.cities.get_mut(&cid_cur).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        // Create 1st EarlyTank via `resolve_turn` BEFORE observer starts (so industry_supply is valid!).
        let mut setup_buy = BTreeMap::new();
        setup_buy.insert(
            me2,
            vec![Order::BuyItem {
                city: cid2,
                item: ProductionItem::Unit {
                    unit: UnitKind::EarlyTank,
                },
            }],
        );
        let (s_pre, _) = resolve_turn(&s_pre, &setup_buy);

        let mut obs2 = Observer::new(&s_pre, None, &no_ignore).unwrap();
        // Observed turn 1: EarlyTank is already present preturn -> sticky = PreExistingOrOther.
        obs2.observe_pre_step(&s_pre, &empty);
        let (s_pre2, ev) = resolve_turn(&s_pre, &empty);
        obs2.observe_post_step(s_pre.turn, &s_pre2, &ev);

        // Observed turn 2: Buy a 2nd EarlyTank -> must set `first_machines_acquired_event_source = Bought`,
        // while keeping `first_machines_source_sticky == PreExistingOrOther`!
        let mut buy2 = BTreeMap::new();
        buy2.insert(
            me2,
            vec![Order::BuyItem {
                city: cid2b,
                item: ProductionItem::Unit {
                    unit: UnitKind::EarlyTank,
                },
            }],
        );
        assert!(validate_orders(&s_pre2, me2, &buy2[&me2]).is_empty());
        obs2.observe_pre_step(&s_pre2, &buy2);
        let (s_pre3, ev) = resolve_turn(&s_pre2, &buy2);
        obs2.observe_post_step(s_pre2.turn, &s_pre3, &ev);

        let tel2 = obs2.finish();
        let seat2 = &tel2.seats[&me2.0];
        assert!(seat2.invariants.all_zero(), "{:?}", seat2.invariants);
        assert_eq!(
            seat2.timing.first_machines_source_sticky,
            Some(MachineAcquisitionSource::PreExistingOrOther)
        );
        assert_eq!(
            seat2.timing.first_machines_acquired_event_turn,
            Some(s_pre2.turn)
        );
        assert_eq!(
            seat2.timing.first_machines_acquired_event_source,
            Some(MachineAcquisitionSource::Bought)
        );
    }

    #[test]
    fn local_steel_replace_and_cavalry_atomic_upgrade_not_misclassified_as_siege_blocked() {
        let mut s = synthetic_six_player_state(60004);
        let me = first_gold_and_cavalry_seat(&s);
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
            c.producing = Some(ProductionItem::Unit {
                unit: UnitKind::Cavalry,
            });
        }
        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Local Steel reservation in working-Factory city -> direct option legal.
        obs.observe_pre_step(&s, &empty);
        let (mut s, ev) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s, &ev);

        // Turn 2: Cavalry -> EarlyTank atomically reuses Steel -> direct upgrade legal.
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
        assert_eq!(sp.one_remove_siege_actionable, 0);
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
            seat.options_and_blockers
                .turns_submitted_vs_resolved_machines_upgrade_mismatch,
            0
        );
        assert_eq!(
            seat.timing.first_machines_acquired_event_source,
            Some(MachineAcquisitionSource::UpgradedFromSteel)
        );
        assert_eq!(
            seat.timing.first_machines_source_sticky,
            Some(MachineAcquisitionSource::UpgradedFromSteel)
        );
    }

    /// Blocking regression (review 01d57272): accepted non-Machine -> Machine upgrades on an
    /// elimination turn must be consumed once via `std::mem::take` so:
    /// - matched upgrade on elimination turn -> 0 mismatches on elimination turn AND across 3 dead turns;
    /// - unmatched accepted upgrade on elimination turn -> exactly 1 mismatch on elimination turn AND
    ///   never incremented again on subsequent dead turns (when `observe_pre_step` skips dead seats).
    #[test]
    fn elimination_turn_accepted_upgrades_consumed_once_matched_and_unmatched() {
        let mut s = synthetic_six_player_state(60010);
        // Pick two distinct naturally drawn gold+cavalry seats without modifying `setup.players`.
        let eligible: Vec<PlayerId> = s
            .players
            .iter()
            .filter(|p| {
                !data::no_gold_rules(s.setup.rule_experiments.faction_rules_off, p.faction)
                    && p.faction != Faction::Aztecs
            })
            .map(|p| p.id)
            .collect();
        assert!(eligible.len() >= 2);
        let seat_matched = eligible[0];
        let seat_unmatched = eligible[1];

        let mut cav_matched = UnitId(0);
        let mut cav_unmatched = UnitId(0);
        for &(pid, is_matched) in &[(seat_matched, true), (seat_unmatched, false)] {
            let cid = CityId(u32::from(pid.0) + 1);
            let off = s.cities[&cid].pos.to_offset();
            let iron_tile = Hex::from_offset(off.0 + 1, off.1);
            let oil_tile = Hex::from_offset(off.0, off.1 + 1);
            grant_techs_through_era(&mut s, pid, 4);
            s.player_mut(pid).techs.insert(TechId::Combustion);
            s.player_mut(pid).techs.insert(TechId::Automobile);
            place_resource(
                &mut s,
                iron_tile,
                Some(pid),
                Some(cid),
                Resource::Iron,
                true,
            );
            place_resource(&mut s, oil_tile, Some(pid), Some(cid), Resource::Oil, true);
            {
                let c = s.cities.get_mut(&cid).unwrap();
                c.buildings.insert(BuildingKind::Forge);
                c.buildings.insert(BuildingKind::Factory);
            }
            let cav = add_unit(&mut s, pid, UnitKind::Cavalry, iron_tile);
            if is_matched {
                cav_matched = cav;
            } else {
                cav_unmatched = cav;
            }
        }

        let mut turn1_orders = BTreeMap::new();
        turn1_orders.insert(seat_matched, vec![Order::UpgradeUnit { unit: cav_matched }]);
        turn1_orders.insert(
            seat_unmatched,
            vec![Order::UpgradeUnit {
                unit: cav_unmatched,
            }],
        );
        assert!(validate_orders(&s, seat_matched, &turn1_orders[&seat_matched]).is_empty());
        assert!(validate_orders(&s, seat_unmatched, &turn1_orders[&seat_unmatched]).is_empty());

        let no_ignore = [false; 8];
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1: Both seats submit accepted Cavalry -> EarlyTank upgrades.
        // Simulate simultaneous elimination of BOTH seats on Turn 1:
        // - `seat_matched` has a matching `Event::UnitUpgraded` before elimination;
        // - `seat_unmatched` has NO matching `Event::UnitUpgraded` (e.g. unit/seat lost before upgrade).
        obs.observe_pre_step(&s, &turn1_orders);
        let (mut s_after, mut ev1) = resolve_turn(&s, &turn1_orders);
        ev1.retain(|e| {
            !matches!(
                e,
                Event::UnitUpgraded { owner, .. } if *owner == seat_unmatched
            )
        });
        assert!(ev1.iter().any(|e| matches!(
            e,
            Event::UnitUpgraded { owner, to: UnitKind::EarlyTank, .. } if *owner == seat_matched
        )));
        // Eliminate both seats at end of Turn 1.
        for dead in [seat_matched, seat_unmatched] {
            s_after.player_mut(dead).alive = false;
            s_after.cities.retain(|_, c| c.owner != dead);
            s_after.units.retain(|_, u| u.owner != dead);
        }
        obs.observe_post_step(1, &s_after, &ev1);

        // Turns 2, 3, 4: Run 3 further steps with BOTH seats dead.
        let empty = BTreeMap::new();
        let mut cur = s_after;
        for t in 2..=4 {
            obs.observe_pre_step(&cur, &empty);
            let (next, ev) = resolve_turn(&cur, &empty);
            obs.observe_post_step(t, &next, &ev);
            cur = next;
        }

        let tel = obs.finish();
        let matched = &tel.seats[&seat_matched.0];
        let unmatched = &tel.seats[&seat_unmatched.0];
        assert!(matched.invariants.all_zero(), "{:?}", matched.invariants);
        assert!(
            unmatched.invariants.all_zero(),
            "{:?}",
            unmatched.invariants
        );
        assert_eq!(matched.living_turns_observed, 1);
        assert_eq!(unmatched.living_turns_observed, 1);
        assert_eq!(
            matched
                .orders_and_completions
                .machines_upgrade_from_non_machine_orders_accepted_preturn_proj,
            1
        );
        assert_eq!(
            matched
                .orders_and_completions
                .machines_upgraded_from_steel_unit,
            1
        );
        assert_eq!(
            matched
                .options_and_blockers
                .turns_submitted_vs_resolved_machines_upgrade_mismatch,
            0,
            "matched elimination-turn upgrade must produce 0 mismatches across subsequent dead turns"
        );
        assert_eq!(
            unmatched
                .orders_and_completions
                .machines_upgrade_from_non_machine_orders_accepted_preturn_proj,
            1
        );
        assert_eq!(
            unmatched
                .orders_and_completions
                .machines_upgraded_from_steel_unit,
            0
        );
        assert_eq!(
            unmatched
                .options_and_blockers
                .turns_submitted_vs_resolved_machines_upgrade_mismatch,
            1,
            "unmatched elimination-turn upgrade must record exactly 1 mismatch on the elimination turn and 0 on subsequent dead turns"
        );
    }

    /// Audit of `machines_train_queue_auto_starts_resolved_*`:
    /// - Repeat same unit popped from `production_queue` after exact-item completion -> counted (1).
    /// - Separate `BuyItem(EarlyTank)` while city continues unfinished `EarlyTank` (no queue) -> 0.
    /// - Non-queue automatic transition into `EarlyTank` (empty queue, no explicit order) -> 0.
    /// - Transferred/captured city (`Event::CityCaptured`) -> 0.
    #[test]
    fn queue_auto_start_repeat_same_unit_vs_captured_city_and_non_queue_transition() {
        let mut s = synthetic_six_player_state(60011);
        let me = first_gold_using_seat(&s);
        let other = PlayerId((me.0 + 1) % 6);
        let cid = CityId(u32::from(me.0) + 1);
        let off = s.cities[&cid].pos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);

        grant_techs_through_era(&mut s, me, 4);
        s.player_mut(me).techs.insert(TechId::Combustion);
        s.player_mut(me).techs.insert(TechId::Automobile);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        // Add a second working Forge + Factory city so 2 Machines units can be held simultaneously.
        let cid2 = CityId(20);
        let pos2 = Hex::from_offset(off.0 + 3, off.1);
        let mut c2 = s.cities[&cid].clone();
        c2.id = cid2;
        c2.name = "SecondCity".into();
        c2.pos = pos2;
        c2.is_capital = false;
        c2.original_capital = false;
        s.cities.insert(cid2, c2);
        claim_radius_1(&mut s, cid2, me, pos2);
        for c_id in [cid, cid2] {
            let c = s.cities.get_mut(&c_id).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }

        let early_tank = ProductionItem::Unit {
            unit: UnitKind::EarlyTank,
        };
        let no_ignore = [false; 8];
        let empty = BTreeMap::new();
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();

        // Turn 1 (repeat same unit from queue): City 1 finishes EarlyTank via Production with
        // `[EarlyTank]` queued behind it -> must pop queue and count +1.
        {
            let cost = economy::city_production_cost(&s, &s.cities[&cid], early_tank);
            let c = s.cities.get_mut(&cid).unwrap();
            c.producing = Some(early_tank);
            c.production_stored = cost;
            c.production_queue = vec![early_tank];
        }
        obs.observe_pre_step(&s, &empty);
        let (mut s2, ev1) = resolve_turn(&s, &empty);
        obs.observe_post_step(1, &s2, &ev1);
        assert_eq!(s2.cities[&cid].producing, Some(early_tank));
        assert!(s2.cities[&cid].production_queue.is_empty());

        // Turn 2 (separate BuyItem while continuing unfinished EarlyTank with empty queue):
        // Give 3rd Forge+Factory so BuyItem is legal alongside 1 active + 1 reserved EarlyTank.
        let cid3 = CityId(21);
        let pos3 = Hex::from_offset(off.0, off.1 + 3);
        let mut c3 = s2.cities[&cid].clone();
        c3.id = cid3;
        c3.name = "ThirdCity".into();
        c3.pos = pos3;
        c3.is_capital = false;
        c3.original_capital = false;
        c3.producing = None;
        c3.production_stored = 0;
        c3.production_queue.clear();
        s2.cities.insert(cid3, c3);
        claim_radius_1(&mut s2, cid3, me, pos3);
        // Ensure City 1 won't complete EarlyTank this turn, and buy EarlyTank in City 1.
        s2.cities.get_mut(&cid).unwrap().production_stored = 0;
        let mut buy_orders = BTreeMap::new();
        buy_orders.insert(
            me,
            vec![Order::BuyItem {
                city: cid,
                item: early_tank,
            }],
        );
        assert!(validate_orders(&s2, me, &buy_orders[&me]).is_empty());
        obs.observe_pre_step(&s2, &buy_orders);
        let (s3, ev2) = resolve_turn(&s2, &buy_orders);
        obs.observe_post_step(2, &s3, &ev2);

        // Turn 3 (non-queue transition in City 2: producing becomes EarlyTank without EarlyTank in queue).
        obs.observe_pre_step(&s3, &empty);
        let mut s4_synth = s3.clone();
        s4_synth.turn += 1;
        s4_synth.cities.get_mut(&cid2).unwrap().producing = Some(early_tank);
        obs.observe_post_step(3, &s4_synth, &[]);

        // Turn 4 (captured/transferred city with `Event::CityCaptured` even if queue shrunk).
        s4_synth.cities.get_mut(&cid3).unwrap().production_queue = vec![early_tank];
        obs.observe_pre_step(&s4_synth, &empty);
        let mut s5_synth = s4_synth.clone();
        s5_synth.turn += 1;
        s5_synth.cities.get_mut(&cid3).unwrap().producing = Some(early_tank);
        s5_synth
            .cities
            .get_mut(&cid3)
            .unwrap()
            .production_queue
            .clear();
        let cap_events = vec![Event::CityCaptured {
            city: cid3,
            from: other,
            to: me,
            bounty: None,
            walled: false,
        }];
        obs.observe_post_step(4, &s5_synth, &cap_events);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        assert_eq!(
            seat.orders_and_completions
                .machines_train_queue_auto_starts_resolved_land,
            1,
            "only the genuine repeat-same-unit queue pop on Turn 1 must count"
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_train_queue_auto_starts_resolved_air,
            0
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_completed_production_land,
            1
        );
        assert_eq!(seat.orders_and_completions.machines_bought_land, 1);
    }

    /// N1 regression (review 2d8d4a68): an accepted `Order::UpgradeSiege` earlier in the same
    /// order list consumes 1 spare Steel and must be projected (`su.siege = true`) before
    /// classifying a later `Order::UpgradeUnit`. With 1 spare Steel, Oil, working Factory, and
    /// Niter, `[UpgradeSiege(Archer), UpgradeUnit(Pikeman)]` is fully valid and resolves Pikeman
    /// to Musketman (NOT MechanisedInfantry); the observer must NOT record a submitted Machines
    /// upgrade or set `first_machines_net_new_accepted_order_turn`.
    #[test]
    fn n1_accepted_upgrade_siege_projected_before_later_unit_upgrade() {
        let mut s = synthetic_six_player_state(60012);
        let me = first_gold_using_seat(&s);
        let cid = CityId(u32::from(me.0) + 1);
        let off = s.cities[&cid].pos.to_offset();
        let iron_tile = Hex::from_offset(off.0 + 1, off.1);
        let oil_tile = Hex::from_offset(off.0, off.1 + 1);
        let niter_tile = Hex::from_offset(off.0 - 1, off.1);

        // World War + MechanisedWarfare (Pikeman -> Musketman -> Rifleman -> TrenchInfantry ->
        // Infantry -> MechanisedInfantry; with 0 Munitions Works and 1 Niter, losing the 1 spare
        // Steel to UpgradeSiege stops the upgrade cleanly at Musketman!).
        grant_techs_through_era(&mut s, me, 6);
        s.player_mut(me).techs.insert(TechId::MechanisedWarfare);
        place_resource(&mut s, iron_tile, Some(me), Some(cid), Resource::Iron, true);
        place_resource(&mut s, oil_tile, Some(me), Some(cid), Resource::Oil, true);
        place_resource(
            &mut s,
            niter_tile,
            Some(me),
            Some(cid),
            Resource::Niter,
            true,
        );
        {
            let c = s.cities.get_mut(&cid).unwrap();
            c.buildings.insert(BuildingKind::Forge);
            c.buildings.insert(BuildingKind::Factory);
        }
        s.player_mut(me).gold = 5000;
        let archer = add_unit(&mut s, me, UnitKind::Archer, iron_tile);
        let pikeman = add_unit(&mut s, me, UnitKind::Pikeman, oil_tile);

        // Confirm preconditions: 1 spare Steel before orders, and BOTH orders validate cleanly.
        assert_eq!(industry::supply_summary(&s, me).steel_spare(), 1);
        let mut orders = BTreeMap::new();
        orders.insert(
            me,
            vec![
                Order::UpgradeSiege { unit: archer },
                Order::UpgradeUnit { unit: pikeman },
            ],
        );
        assert!(
            validate_orders(&s, me, &orders[&me]).is_empty(),
            "N1 batch must pass core validation: {:?}",
            validate_orders(&s, me, &orders[&me])
        );

        let no_ignore = [false; 8];
        let mut obs = Observer::new(&s, None, &no_ignore).unwrap();
        obs.observe_pre_step(&s, &orders);
        let (s_after, ev) = resolve_turn(&s, &orders);
        obs.observe_post_step(1, &s_after, &ev);

        // Confirm core actually upgraded Pikeman to Musketman (NOT MechanisedInfantry).
        assert_eq!(s_after.units[&pikeman].kind, UnitKind::Musketman);
        assert!(s_after.units[&archer].siege);

        let tel = obs.finish();
        let seat = &tel.seats[&me.0];
        assert!(seat.invariants.all_zero(), "{:?}", seat.invariants);
        assert_eq!(
            seat.orders_and_completions.upgrade_siege_orders_submitted,
            1
        );
        assert_eq!(
            seat.orders_and_completions.upgrade_siege_orders_succeeded,
            1
        );
        assert_eq!(
            seat.orders_and_completions
                .machines_upgrade_from_non_machine_orders_accepted_preturn_proj,
            0,
            "projected UpgradeSiege consumed the 1 spare Steel so Pikeman stops at Musketman"
        );
        assert_eq!(
            seat.orders_and_completions.machines_total_new_acquisitions,
            0
        );
        assert_eq!(seat.timing.first_machines_net_new_accepted_order_turn, None);
        assert_eq!(seat.timing.first_machines_raw_submitted_order_turn, None);
        assert_eq!(
            seat.options_and_blockers
                .turns_submitted_vs_resolved_machines_upgrade_mismatch,
            0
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
