process.env.PATH = require('./tool-path').toolPath();
// Read-only prerequisites check; never installs a robot runtime or changes networking.
const { spawnSync } = require('node:child_process');
const packageInfo = require('../../package.json');
let failed = false;
for (const [tool, args] of [['node',['--version']],['bun',['--version']],['cargo',['--version']],['rustc',['--version']],['git',['--version']]]) {
    const result=spawnSync(Bun.which(tool) || tool, args, { encoding: 'utf8', windowsHide: true });
    if(result.error || result.status!==0){console.error(`[setup] Missing ${tool}. Install it and reopen the terminal.`);failed=true;continue;}
    const version=String(result.stdout).trim();
    console.log(`[setup] ${version}`);
    if(tool==='node' && !Bun.semver.satisfies(version.replace(/^v/,''),packageInfo.engines.node)){
        console.error(`[setup] Node ${packageInfo.engines.node} is required.`);failed=true;
    }
}
if (process.platform === 'win32') {
    for (const target of ['aarch64-unknown-linux-musl', 'x86_64-unknown-linux-musl']) {
        const result = spawnSync('rustc', ['--print', 'target-libdir', '--target', target], {encoding: 'utf8'});
        if (result.status !== 0 || !require('node:fs').existsSync(result.stdout.trim())) {
            console.error('[setup] Install the robot microphone watchdog target with rustup target add ' + target);
            failed = true;
        }
    }
}
if(process.platform==='linux') {
    for(const name of ['webkit2gtk-4.1','ayatana-appindicator3-0.1','librsvg-2.0']) {
        const result=spawnSync('pkg-config',['--exists',name]);
        if(result.error || result.status!==0){console.error(`[setup] Missing native development library: ${name}. See Tauri Linux prerequisites.`);failed=true;}
    }
}
if(!failed)console.log('[setup] Desktop build prerequisites passed. Optional robotics packages are separate.');
process.exitCode=failed?1:0;
