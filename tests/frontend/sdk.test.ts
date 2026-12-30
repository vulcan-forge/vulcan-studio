import { expect, test } from 'bun:test';
import { parseEvent, type Robot } from '../../packages/sdk';
import { parseEvent as studioParser } from '../../src/workspace/lib/protocol';

test('Studio uses the SDK discovery contract for different robot vendors', () => {
    const base: Robot = {
        id: 'fixture', name: 'Robot', model: 'Example',
        battery: null, latency: null, temperature: null, signal: null,
    };
    const robots = [base, { ...base, id: 'second', model: 'Sourccey' }];
    expect(studioParser).toBe(parseEvent);
    expect(parseEvent(JSON.stringify({ type: 'discovered', robots }))?.robots).toEqual(robots);
    expect(parseEvent(JSON.stringify({ type: 'telemetry', robot: { ...base, signal: 'bad' } }))).toBeNull();
    expect(parseEvent('not JSON')).toBeNull();
});
