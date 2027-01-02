const { spawnSync } = require('child_process');
const { existsSync } = require('fs');
const { homedir } = require('os');
const { join } = require('path');
const { nativeEnvironment } = require('../build/native-env');
const userCargo = join(homedir(), '.cargo', 'bin', process.platform === 'win32' ? 'cargo.exe' : 'cargo');
const cargo = process.env.CARGO || (existsSync(userCargo) ? userCargo : 'cargo');
const guard = spawnSync(cargo, ['test', '--locked', '--manifest-path', 'packages/audio-guard/Cargo.toml'], {
    stdio: 'inherit', env: nativeEnvironment(), windowsHide: true,
});
if (guard.error) throw guard.error;
if (guard.status !== 0) process.exit(guard.status ?? 1);
const result = spawnSync(cargo, ['test', '--locked', '-q', '--manifest-path', 'src-tauri/Cargo.toml', ...process.argv.slice(2)], {
    stdio: 'inherit',
    env: nativeEnvironment(),
    windowsHide: true,
});
if (result.error) throw result.error;
process.exitCode = result.status ?? 1;
