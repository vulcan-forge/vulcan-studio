// After bun run build. Exercise the exported UI on a loopback origin using
// an in-memory Tauri channel. Never open a physical session or network socket.
import { chromium } from 'playwright-core';
import { readFile } from 'node:fs/promises';
import { resolve, sep } from 'node:path';
import assert from 'node:assert/strict';

const origin = 'http://127.0.0.1:4327';
const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH || chromium.executablePath(),
  args: ['--enable-unsafe-swiftshader'],
});
try {
  const page = await browser.newPage({ viewport: { width: 1150, height: 760 } });
  const errors = [];
  page.on('pageerror', e => errors.push(e.message));
  page.setDefaultTimeout(8000);
  await page.route('**/*', async route => {
    const url = new URL(route.request().url());
    const path = resolve('out', '.' + decodeURIComponent(url.pathname));
    if (url.origin !== origin || !path.startsWith(resolve('out') + sep)) return route.abort();
    const file = url.pathname.endsWith('/') ? path + '/index.html' : path;
    try { return await route.fulfill({path:file,body:await readFile(file)}); }
    catch { return route.fulfill({status:404,body:''}); }
  });
  await page.addInitScript(() => {
    window.isTauri = true;
    let current;
    const replies = new Map();
    window.__TAURI_INTERNALS__ = {
      transformCallback: () => 1,
      unregisterCallback: () => {},
      invoke: async (method, args) => {
        if (method === 'agent_surface_register') current = args;
        if (method === 'agent_surface_close' && current?.generation === args.generation) current = null;
        if (method === 'agent_surface_reply' && current?.generation === args.generation) {
          replies.get(args.requestId)?.(args);
          replies.delete(args.requestId);
        }
      },
    };
    window.callStudio = async (name, args) => {
      if (!current) throw Error('No attached view');
      const id = crypto.randomUUID();
      const response = new Promise((resolve, reject) => {
        replies.set(id, resolve);
        setTimeout(() => { if (replies.delete(id)) reject(Error('Missing reply')); }, 3000);
      });
      await current.channel.onmessage({id,name,args,expires:Date.now()+3000});
      const {value,failure} = await response;
      if (failure) throw Error(failure);
      return value;
    };
    window.attachedView = () => current?.view;
  });
  const call = (name, args = {}) => page.evaluate(([n,a]) => window.callStudio(n,a), [name,args]);
  const button = name => page.getByRole('button',{name,exact:true});
  await page.goto(origin+'/simulator/');
  await page.waitForFunction(() => window.attachedView() === 'simulator');
  assert.equal((await call('robots_list')).robots.length,1);
  await call('simulation_spawn_robot',{room:'Kitchen'});
  const m = await call('missions_create',{title:'Check two rooms'});
  await call('fleet_assign_task',{mission_id:m.id,fleet_name:'Simulation',task:'Check doors',capability:'navigation'});
  await button('Missions').click();
  await page.getByText('0 of 2 completed').waitFor();
  await button('Pause').click();
  assert.equal((await call('missions_get',{mission_id:m.id})).status,'paused');
  await call('missions_resume',{mission_id:m.id});
  await button('Pause').waitFor();
  if (process.env.VULCAN_UI_OUTPUT) await page.screenshot({path:process.env.VULCAN_UI_OUTPUT+'/board.png'});
  await button('Close missions').click();
  await call('simulation_navigate',{robot_id:'sim-1',room:'Office'});
  assert.equal((await call('simulation_get_status',{robot_id:'sim-1'})).robots[0].state,'navigating');
  await call('fleet_stop',{fleet_name:'Simulation'});
  assert.ok((await call('simulation_get_status')).robots.every(r=>!r.destination));
  await page.setViewportSize({width:375,height:760});
  await button('Add robot').click();
  assert.equal((await call('robots_list')).robots.length,3);
  await page.getByText('Loading Sourccey…').waitFor({state:'hidden'});
  if (process.env.VULCAN_UI_OUTPUT) await page.screenshot({path:process.env.VULCAN_UI_OUTPUT+'/mobile.png'});
  assert.ok(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
  await button('Missions').click();
  const dialog=page.getByRole('dialog',{name:'Missions'});
  await dialog.waitFor();
  assert.ok(await dialog.evaluate(el=>el.scrollWidth<=el.clientWidth));
  await page.keyboard.press('Escape');
  await call('simulation_reset');
  assert.deepEqual((await call('missions_list')).missions,[]);
  assert.equal((await call('robots_list')).robots.length,1);
  await button('Missions').click();
  await page.getByLabel('Mission title').fill('Visit kitchen');
  await button('Create mission').click();
  await page.getByLabel('Assign to').selectOption('robot/sim-1');
  await page.getByLabel('Task', {exact:true}).fill('Visit kitchen');
  await button('Assign').click();
  const current = (await call('missions_list')).missions[0];
  assert.equal(current.tasks,1);
  assert.equal(current.title,'Visit kitchen');
  await button('Close missions').click();
  await button('Reset').click();
  assert.deepEqual((await call('missions_list')).missions,[]);
  assert.deepEqual(errors,[]);
  console.log('Passed Studio simulator agent channel and shared mission UI checks.');
} finally {
  await browser.close();
}
