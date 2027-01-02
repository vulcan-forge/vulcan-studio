const { execFileSync } = require('node:child_process');
const { appendFileSync } = require('node:fs');
const { stamp } = require('./version');

function plan({ EVENT, REF, REF_NAME: tag }) {
    if (EVENT !== 'push' || REF !== `refs/tags/${tag}` || !/^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-rc\.(0|[1-9]\d*))?$/.test(tag)) {
        throw new Error('Release requires a stable tag or numbered release candidate');
    }
    return { tag, version: tag.slice(1), channel: tag.includes('-rc.') ? 'candidate' : 'stable' };
}

if (require.main === module) {
    try {
        const { tag, version, channel } = plan(process.env);
        execFileSync('git', ['merge-base', '--is-ancestor', 'HEAD', 'origin/main']);
        stamp(tag);
        appendFileSync(process.env.GITHUB_OUTPUT, `tag=${tag}\nversion=${version}\nchannel=${channel}\n`);
    } catch (error) {
        console.error(error.message);
        process.exitCode = 1;
    }
}
module.exports = { plan };
