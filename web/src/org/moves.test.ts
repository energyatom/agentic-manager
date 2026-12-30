// Story 5.10 (EXPERIENCE "Org chart": ⌥↑, ⌥↓): where a seat goes one step up or
// down the chart. Written first.
import { describe, expect, it } from "vitest";
import { managerOf, moveDown, moveUp } from "./moves";
import { sampleOrg } from "./testOrg";

const seat = (id: string) => sampleOrg.seats.find((s) => s.id === id)!;

describe("one step on the chart", () => {
  it("a seat's manager is the seat it names, else its team's Head", () => {
    expect(managerOf(sampleOrg, seat("sup"))?.id).toBe("lead");
    expect(managerOf(sampleOrg, seat("m1"))?.id).toBe("lead");
    expect(managerOf(sampleOrg, seat("boss"))).toBeNull();
  });

  it("up is under the manager's own manager, and there is none above the top", () => {
    expect(moveUp(sampleOrg, seat("m1"))).toEqual({ kind: "move-seat", seat: "m1", under: "boss" });
    expect(moveUp(sampleOrg, seat("lead"))).toBeNull();
    expect(moveUp(sampleOrg, seat("boss"))).toBeNull();
  });

  it("down is under the seat to its left, or to its right when it is the first", () => {
    expect(moveDown(["m1", "m2", "m3"], "m2")).toEqual({ kind: "move-seat", seat: "m2", under: "m1" });
    expect(moveDown(["m1", "m2", "m3"], "m1")).toEqual({ kind: "move-seat", seat: "m1", under: "m2" });
    expect(moveDown(["m1"], "m1")).toBeNull();
  });
});
