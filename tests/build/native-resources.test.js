const { expect, test } = require('bun:test');
const { existsSync, readFileSync } = require('node:fs');
const { resolve } = require('node:path');

const tauriDir = resolve(__dirname, '../../src-tauri');
const config = name => JSON.parse(readFileSync(resolve(tauriDir, name), 'utf8')).bundle;
const base = config('tauri.conf.json');

for (const platform of ['windows', 'macos', 'linux']) {
    test(platform + ' ships native Studio without the Python environment or recording scripts', () => {
        const overrides = config('tauri.' + platform + '.conf.json');
        const resources = { ...base.resources, ...overrides.resources };
        expect(resources['../LICENSE']).toBe('LICENSE.txt');
        for (const [source, destination] of Object.entries(resources)) {
            expect(existsSync(resolve(tauriDir, source))).toBe(true);
            for (const file of [source, destination]) {
                expect(file).not.toMatch(/(?:\.py[cw]?$|vr_recording|(?:^|[/\\])(?:uv|python)(?:[./\\]|$))/i);
            }
        }
    });
}

test('desktop build and SDK test scripts do not require a Python environment', () => {
    const files = [
        'scripts/release/windows-runner.ps1', 'scripts/test/robot-tests.js', 'scripts/test/rust-tests.js',
        ...['ci', 'tauri-env', 'release-linux', 'release-macos', 'release-unix', 'release-windows']
            .map(name => 'scripts/build/' + name + '.js'),
    ];
    for (const file of files) {
        const text = readFileSync(resolve(tauriDir, '..', file), 'utf8');
        expect(text).not.toMatch(/\b(?:uv|python3?|pytest|setup-python|setup-uv)\b|\.py\b/i);
    }
});
