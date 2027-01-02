const { existsSync } = require('node:fs');
const { homedir } = require('node:os');
const { delimiter, join } = require('node:path');
function toolPath(environment = process.env) {
    const paths = (environment.PATH || environment.Path || '').split(delimiter);
    // Keep the selected Rust toolchain reachable on long Windows build paths.
    if (process.platform === 'win32') {
        const index = paths.findIndex(dir => dir && existsSync(join(dir, 'cargo.exe')));
        if (index > 0) paths.unshift(...paths.splice(index, 1));
    }
    for (const relative of ['.cargo/bin','.bun/bin','.local/bin']) {
        const path=join(homedir(),relative);
        if(existsSync(path) && !paths.includes(path)) paths.push(path);
    }
    return paths.join(delimiter);
}
module.exports={toolPath};
