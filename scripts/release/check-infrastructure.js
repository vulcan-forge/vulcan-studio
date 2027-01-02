// Metadata only: never fetch or print signing secret values.
const { spawnSync } = require('node:child_process');
const repository = 'vulcan-forge/vulcan-studio';
function gh(args) {
    const result = spawnSync('gh', args, { encoding:'utf8' });
    if (result.error || result.status !== 0) throw new Error('GitHub metadata is unavailable. Sign in to gh with repository administration access.');
    return JSON.parse(result.stdout);
}
try {
    const names = new Set(gh(['secret','list','--repo',repository,'--json','name']).map(secret=>secret.name));
    const required = ['TAURI_SIGNING_PRIVATE_KEY','TAURI_SIGNING_PRIVATE_KEY_PASSWORD','SPACES_ACCESS_KEY_ID','SPACES_SECRET_ACCESS_KEY'];
    // An unencrypted updater key needs no password secret; Actions supplies an empty string.
    const missing = required.filter(name=>name!=='TAURI_SIGNING_PRIVATE_KEY_PASSWORD' && !names.has(name));
    const apple = new Set(gh(['secret','list','--repo',repository,'--env','macos-signing','--json','name']).map(secret=>secret.name));
    for (const key of ['APPLE_CERTIFICATE','APPLE_CERTIFICATE_PASSWORD','APPLE_SIGNING_IDENTITY','APPLE_API_KEY','APPLE_API_ISSUER','APPLE_API_PRIVATE_KEY']) {
        if (!apple.has(key)) missing.push('macos-signing/' + key);
    }
    if(missing.length) { console.error('Missing release secrets: '+missing.join(', ')); process.exitCode=1; }
    else console.log('Release secrets are configured. Stable Windows builds also require access to the EV token on the signing runner; updater signing is required on every platform. Run native --check commands to validate credentials.');
} catch(error) { console.error(error.message); process.exitCode=1; }
