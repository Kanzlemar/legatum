// Limited wars (Beta, core `limited_wars`): what a Peace settles, in words, and the settlement being drafted. Shared by
// the desktop peace table, the phone's, and every surface that reads an offer. Pure apart from the draft hook: no JSX.
import { useMemo, useState } from 'react';
import { queueDiplomacy } from './diplomacy';
import type { ForYou } from './diplomacyTerms';
import { empireMembers, headNameIfMet, headNamesIfMet } from './empires';
import { useGame } from './store';
import type { CityId, CityView, ClaimView, DiplomaticAction, LimitedWarsView, Order, PeaceProposal, PlayerView, TeamId, WarFront, Weariness } from './types';

export const limitedWars = (view: PlayerView): LimitedWarsView | undefined => view.diplomacy?.limited;
export const warFront = (view: PlayerView, enemy: TeamId): WarFront | undefined => limitedWars(view)?.wars?.find((w) => w.enemy === enemy);
export const isOccupied = (c: Pick<CityView, 'occupied_from'>): boolean => c.occupied_from != null;

const teamOf = (view: PlayerView, player: number): TeamId | undefined => view.players.find((p) => p.id === player)?.team;
const ours = (view: PlayerView, player: number) => teamOf(view, player) === view.team;
const list = (names: string[]) => (names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`);

/** "Limited wars": a team's remembered conquest points. */
export const conquestPoints = (view: PlayerView, team: TeamId): number => limitedWars(view)?.conquests?.find((c) => c.team === team)?.points ?? 0;

export interface Backlash { team: TeamId; before: number; after: number; target: number; joiners: TeamId[] }
/** What the settlement's annexed `cities` do to each side's conquest points: only a side that gains any. */
export function backlash(view: PlayerView, front: WarFront, cities: readonly CityId[]): Backlash[] {
  const target = limitedWars(view)?.target ?? 0;
  const gained = (us: boolean) => (front.cities ?? []).filter((c) => cities.includes(c.city) && (c.holder === c.legal || ours(view, c.holder)) === us)
    .reduce((n, c) => n + c.points, 0);
  return [
    { team: view.team, add: gained(true), joiners: front.joiners ?? [] },
    { team: front.enemy, add: gained(false), joiners: front.enemy_joiners ?? [] },
  ].filter((b) => b.add > 0).map(({ team, add, joiners }) => {
    const before = conquestPoints(view, team);
    return { team, before, after: before + add, target, joiners };
  });
}

/** "Your conquests: 1 → 3. At 3, neighbors may unite against you: the Celts and Rome." */
export function backlashText(view: PlayerView, b: Backlash): string {
  const mine = b.team === view.team;
  const whose = mine ? 'Your conquests' : `Conquests of ${headNameIfMet(view, b.team)}`;
  const them = mine ? 'you' : 'them';
  const names = headNamesIfMet(view, b.joiners, 'you');
  const risk = b.after < b.target ? `Neighbors may unite against ${them} at ${b.target}.`
    : names.length ? `Neighbors may unite against ${them}: ${list(names)}.` : `Enough to unite the neighbors against ${them}, but none can reach ${them}.`;
  return `${whose}: ${b.before} → ${b.after}. ${risk}`;
}

/** A Peace offer's cities as the viewer's gains and costs. Nothing for an offer without occupied or asked-for cities. */
export function settlementTerms(view: PlayerView, p: Pick<PeaceProposal, 'settlement' | 'from' | 'to' | 'proposer'>): ForYou[] {
  const s = p.settlement;
  if (!s?.claims.length) return [];
  const name = (id: CityId) => view.cities.find((c) => c.id === id)?.name ?? 'A city';
  const rows: Record<string, { tone: ForYou['tone']; ids: CityId[] }> = {};
  const add = (key: string, tone: ForYou['tone'], id: CityId) => { (rows[key] ??= { tone, ids: [] }).ids.push(id); };
  for (const c of s.claims) {
    const theirs = !ours(view, c.legal), held = c.holder !== c.legal;
    if (s.cities.includes(c.city)) add(held ? (theirs ? 'You keep' : 'They keep') : theirs ? 'You also get' : 'You also give up', theirs ? 'gain' : 'cost', c.city);
    else add(theirs ? 'You give back' : 'You get back', theirs ? 'cost' : 'gain', c.city);
  }
  const out: ForYou[] = Object.entries(rows).map(([verb, { tone, ids }]) => ({ tone, text: `${verb} ${list(ids.map(name))}.` }));
  const other = p.from === view.team ? p.to : p.from;
  const front = warFront(view, other);
  // Core prices the cities we can see from our side; a city they ask us for is worth 2, as every unoccupied one is.
  if (front) {
    const known: ClaimView[] = s.claims.map((c) => front.cities?.find((x) => x.city === c.city) ?? { ...c, name: name(c.city), points: 2 });
    const priced = { ...front, cities: known };
    const asked = (c: ClaimView) => c.holder === c.legal && s.cities.includes(c.city);
    for (const b of backlash(view, { ...priced, cities: known.filter((c) => !asked(c)) }, s.cities)) {
      const extra = b.team === p.from ? known.filter(asked).reduce((n, c) => n + c.points, 0) : 0;
      out.push({ tone: b.team === view.team ? 'cost' : 'note', text: backlashText(view, { ...b, after: b.after + extra }) });
    }
  }
  return out;
}

/** "40 of 100: 8 turns 24, 4 units lost 16": where a side's weariness comes from (pillar 5). */
export function wearinessParts(w: Weariness): string {
  if (w.overrun) return 'every city is occupied';
  const parts = ([['turns', w.turns], ['units lost', w.units], ['cities lost', w.cities]] as const).filter(([, n]) => n > 0).map(([k, n]) => `${k} ${n}`);
  return parts.join(' · ') || 'none yet';
}

/** What happens if nobody signs, for the war with this enemy. */
export function noDealText(front: WarFront): string {
  if (front.ends_turn != null) return `Peace comes at the end of turn ${front.ends_turn}, signed or not. Each side then keeps the cities it took before Peace was announced and still holds.`;
  const most = Math.max(front.mine.total, front.theirs.total);
  return `At 100 weariness on either side, Peace comes by itself two turns later (now ${most}). Each side then keeps what it occupies.`;
}

/** The War's place in the Diplomacy panel: how tired each side is, and what it costs you. */
export function warWearinessLine(view: PlayerView, front: WarFront): string {
  const gold = limitedWars(view)?.gold_percent ?? 0;
  return `War weariness: you ${front.mine.total}, they ${front.theirs.total} of 100.${gold > 0 ? ` It costs you ${gold}% of your cities’ Gold.` : ''}`;
}

/** Limited wars: an empire's own lines in the Diplomacy panel: its War with you, and the conquests its neighbors count. */
export function limitedWarLines(view: PlayerView, team: TeamId): string[] {
  const limited = limitedWars(view);
  if (!limited) return [];
  const front = warFront(view, team), points = conquestPoints(view, team);
  return [
    ...(front ? [warWearinessLine(view, front), noDealText(front)] : []),
    ...(points > 0 ? [`Conquests in the last ${limited.memory} turns: ${points}. At ${limited.target}, its neighbors may unite against it.`] : []),
  ];
}

/** Who a city belongs to while another army holds it: "Occupied: belongs to France until Peace". */
export function occupiedLine(view: PlayerView, city: Pick<CityView, 'occupied_from' | 'owner'>): string | null {
  if (city.occupied_from == null) return null;
  const owner = city.occupied_from === view.me ? 'you' : headNameIfMet(view, teamOf(view, city.occupied_from) ?? -1);
  return `Occupied. It belongs to ${owner} until Peace settles it, and pays nobody.`;
}

export type SettlementAnswer = 'yes' | 'no' | 'human' | 'unknown';

export interface SettlementDraft {
  front: WarFront;
  held: ClaimView[]; lost: ClaimView[]; others: ClaimView[];
  cities: CityId[];
  toggle(city: CityId): void;
  answer: SettlementAnswer;
  backlash: Backlash[];
  action: DiplomaticAction | undefined;
  blocked: string | null;
  /** The table shows their open offer exactly: there is nothing new to send. */
  unchanged: boolean;
  propose(): boolean;
}

/** The settlement on the table with `team`: it opens on their offer, else on each side keeping what it holds. */
export function useSettlementDraft(view: PlayerView, front: WarFront, offer?: PeaceProposal): SettlementDraft {
  const client = useGame((s) => s.client);
  const queued = useGame((s) => (s.orders[s.seat] ?? []).find((o): o is Extract<Order, { type: 'ProposeSettlement' }> => o.type === 'ProposeSettlement' && o.to === front.enemy));
  const all = front.cities ?? [];
  const theirs = offer?.settlement?.cities;
  const [cities, setCities] = useState<CityId[]>(() => queued?.cities
    ?? (theirs ? theirs.filter((id) => all.some((c) => c.city === id)) : all.filter((c) => c.kept).map((c) => c.city)));
  const held = all.filter((c) => c.holder !== c.legal && ours(view, c.holder));
  const lost = all.filter((c) => c.holder !== c.legal && !ours(view, c.holder));
  const others = all.filter((c) => c.holder === c.legal);
  const action = view.diplomacy.actions.find((a) => a.order.type === 'ProposeTreaty' && a.order.kind === 'Peace' && a.order.to === front.enemy);
  const lead = empireMembers(view, front.enemy).find((p) => !p.is_human);
  const key = [...cities].sort((a, b) => a - b).join(',');
  const answer = useMemo<SettlementAnswer>(() => {
    if (!lead) return 'human';
    const says = client?.settlementAnswer?.(view.me, lead.id, cities);
    return says == null ? 'unknown' : says ? 'yes' : 'no';
  }, [client, view, lead?.id, key]);
  const blocked = view.finished ? 'The game is over' : action?.blocked_reason ?? (action ? null : 'Peace can’t be offered now');
  const unchanged = !!theirs && [...theirs].sort((a, b) => a - b).join(',') === key;
  return {
    front, held, lost, others, cities, answer, action, blocked, unchanged,
    toggle: (city) => setCities((now) => (now.includes(city) ? now.filter((c) => c !== city) : [...now, city])),
    backlash: backlash(view, front, cities),
    propose: () => {
      if (blocked || unchanged) return false;
      const order: Order = { type: 'ProposeSettlement', to: front.enemy, cities: [...cities].sort((a, b) => a - b) };
      useGame.getState().editOrders((orders) => queueDiplomacy(orders, order, view));
      return true;
    },
  };
}

/** A queued settlement in a line: what it does to the occupied cities. */
export const settledCount = (n: number) => (n === 0 ? 'every occupied city goes home' : `settles ${n === 1 ? '1 city' : `${n} cities`}`);
