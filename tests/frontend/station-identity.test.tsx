import { expect, test } from "bun:test";
import { renderToStaticMarkup } from "react-dom/server";
import { DiscoveryIdentity, Identity, robotIdentity } from "../../src/workspace/components/station-overview";

const lan = { name: "192.0.2.141", ipAddress: "192.0.2.141", model: "sourccey", bridgeId: "desktop-lan" };

test("firmware is primary and the runtime is inside closed version details", () => {
  const robot = {...lan, firmwareVersion:"0.0.3-rc.1", runtimeVersion:"0.0.1"};
  const markup = renderToStaticMarkup(<Identity info={robotIdentity(robot)} />);
  expect(markup).toContain('<details class="station-versions"><summary>Firmware <b>v0.0.3-rc.1</b></summary>');
  expect(markup).toContain("Runtime <b>v0.0.1</b>");
  const listing = renderToStaticMarkup(<DiscoveryIdentity robot={robot} />);
  expect(listing).toContain("Firmware v0.0.3-rc.1");
  expect(listing).not.toContain("0.0.1");
});

test("legacy native hosts never supply a firmware version by implication", () => {
  for (const robot of [{ ...lan, hostVersion: "0.1.0" }, { ...lan, kioskVersion: "v0.1.0" }]) {
    const info = robotIdentity(robot);
    expect(info.runtimeVersion).toBe("0.1.0");
    expect(info.firmwareVersion).toBeUndefined();
    const details = renderToStaticMarkup(<Identity info={info} />);
    expect(details).toContain("Firmware <b>Unknown</b>");
    expect(details).not.toMatch(/source-ee/i);
    expect(renderToStaticMarkup(<DiscoveryIdentity robot={robot} />)).not.toContain("0.1.0");
  }
});

test("paired versions remain separate and invalid values stay unknown", () => {
  const robot = { ...lan, hostVersion: "0.1.0", kioskVersion: "0.0.2" };
  expect(robotIdentity(robot).firmwareVersion).toBe("0.0.2");
  expect(robotIdentity({ name: "Sourccey · station · v0.0.2-rc.1", model: "sourccey" }).firmwareVersion).toBe("0.0.2-rc.1");
  expect(robotIdentity({...lan, firmwareVersion:"bad"}).firmwareVersion).toBeUndefined();
  expect(robotIdentity(lan).runtimeVersion).toBeUndefined();
});
