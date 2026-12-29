import { expect, it } from 'vitest';
import { backlash, backlashText, limitedWarLines, noDealText, occupiedLine, settlementTerms } from './limitedWars';
import type { ClaimView, PlayerView, WarFront } from './types';

const claim = (city: number, legal: number, holder: number, points = 1): ClaimView => ({ city, name: `City ${city}`, legal, holder, points, kept: legal !== holder }) as ClaimView;
const tired = (turns: number, units = 0, cities = 0) => ({ turns, units, cities, total: Math.min(100, turns + units + cities), overrun: false });
function world(front: Partial<WarFront> = {}, conquests: { team: number; points: number }[] = []): PlayerView {
  const war = {
    enemy: 1, mine: tired(24, 16), theirs: tired(24, 4, 30), ends_turn: null, joiners: [2], enemy_joiners: [],
    cities: [claim(10, 1, 0), claim(11, 1, 0, 2), claim(12, 0, 1), claim(13, 1, 1, 2)], ...front,
  };
  return {
    me: 0, team: 0, turn: 40,
    players: [{ id: 0, team: 0, faction: 'Rome', name: 'You', alive: true }, { id: 1, team: 1, faction: 'Celts', name: 'AI 1', alive: true }, { id: 2, team: 2, faction: 'Egypt', name: 'AI 2', alive: true }],
    cities: war.cities.map((c) => ({ id: c.city, name: c.name, owner: c.holder })), standings: [], tiles: [],
    diplomacy: { relations: [], actions: [], proposals: [], limited: { target: 3, memory: 20, gold_percent: 20, conquests, wars: [war] } },
  } as unknown as PlayerView;
}
const front = (v: PlayerView) => v.diplomacy.limited!.wars![0]!;

it('counts only the cities each side would gain as its conquests', () => {
  const v = world({}, [{ team: 0, points: 1 }]);
  expect(backlash(v, front(v), [])).toEqual([]);
  expect(backlash(v, front(v), [10, 11])).toEqual([{ team: 0, before: 1, after: 4, target: 3, joiners: [2] }]);
  expect(backlash(v, front(v), [12]).map((b) => [b.team, b.after])).toEqual([[1, 1]]);
});

it('says when greed would unite the neighbors', () => {
  const v = world();
  expect(backlashText(v, backlash(v, front(v), [10])[0]!)).toBe('Your conquests: 0 → 1. Neighbors may unite against you at 3.');
  expect(backlashText(v, backlash(v, front(v), [10, 11])[0]!)).toMatch(/^Your conquests: 0 → 3\. Neighbors may unite against you: .+\.$/);
  const alone = world({ joiners: [] });
  expect(backlashText(alone, backlash(alone, front(alone), [10, 11])[0]!)).toContain('none can reach you');
});

it('reads an offer as what you keep, give back and lose', () => {
  const v = world();
  const claims = front(v).cities!.map(({ city, legal, holder }) => ({ city, legal, holder }));
  const lines = settlementTerms(v, { from: 1, to: 0, proposer: 1, settlement: { cities: [10], claims: claims.slice(0, 3) } } as never);
  expect(lines.map((l) => l.text)).toEqual(expect.arrayContaining(['You keep City 10.', 'You give back City 11.', 'You get back City 12.']));
});

it('explains weariness, the deadline and whose city it is', () => {
  const v = world();
  expect(limitedWarLines(v, 1)[0]).toBe('War weariness: you 40, they 58 of 100. It costs you 20% of your cities’ Gold.');
  expect(noDealText(front(v))).toContain('(now 58)');
  expect(noDealText({ ...front(v), ends_turn: 42 })).toContain('at the end of turn 42, signed or not');
  expect(occupiedLine(v, { owner: 1, occupied_from: 0 } as never)).toContain('belongs to you');
  expect(limitedWarLines({ ...v, diplomacy: { ...v.diplomacy, limited: undefined } } as PlayerView, 1)).toEqual([]);
});
