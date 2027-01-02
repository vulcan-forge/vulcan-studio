// Run only from browser-ui.test.mjs against its fake IPC and fake robot.
import assert from "node:assert/strict";

export async function measureControls(page) {
  await page.evaluate(() => {
    Object.assign(window.__workspaceTest, {
      fleetTest: true, timingTest: true, standby: true,
      connector: {version:1,device:"lan-test",boot:"rover",revision:"v1",parts:["base"]},
      access: {studio_parts:[]},
    });
  });
  await page.getByRole("button",{name:"Discover robots",exact:true}).click();
  await page.getByRole("button",{name:"Connect",exact:true}).first().click();
  await page.locator(".connected-row").click();
  await page.getByText("Start grants LAN control of all parts").waitFor();
  const cycles = 24;
  const {start,stop,startCount,stopCount} = await page.evaluate(async count => {
    const start=[], stop=[];
    const idle=()=>document.querySelector(".studio-start:not(:disabled)");
    const enabled=()=>document.querySelector('button[aria-label="Move forward"]:not(:disabled)');
    const waitFor=async predicate=>{
      const deadline=performance.now()+1600;
      while(!predicate()){
        await new Promise(requestAnimationFrame);
        if(performance.now()>deadline)throw Error("Timed out waiting for the simulated robot");
      }
    };
    for(let i=0;i<count;i++){
      await waitFor(idle);
      const begin=performance.now();
      idle().click();
      await waitFor(enabled);
      start.push(performance.now()-begin);
      const end=performance.now();
      document.querySelector("button.robot-stop").click();
      await waitFor(idle);
      stop.push(performance.now()-end);
    }
    const {calls}=window.__workspaceTest;
    return {
      start,stop,
      startCount:calls.filter(c=>c.args?.action==="start" && c.args.area==="robots").length,
      stopCount:calls.filter(c=>c.args?.body?.name==="stop_robot").length,
    };
  },cycles);
  assert.equal(startCount,cycles);
  assert.equal(stopCount,cycles);
  for(const [name,times] of Object.entries({start,stop})){
    times.sort((a,b)=>a-b);
    const percentile=p=>times[Math.ceil(p*times.length)-1].toFixed(1);
    console.log(name,cycles,"cycles, ms, p50",percentile(.5),"p95",percentile(.95),"max",percentile(1));
  }
}
