// Run the tests shipped with the exact SDK revision Cargo selected for Studio.
const { execFileSync, spawnSync } = require('node:child_process');
const { dirname, join, resolve } = require('node:path');
const studio = resolve(__dirname, '../..');
const cargo = process.env.CARGO || 'cargo';
const options = { cwd: studio, windowsHide: true, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 };
function sdkRoot() {
    const version = execFileSync(process.env.RUSTC || 'rustc', ['-vV'], options);
    const host = /^host: (\S+)/m.exec(version)?.[1];
    if (!host) throw new Error('Missing Rust host triple');
    const graph = JSON.parse(execFileSync(cargo, [
        'metadata', '--locked', '--format-version', '1', '--filter-platform', host,
        '--manifest-path', 'src-tauri/Cargo.toml',
    ], options));
    const matches = graph.packages.filter(p => p.name === 'vulcan-sdk');
    if (matches.length !== 1) throw new Error('Expected one locked Vulcan SDK dependency');
    return resolve(dirname(matches[0].manifest_path), '../..');
}
module.exports = { sdkRoot };
if (require.main === module) {
    const args = process.argv.slice(2);
    const fixture = args[0] === '--fixture';
    const recording = args[0] === '--recording';
    if (fixture || recording) args.shift();
    const flags = fixture ? ['-p', 'vulcan-client', '--example', 'fixture', '--features', 'simulator']
        : recording ? ['-p', 'vulcan-recording', '-p', 'vulcan-vr-recording']
        : ['-p', 'vulcan-client', '-p', 'vulcan-core', '--lib'];
    const result = spawnSync(cargo, [
        fixture ? 'build' : 'test', '--locked', '--manifest-path', join(sdkRoot(), 'Cargo.toml'),
        '--target-dir', join(studio, 'src-tauri/target/sdk-tests'), ...flags, ...args,
    ], { cwd: studio, stdio: 'inherit', windowsHide: true });
    if (result.error) throw result.error;
    process.exitCode = result.status ?? 1;
}
