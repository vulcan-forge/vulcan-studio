// Exercise the production export without a robot, credentials or network services.
// Each page gets a fresh browser context. These timings exclude Tauri startup.
import { chromium } from 'playwright-core';
import { readFile } from 'node:fs/promises';
import { resolve, sep, extname } from 'node:path';
import { existsSync } from 'node:fs';

const origin = 'http://127.0.0.1:4010';
const root = resolve('out');
const types = { '.html':'text/html', '.js':'application/javascript', '.css':'text/css', '.png':'image/png', '.svg':'image/svg+xml' };
const samples = [];
const executablePath = process.env.CHROME_PATH || chromium.executablePath();
const browser = await chromium.launch(existsSync(executablePath) ? { executablePath } : { channel: process.platform === 'win32' ? 'msedge' : 'chrome' });
try {
    for (let i = 0; i < 8; i++) {
        const page = await browser.newPage({ viewport: {width:1280, height:800} });
        const errors = [];
        const bytes = { js:0, css:0, images:0, other:0 };
        page.on('pageerror', err => errors.push(err.message));
        await page.addInitScript(() => {
            window.WebSocket = class extends EventTarget { static OPEN = 1; readyState = 0; close() {} };
        });
        await page.route('**/*', async route => {
            const url = new URL(route.request().url());
            if (url.origin !== origin) return route.abort();
            if (url.pathname.startsWith('/api/')) return route.fulfill({json:{connected:false,connections:[]}});
            const file = resolve(root, '.' + (url.pathname === '/' ? '/index.html' : decodeURIComponent(url.pathname)));
            if (!file.startsWith(root + sep)) return route.abort();
            const data = await readFile(file).catch(() => null);
            if (!data) return route.fulfill({status:404});
            const ext = extname(file);
            const kind = ext === '.js' ? 'js' : ext === '.css' ? 'css' : ['.png','.svg','.webp'].includes(ext) ? 'images' : 'other';
            bytes[kind] += data.length;
            return route.fulfill({body:data,contentType:types[ext] || 'application/octet-stream'});
        });
        await page.goto(origin);
        await page.waitForFunction(() => performance.getEntriesByName('first-contentful-paint').length > 0);
        await page.waitForLoadState('networkidle');
        const sample = await page.evaluate(() => ({
            fcpMs: performance.getEntriesByName('first-contentful-paint')[0].startTime,
            elements: document.getElementsByTagName('*').length,
        }));
        if (errors.length) throw Error(errors.join('\n'));
        if (i > 0) samples.push({...sample, ...bytes, totalBytes:Object.values(bytes).reduce((a,b)=>a+b,0)});
        await page.close();
    }
} finally { await browser.close(); }
console.log('Median of 7 fresh contexts, one warm-up, decoded response bytes');
console.log(Object.fromEntries(Object.keys(samples[0]).map(key => [key, samples.map(s=>s[key]).sort((a,b)=>a-b)[3]])));
