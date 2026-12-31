import { expect, test } from "bun:test";
import { controlLatency, inputStart, renewalDelay } from "../../src/workspace/lib/control-latency";

const ack = {
  robotId: "alpha",
  controlReceipt: {receivedMs: 1700000000000, hostDispatchMs: 1, wireRoundTripMs: 5.5},
};

test("input timestamps keep browser queue time without comparing Kiosk and desktop clocks", () => {
  const origin = 1700000000000;
  expect(inputStart(60, 75, origin)).toBe(60);
  expect(inputStart(origin+60, 75, origin)).toBe(60);
  expect(inputStart(undefined, 75, origin)).toBe(75);
  expect(inputStart(100, 75, origin)).toBe(75);
  const stats = controlLatency("alpha","lease-1");
  stats.record("Press",60,75,ack,83);
  stats.record("Renew",102,102,ack,109);
  expect(stats.snapshot().rows[0]).toEqual({phase:"Press",count:1,p50:23,p95:23});
  expect(stats.snapshot().rows[1]?.p95).toBe(7);
  stats.record("Release",120,122,ack,130);
  expect(stats.snapshot().last).toEqual({phase:"Release",queue:2,wire:5.5,host:1});
});

test("legacy sends, malformed acknowledgments, failures and wrong targets cannot manufacture latency", () => {
  const stats = controlLatency("alpha","epoch-1");
  for (const response of [
    {}, {robotId:"alpha"}, {...ack,robotId:"other"},
    {...ack,controlReceipt:{...ack.controlReceipt,receivedMs:0}},
    {...ack,controlReceipt:{...ack.controlReceipt,wireRoundTripMs:NaN}},
    {...ack,controlReceipt:{...ack.controlReceipt,hostDispatchMs:-1}},
  ]) stats.record("Press",1,2,response,10);
  stats.failed();
  const view=stats.snapshot();
  expect(view.last).toBeUndefined();
  expect(view.unconfirmed).toBe(6);
  expect(view.errors).toBe(1);
  expect(view.rows.every(row=>row.count===0 && row.p95===undefined)).toBe(true);
});

test("telemetry keeps independent bounded histories and no callbacks after closing", () => {
  const stats = controlLatency("alpha","epoch-1");
  const next = controlLatency("alpha","epoch-2");
  let notifications=0;
  const close=stats.subscribe(()=>notifications++);
  stats.record("Press",0,1,ack,1100);
  close();
  for (let i=1; i<=64; i++) stats.record("Press",0,0,ack,10+i);
  expect(notifications).toBe(1);
  expect(stats.snapshot().rows[0]).toEqual({phase:"Press",count:64,p50:42,p95:71});
  expect(next.snapshot().rows[0]?.count).toBe(0);
  expect(next.sessionKey).not.toBe(stats.sessionKey);
});

test("renewals avoid waiting a second tick for late replies and never outlive the hold", () => {
  expect(renewalDelay(12)).toBe(128);
  expect(renewalDelay(143)).toBe(0);
  expect(renewalDelay(22,50)).toBe(50);
  expect(renewalDelay(10,0)).toBeNull();
  expect(renewalDelay(300)).toBeNull();
  expect(renewalDelay(501)).toBeNull();
});

if (process.env.VULCAN_BENCH_CONTROL === "1") {
  test("measure local receipt instrumentation without hardware or UI observers", () => {
    const samples: number[] = [];
    for (let trial=0; trial<9; trial++) {
      const stats = controlLatency("alpha","a");
      const start=performance.now();
      for (let n=0;n<25000;n++) stats.record("Renew",n,n,ack,n+7);
      samples.push(performance.now()-start);
      expect(stats.snapshot().rows[1]?.count).toBe(64);
    }
    console.log("25,000 synthetic acknowledged renewals, median ms", samples.sort((a,b)=>a-b)[4]);
  });
}
