// Limited wars (Beta, core `limited_wars`): what a Peace settles, in words. Shared by the desktop
// peace table, the phone's, and every surface that reads an offer. Pure: the browser tests import it without a bundler.
import type { ForYou } from './diplomacyTerms';
import { headNameIfMet, headNamesIfMet } from './empires';
import { possessiveName, upperFirst } from './plural';
import type { CityId, CityView, ClaimView, LimitedWarsView, PeaceProposal, PlayerView, TeamId, WarFront, Weariness } from './types';

export const limitedWars = (view: PlayerView): LimitedWarsView | undefined => view.diplomacy?.limited;
export const warFront = (view: PlayerView, enemy: TeamId): WarFront | undefined => limitedWars(view)?.wars?.find((w) => w.enemy === enemy);
/** The War with `team` when its Peace is about cities: some are occupied, the offer names some, or this game has no
 *  other deals. Otherwise Peace is an ordinary deal, for Gold or Food if you like. */
export function settlementFront(view: PlayerView, team: TeamId, offer?: Pick<PeaceProposal, 'settlement'> | null): WarFront | undefined {
  const front = warFront(view, team);
  return front && (!view.diplomacy.deals || !!offer?.settlement?.claims.length || (front.cities ?? []).some((c) => c.holder !== c.legal)) ? front : undefined;
}
export const isOccupied = (c: Pick<CityView, 'occupied_from'>): boolean => c.occupied_from != null;

const teamOf = (view: PlayerView, player: number): TeamId | undefined => view.players.find((p) => p.id === player)?.team;
export const ours = (view: PlayerView, player: number) => teamOf(view, player) === view.team;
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

/** "Your conquests: 1 → 3. At 3, neighbours may unite against you: the Celts and Rome." */
export function backlashText(view: PlayerView, b: Backlash): string {
  const mine = b.team === view.team;
  const whose = mine ? 'Your conquests' : `${possessiveName(upperFirst(headNameIfMet(view, b.team)))} conquests`;
  const them = mine ? 'you' : 'them';
  const names = headNamesIfMet(view, b.joiners, 'you');
  const risk = b.after < b.target ? `Neighbours may unite against ${them} at ${b.target}.`
    : names.length ? `Neighbours may unite against ${them}: ${list(names)}.` : `Neighbours would unite against ${them}, but none can reach ${them}.`;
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
    // A city asked for goes to the proposer's side (`backlash` reads an unoccupied city as ours to gain).
    const asked = known.filter((c) => c.holder === c.legal && s.cities.includes(c.city)).reduce((n, c) => n + c.points, 0);
    const taken = backlash(view, { ...front, cities: known.filter((c) => c.holder !== c.legal) }, s.cities);
    for (const team of [view.team, other]) {
      const gain = (taken.find((b) => b.team === team)?.after ?? conquestPoints(view, team)) + (team === p.from ? asked : 0), before = conquestPoints(view, team);
      if (gain === before) continue;
      const joiners = (team === view.team ? front.joiners : front.enemy_joiners) ?? [];
      out.push({ tone: team === view.team ? 'cost' : 'note', text: backlashText(view, { team, before, after: gain, target: limitedWars(view)?.target ?? 0, joiners }) });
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
export function noDealText(view: PlayerView, front: WarFront): string {
  if (front.waits) return 'Peace can’t come by itself while either side holds its victory target.';
  if (front.ends_turn != null) {
    const taken = (front.cities ?? []).filter((c) => c.holder !== c.legal);
    const names = (cs: ClaimView[]) => list(cs.map((c) => c.name));
    const mine = taken.filter((c) => c.kept && ours(view, c.holder)), theirs = taken.filter((c) => c.kept && !ours(view, c.holder)), home = taken.filter((c) => !c.kept);
    return [`Peace comes at the end of turn ${front.ends_turn}.`, taken.length === 0 && 'No city changes hands.', mine.length > 0 && `You keep ${names(mine)}.`,
      theirs.length > 0 && `They keep ${names(theirs)}.`, home.length > 0 && `${names(home)} ${home.length === 1 ? 'goes' : 'go'} back to ${home.length === 1 ? 'its owner' : 'their owners'}.`].filter(Boolean).join(' ');
  }
  const most = Math.max(front.mine.total, front.theirs.total);
  return `At 100 weariness on either side (now ${most}), Peace comes two turns later. Each side keeps what it occupies.`;
}

/** The War's place in the Diplomacy panel: how tired each side is, and what it costs you. */
export function warWearinessLine(view: PlayerView, front: WarFront): string {
  const gold = limitedWars(view)?.gold_percent ?? 0;
  return `War weariness: you ${front.mine.total}, they ${front.theirs.total} of 100.${gold > 0 && front.mine.total > 0 ? ` Your wars cost ${gold}% of your cities’ Gold.` : ''}`;
}

/** Limited wars: an empire's own lines in the Diplomacy panel: its War with you, and the conquests its neighbours count. */
export function limitedWarLines(view: PlayerView, team: TeamId): string[] {
  const limited = limitedWars(view);
  if (!limited) return [];
  const front = warFront(view, team), points = conquestPoints(view, team);
  return [
    ...(front ? [warWearinessLine(view, front), noDealText(view, front)] : []),
    ...(points > 0 ? [`Conquests in the last ${limited.memory} turns: ${points}. At ${limited.target}, neighbours may unite against them.`] : []),
  ];
}

/** Who a city belongs to while another army holds it: "Occupied: belongs to France until Peace". */
export function occupiedLine(view: PlayerView, city: Pick<CityView, 'occupied_from' | 'owner'>): string | null {
  if (city.occupied_from == null) return null;
  const owner = city.occupied_from === view.me ? 'you' : headNameIfMet(view, teamOf(view, city.occupied_from) ?? -1);
  return `Occupied. It belongs to ${owner} until Peace settles it, and pays nobody.`;
}

/** A queued settlement in a line: what it does to the occupied cities. */
export const settledCount = (n: number) => (n === 0 ? 'no city changes hands' : `${n === 1 ? '1 city changes' : `${n} cities change`} hands`);
