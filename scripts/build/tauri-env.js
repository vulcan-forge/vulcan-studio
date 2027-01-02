// Tauri build wrapper:
// - Standard usage: `bun tauri build`.
// - Previous usage: `dotenv -e .env -- tauri build`
// - What it does: loads signing keys from `.env` into the process environment,
//   routes builds through the verified native release flow, forwards all
//   other commands to the Tauri CLI, then normalizes artifact filenames.
// - How it works: parses `.env` locally, merges required keys into `process.env`,
//   then spawns the `tauri` binary with inherited stdio.
const { existsSync, readFileSync } = require('fs');
const { join } = require('path');
const { spawn, spawnSync } = require('child_process');
const { finalizeArtifactNames } = require('./artifact-names');
const { shouldRunReleaseFlow } = require('./tauri-build-routing');
const { nativeEnvironment } = require('./native-env');
const { loadReleaseEnvironment } = require('./release-env');

const nativeEnv = nativeEnvironment();
for (const key of Object.keys(process.env)) {
    if (nativeEnv[key] === process.env[key]) continue;
    if (nativeEnv[key] === undefined) delete process.env[key];
    else process.env[key] = nativeEnv[key];
    console.log(`[tauri-env] Removed inherited Snap libraries from ${key}.`);
}

// The updater trusts plugins.updater.pubkey in tauri.conf.json. The release
// entry point validates the private key and allows an explicitly empty password.
const SIGNING_KEYS = [
    'TAURI_SIGNING_PRIVATE_KEY',
    'TAURI_SIGNING_PRIVATE_KEY_PASSWORD',
    'APPLE_SIGNING_IDENTITY',
    'APPLE_API_ISSUER',
    'APPLE_API_KEY',
    'APPLE_API_KEY_PATH',
    'APPLE_ID',
    'APPLE_PASSWORD',
    'APPLE_TEAM_ID',
];
const LINUX_INOTIFY_LIMITS = {
    max_user_watches: 524288,
    max_user_instances: 1024,
};

function checkLinuxInotifyLimits() {
    if (process.platform !== 'linux') return true;

    const lowLimits = [];
    for (const [name, recommended] of Object.entries(LINUX_INOTIFY_LIMITS)) {
        const path = `/proc/sys/fs/inotify/${name}`;
        try {
            const current = Number.parseInt(readFileSync(path, 'utf8').trim(), 10);
            if (Number.isFinite(current) && current < recommended) {
                lowLimits.push(`${name}=${current} (recommended: ${recommended})`);
            }
        } catch (err) {
            console.warn(`[tauri-env] Warning: failed to read ${path}: ${err instanceof Error ? err.message : String(err)}`);
        }
    }

    if (lowLimits.length === 0) return true;

    console.error('[tauri-env] Linux file-watch limits are too low for reliable Tauri development:');
    for (const limit of lowLimits) console.error(`  - ${limit}`);
    console.error('\nApply the recommended limits, then rerun this command:\n');
    console.error("  printf 'fs.inotify.max_user_watches=524288\\nfs.inotify.max_user_instances=1024\\n' | sudo tee /etc/sysctl.d/99-sourccey-inotify.conf");
    console.error('  sudo sysctl --system\n');
    return false;
}

// CI supplies credentials directly. Local builds may use an optional .env.
// Only forward known signing keys, preserving values supplied by the caller.
const envFromFile = loadReleaseEnvironment(process.cwd(), Object.create(null));
for (const key of SIGNING_KEYS) {
    if (process.env[key] === undefined && envFromFile[key] !== undefined) {
        process.env[key] = envFromFile[key];
    }
}

const args = process.argv.slice(2);
if (args[0] === 'dev' && !args.includes('--help') && !args.includes('-h') && !args.includes('--no-watch') && !checkLinuxInotifyLimits()) {
    process.exit(1);
}
const tauriCandidates =
    process.platform === 'win32'
        ? [
              join(process.cwd(), 'node_modules', '.bin', 'tauri.exe'),
              join(process.cwd(), 'node_modules', '.bin', 'tauri.cmd'),
          ]
        : [join(process.cwd(), 'node_modules', '.bin', 'tauri')];
const bin = tauriCandidates.find(existsSync) ?? 'tauri';

if (shouldRunReleaseFlow(args)) {
    console.log('[tauri-env] Routing build through the verified native release flow.');
    const release = spawnSync('bun', ['scripts/build/release.js', ...args.slice(1)], {
        cwd: process.cwd(),
        env: process.env,
        stdio: 'inherit',
    });
    if (release.error) {
        console.error(`[tauri-env] Failed to start release flow: ${release.error.message}`);
        process.exit(1);
    }
    process.exit(release.status ?? 1);
}

const child = spawn(bin, args, { stdio: 'inherit', env: process.env });

child.on('exit', (code) => {
    let finalCode = code ?? 1;
    if (finalCode === 0 && args[0] === 'build') {
        try {
            finalizeArtifactNames({ args });
        } catch (error) {
            console.error(
                `[tauri-env] Failed to finalize artifact names: ${error instanceof Error ? error.message : String(error)}`
            );
            finalCode = 1;
        }
    }
    process.exit(finalCode);
});

child.on('error', (error) => {
    console.error(`[tauri-env] Failed to start Tauri: ${error.message}`);
    process.exit(1);
});
