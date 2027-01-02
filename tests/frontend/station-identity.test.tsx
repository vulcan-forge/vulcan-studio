import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { DiscoveryIdentity, Identity, robotIdentity } from "../../src/workspace/components/station-overview";

const lan = { name: "192.0.2.141", ipAddress: "192.0.2.141", model: "sourccey", bridgeId: "desktop-lan" };

test("native and legacy LAN discovery identify the host binary, never firmware", () => {
  for (const robot of [{ ...lan, hostVersion: "0.1.0" }, { ...lan, kioskVersion: "v0.1.0" }]) {
    const info = robotIdentity(robot);
    expect(info.hostVersion).toBe("0.1.0");
    expect(info.kioskVersion).toBeUndefined();
    const details = renderToStaticMarkup(<Identity info={info} />);
    expect(details).toContain("Robot host <b>v0.1.0</b>");
    expect(details).not.toMatch(/firmware|kiosk|source-ee/i);
    expect(renderToStaticMarkup(<DiscoveryIdentity robot={robot} />)).toContain("Host v0.1.0");
  }
});

test("a separate Kiosk version never replaces the robot host version", () => {
  const robot = { ...lan, hostVersion: "0.1.0", kioskVersion: "0.0.2" };
  const info = robotIdentity(robot);
  expect(info.hostVersion).toBe("0.1.0");
  expect(info.kioskVersion).toBe("0.0.2");
  expect(renderToStaticMarkup(<Identity info={info} />)).toContain("Kiosk <b>v0.0.2</b>");
  expect(robotIdentity({ name: "Sourccey · station · v0.0.2-rc.1", model: "sourccey" }).kioskVersion).toBe("0.0.2-rc.1");
});

test("missing versions remain unknown rather than defaulting to an SDK or app version", () => {
  expect(robotIdentity(lan).hostVersion).toBeUndefined();
  expect(robotIdentity(lan).kioskVersion).toBeUndefined();
  expect(renderToStaticMarkup(<Identity info={robotIdentity(lan)} />)).not.toMatch(/host|kiosk|firmware/i);
});
