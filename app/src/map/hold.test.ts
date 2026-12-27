import { expect, it, vi } from 'vitest';
import type { PlayerView } from '../types';
import { type Held, holding } from './hold';
import { drawResourceIcons } from './resourceIcons';
import { foldedBonuses } from './yieldIcons';

vi.mock('../icons', async (original) => ({ ...await original<object>(), resourceArtSprite: () => ({ width: 32, height: 32 }) }));
const cover = { x: 380, y: 200, w: 40, h: 100 };

it('a place is kept while the view moves, grows with the hexes, and is chosen again at rest', () => {
  const places = new Map<string, Held>(), scaled = (at: number, by: number) => at * by;
  const at = (moves: boolean, r: number, place: number, mark = 'a', tile = 1) => holding(places, mark, moves)(tile, r, () => place, scaled);
  expect(at(false, 50, 10)).toBe(10);
  expect(at(true, 50, 20)).toBe(10);
  expect(at(true, 100, 20)).toBe(20);
  // Kept from the size it was chosen at, so that a long zoom does not add up.
  expect(at(true, 50, 99)).toBe(10);
  expect(at(true, 50, 7, 'b')).toBe(7);
  expect(at(true, 50, 8, 'a', 2)).toBe(8);
  expect(at(false, 50, 30)).toBe(30);
  expect(at(true, 50, 40)).toBe(30);
});

it('a resource stays on its spot while a piece passes over it, and makes way once the view rests', () => {
  const images: number[][] = [];
  const ctx = new Proxy({} as Record<PropertyKey, unknown>, { get: (t, k) => t[k] ?? ((...a: number[]) => { if (k === 'drawImage') images.push(a.slice(1, 3)); }), set: (t, k, v) => { t[k] = v; return true; } }) as unknown as CanvasRenderingContext2D;
  const tiles = [{ explored: true, visible: true, terrain: 'Grassland', resource: 'Wheat', owner: null }];
  const view = { me: 0, width: 1, height: 1, tiles, units: [], cities: [], players: [] } as unknown as PlayerView, places = new Map<string, Held>();
  const at = (over: boolean, moves: boolean) => {
    images.length = 0;
    drawResourceIcons(ctx, view, { x: 0, y: 0, zoom: 1.25 }, 800, 600, 1, 'atlas', [], [], undefined, over ? [cover] : [], holding(places, 'resource', moves));
    return images.at(-1);
  };
  const start = at(false, true);
  expect(start).toBeDefined();
  expect(at(true, true)).toEqual(start);
  const aside = at(true, false);
  expect(aside).not.toEqual(start);
  expect(at(false, true)).toEqual(aside);
});

it('a wonder keeps its bonus among the yield icons, or on its own badge, while the view moves', () => {
  const places = new Map<string, Held>(), tile = { index: 0, yields: [{ kind: 'food' as const, value: 1 }], bonus: 'food' as const, faded: false };
  const folds = (over: boolean, moves: boolean) => foldedBonuses([tile], { x: 0, y: 0, zoom: 1.8 }, 800, 600, 1, [], over ? [{ x: 300, y: 200, w: 200, h: 200 }] : [], holding(places, 'bonus', moves)).has(0);
  expect([folds(false, true), folds(true, true), folds(true, false), folds(false, true)]).toEqual([true, true, false, false]);
});
