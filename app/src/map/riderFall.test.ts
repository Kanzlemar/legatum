import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, it } from 'vitest';

type P = [number, number, number];
const HAND = 27, WEAPON = 30;

/** Where each holds his weapon at rest, on the packs that `tools/art/tabletop/units/riders_late.py` makes. */
it.each<[string, P]>([['cavalry', [-9.73, -7.73, 40.77]], ['cuirassier', [-12.75, -4.5, 38.36]]])('lets the %s lose his weapon without a jump as he falls', (unit, grip) => {
  const pack = resolve(__dirname, `../../../assets/tabletop/unit-${unit}`), { bones, clips: { fall } } = JSON.parse(readFileSync(resolve(pack, 'manifest.json'), 'utf8'));
  const raw = readFileSync(resolve(pack, 'poses.f32'));
  const at = (i: number, bone: number) => [0, 1, 2].map((r) => { const k = ((fall.first + i) * bones + bone) * 12 + r * 4, m = [0, 1, 2, 3].map((c) => raw.readFloatLE((k + c) * 4)); return m[0]! * grip[0] + m[1]! * grip[1] + m[2]! * grip[2] + m[3]!; }) as P;
  const apart = (a: P, b: P) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
  let freed = 0, last = 0;
  for (let i = 1; i < fall.count; i++) {
    const step = apart(at(i, WEAPON), at(i - 1, WEAPON)), gap = apart(at(i, WEAPON), at(i, HAND));
    if (gap > 0.5 && !freed) { freed = i; expect(gap, 'how far it is from his hand in the first row that it is free').toBeLessThan(1.6); }
    // It gathers speed as it falls, until it lies.
    if (at(i, WEAPON)[2] > 6) expect(Math.abs(step - last), `row ${i}`).toBeLessThan(0.5);
    last = step;
  }
  expect(freed).toBeGreaterThan(5);
});
