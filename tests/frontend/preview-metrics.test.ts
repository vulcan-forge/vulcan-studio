import { expect, test } from "bun:test";
import { cameraBenchmark, monitorPreview, observePreviews, stageTimes } from "../../src/workspace/lib/preview-metrics";

test("rates use measured time, while repeats refresh age without inflating displayed FPS", () => {
  const feed = monitorPreview("A", "front");
  feed.record("shown", 300, 32768, 90); // Closed panel.
  const panel = observePreviews("A", 100);
  try {
    feed.record("shown", 15, 1024, 100);
    feed.record("shown", 25, 2048, 101);
    feed.record("unchanged", 2, 0, 102);
    feed.record("skipped", 200, 1024, 103);
    feed.record("error", 400);
    expect(panel.sample(2100, 102200)).toEqual([{
      name: "front", fps: 1, kibPerSecond: 2, meanMs: 20, health: "Retrying", recoveries: 0,
      renderPath: undefined, activity: undefined, targetFps: undefined, networkFps: undefined,
      p95Ms: null, clockErrorMs: null, ageMs: 200, repeats: 1, skipped: 1, errors: 1,
    }]);
    expect(panel.sample(2600, 102700)[0]?.fps).toBeCloseTo(0.8);
    for (let i = 1; i < 5; i++) panel.sample(2600 + i * 1000, 102700 + i * 1000);
    expect(panel.sample(7600, 107700)[0]).toEqual({
      name: "front", fps: 0, kibPerSecond: 0, meanMs: null, health: "Retrying", recoveries: 0,
      renderPath: undefined, activity: undefined, targetFps: undefined, networkFps: undefined,
      p95Ms: null, clockErrorMs: null, ageMs: 5700, repeats: 0, skipped: 0, errors: 0,
    });
  } finally {
    feed.close();
    panel.close();
  }
});

test("same-name feeds stay isolated across robots, replacements and panel lifetimes", () => {
  const old = monitorPreview("A", "wrist");
  const other = monitorPreview("B", "wrist");
  const panel = observePreviews("A", 0);
  const next = monitorPreview("A", "wrist");
  try {
    other.record("shown", 10, 2048, 100);
    expect(panel.sample(1000, 100000)).toEqual([]);
    old.record("shown", 1, 512, 100);
    old.close();
    old.record("shown", 1, 512, 100);
    next.record("error", 0);
    expect(panel.sample(2000, 101000)).toEqual([{
      name: "wrist", fps: 0, kibPerSecond: 0, meanMs: null, health: "Retrying", recoveries: 0,
      renderPath: undefined, activity: undefined, targetFps: undefined, networkFps: undefined,
      p95Ms: null, clockErrorMs: null, ageMs: null, repeats: 0, skipped: 0, errors: 1,
    }]);
    panel.close();
    next.record("shown", 1, 512, 103);
    expect(panel.sample(3000, 102000)).toEqual([]);
    const reopened = observePreviews("A", 3000);
    try {
      expect(reopened.sample(4000, 103000)).toEqual([]);
      next.record("shown", 10, 512, 105);
      expect(reopened.sample(5000, 104000)[0]?.ageMs).toBeNull();
    } finally { reopened.close(); }
  } finally {
    old.close();
    other.close();
    next.close();
    panel.close();
  }
});

test("P95 uses timed presentations only and expires together with clock uncertainty", () => {
  const panel = observePreviews("A", 0);
  const feed = monitorPreview("A", "left");
  try {
    for (let i = 20; i > 0; i--) {
      feed.record("shown", 5, 1000, 90);
      feed.presented(90, i / 10, 90000 + i);
    }
    feed.record("unchanged", 1, 0, 91);
    feed.presented(100, 11, 90000); // future timestamp
    feed.presented(90, NaN, 90000);
    feed.presented(90, -1, 90000);
    expect(panel.sample(1000, 91000)[0]).toMatchObject({p95Ms:19, clockErrorMs:2, fps:20, repeats:1});
    for (let i = 2; i <= 5; i++) panel.sample(i * 1000);
    expect(panel.sample(6000)[0]).toMatchObject({p95Ms:null, clockErrorMs:null});
    feed.close();
    feed.presented(90, 1, 90010);
    expect(panel.sample(7000)).toEqual([]);
  } finally {
    feed.close();
    panel.close();
  }
});

test("stream health distinguishes quiet captures, delivery gaps, retries and suspension", () => {
  const feed=monitorPreview("A","front");
  const panel=observePreviews("A",0);
  try {
    feed.record("unchanged",1,0,10,"WebGL · WebCodecs","Quiet",2);
    expect(panel.sample(1000,10500)[0]).toMatchObject({health:"Live",activity:"Quiet",targetFps:2,fps:0});
    expect(panel.sample(2000,11500)[0]?.health).toBe("Stalled");
    feed.record("error",1);
    feed.record("error",1);
    expect(panel.sample(3000,12500)[0]?.health).toBe("Retrying");
    feed.record("shown",1,500,13,"Image","Normal",5);
    expect(panel.sample(4000,13050)[0]).toMatchObject({health:"Live",renderPath:"Image",recoveries:1});
    feed.suspend();
    expect(panel.sample(5000)).toEqual([]);
  } finally {feed.close();panel.close();}
});

test("network caps stay per feed and clear on recovery even when the image is unchanged", () => {
  const panel = observePreviews("A", 0);
  const left = monitorPreview("A", "left");
  const right = monitorPreview("A", "right");
  try {
    left.record("shown", 5, 128, 1, "Image", "Pinned", 12, 8);
    right.record("shown", 1, 64, 1, "Image", "Normal", 3);
    const [a,b] = panel.sample(1000, 1000);
    expect(a).toMatchObject({health:"Live", targetFps:12, networkFps:8});
    expect(b?.networkFps).toBeUndefined();
    left.record("unchanged", 1, 0, 2, "Image", "Pinned", 12);
    expect(panel.sample(2000, 2000)[0]?.networkFps).toBeUndefined();
    for (const cap of [0, 2.1, NaN, 12, 14]) {
      left.record("shown", 5, 128, 3, "Image", "Pinned", 12, cap);
      expect(panel.sample(3000, 3000)[0]?.networkFps).toBeUndefined();
    }
  } finally {
    left.close();
    right.close();
    panel.close();
  }
});

// Optional repeatable CPU benchmark, with one snapshot per simulated second.
if (process.env.VULCAN_BENCH_PREVIEW === "1") {
  test("measure five preview feeds with the panel closed and open", () => {
    const feeds = Array.from({ length: 5 }, (_, i) => monitorPreview("A", "camera" + i));
    try {
      for (const open of [false, true]) {
        const timings: number[] = [];
        for (let run = 0; run < 9; run++) {
          const panel = open ? observePreviews("A", 0) : undefined;
          const start = performance.now();
          let count = 0;
          for (let second = 1; second <= 1000; second++) {
            for (const feed of feeds) {
              for (let n = 0; n < 5; n++) {
                feed.record("shown", 12, 256 * 1024, second);
                if (feed.measuring()) feed.presented(second, 3, second * 1000 + 25 + n);
              }
            }
            count += panel?.sample(second * 1000, second * 1000).length ?? 0;
          }
          timings.push(performance.now() - start);
          panel?.close();
          expect(count).toBe(open ? 5000 : 0);
        }
        const median = timings.sort((a, b) => a - b)[4]!;
        console.log(open ? "open" : "closed", "25,000 simulated frames in ms", median.toFixed(3));
      }
    } finally { for (const feed of feeds) feed.close(); }
  });
}

test("capture stages separate webview scheduling from decode and the next paint", () => {
  expect(stageTimes([7,3,2], 10, 10015, 50, 56, 60)).toEqual({
    host: 7, delivery: 3, queue: 2, ipc: 3, decodeDraw: 6, paint: 4,
  });
  expect(stageTimes([7,3,2], 10, 10011, 50, 56, 60).ipc).toBe(0);
});

test("five native feeds accumulate a full independent interval without counting repeats as paints", () => {
  const names = ["front_left","front_right","front_bottom","wrist_left","wrist_right"];
  const feeds = names.map(name => monitorPreview("A",name));
  const other = monitorPreview("B",names[0]!);
  for (const fault of ["none", "stall", "late", "fallback", "remount", "cancel"]) {
    const run = cameraBenchmark("A", 100);
    expect(run.remaining(29120)).toBe(1);
    expect(run.finish(29120)).toBeUndefined();
    for (let i = 0; i < 150; i++) {
      const capture = 100 + i/5;
      other.record("shown", 10, 3000, capture);
      if (i===10 && fault==="cancel") run.cancel();
      if (i===50 && fault==="remount") feeds[1]!.suspend();
      for (const [index,feed] of feeds.entries()) {
        if (index === 0 && ((fault==="late" && i<145) || (fault==="stall" && i>=50 && i<60))) continue;
        const repeat = i%2===1;
        feed.record(repeat?"unchanged":"shown", 4, repeat?0:1024, capture, "Canvas", "active",
          5, undefined, !(i===20 && fault==="fallback"));
        if (!repeat) feed.presented(capture, 2, capture*1000+20, stageTimes([2,3,4],capture,capture*1000+10,0,6,10));
      }
    }
    const result = run.finish(30100,130000);
    if (fault==="cancel") expect(result).toBeUndefined();
    else expect(result?.complete).toBe(fault==="none");
    if (fault==="none") {
      expect(result?.rows).toHaveLength(5);
      expect(result?.rows[0]).toMatchObject({
        fps: 2.5, kibPerSecond: 2.5, repeats: 75, p95Ms:20,
        summary: {samples:150, timed:75, p50Ms:20, p99Ms:20, spanMs:29800, maxGapMs:200},
        stages:{host:2,delivery:3,queue:4,ipc:1,decodeDraw:6,paint:4},
      });
    }
    expect(run.finish(30101)).toBeUndefined();
    expect(feeds[0]!.measuring()).toBe(false);
  }
});
