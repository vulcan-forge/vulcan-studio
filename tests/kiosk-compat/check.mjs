import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import sdk from '../../scripts/test/robot-tests.js';

await import(pathToFileURL(join(sdk.sdkRoot(), 'tests/kiosk-compat/check.mjs')).href);
