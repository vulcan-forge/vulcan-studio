// Compile the actual desktop executable without release credentials or publication.
const { spawnSync } = require('node:child_process');
const { nativeEnvironment } = require('./native-env');
const { toolPath } = require('./tool-path');
const { prepare } = require('./prepare-frontend');

try {
    process.env.PATH = toolPath();
    prepare(process.cwd(), false, true);
    const config = { build: { beforeBuildCommand: '' }, bundle: { active: false, createUpdaterArtifacts: false } };
    const environment = nativeEnvironment();
    for (const name of Object.keys(environment)) {
        if (name.startsWith('APPLE_') || name.startsWith('TAURI_SIGNING_')) delete environment[name];
    }
    const result = spawnSync(process.execPath, [require.resolve('@tauri-apps/cli/tauri.js'),
        'build', '--debug', '--no-bundle', '--ci', '--config', JSON.stringify(config), '--', '--locked'], {
        env: environment, stdio: 'inherit', windowsHide: true,
    });
    if (result.error) throw result.error;
    process.exitCode = result.status ?? 1;
} catch (error) {
    console.error(`[build:ci] ${error.message}`);
    process.exitCode = 1;
}
