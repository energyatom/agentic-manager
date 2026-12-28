// Story 5.6 (EXPERIENCE State Patterns, "No internet"): which seats wait for
// the network while the browser is offline. Written first.
import { describe, expect, it } from "vitest";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { AccountsDto } from "../api/generated/AccountsDto";
import { applyStep, EMPTY_LIVE, seatStatus, teamStatus } from "./live";
import { cloudSeats } from "./network";
import { seat } from "./testOrg";

const card = (id: string, name: string, onThisMac: boolean) => ({ id, name, onThisMac }) as AccountCardDto;
const accounts = (defaultModel: string | null): AccountsDto => ({
  cards: [card("cloud", "My cloud", false), card("local", "LM Studio", true)],
  defaultModel,
  pricesUpdated: null,
  problem: null,
  migrate: null,
});

const onCloud = seat("a", { account: "cloud", model: "large", stepKeys: ["one"] });
const onMac = seat("b", { account: "local", model: "small", stepKeys: ["two"] });
const byDefault = seat("c", { account: null, model: null });
const person = seat("d", { account: null, model: null, human: true });
const all = [onCloud, onMac, byDefault, person];

describe("the seats on a cloud Account", () => {
  it("by their own Account, or the company default's", () => {
    expect([...cloudSeats(all, accounts("My cloud › large"))]).toEqual(["a", "c"]);
    expect([...cloudSeats(all, accounts("LM Studio › small"))]).toEqual(["a"]);
    expect([...cloudSeats(all, accounts(null))]).toEqual(["a"]);
  });
  it("none when the Accounts were not read, or do not hold the seat's", () => {
    expect([...cloudSeats(all, null)]).toEqual([]);
    expect([...cloudSeats([seat("e", { account: "gone", model: "x" })], accounts(null))]).toEqual([]);
  });
});

describe("a seat that waits for the network", () => {
  const waiting = new Set(["a"]);
  const step = (id: string, stepKey: string) => ({ id, stepKey, status: "running" });
  it("says so, and a local seat goes on", () => {
    const live = applyStep(applyStep(EMPTY_LIVE, step("1", "one")), step("2", "two"));
    expect(seatStatus(onCloud, live, waiting)).toEqual({ kind: "waiting", words: "Waiting for network" });
    expect(seatStatus(onMac, live, waiting)).toEqual({ kind: "running", words: "Working…" });
    expect(seatStatus(onCloud, live).kind).toBe("running");
  });
  it("its team counts who works, and says when only the network is waited for", () => {
    const live = applyStep(EMPTY_LIVE, step("2", "two"));
    expect(teamStatus([onCloud, onMac], live, waiting)).toEqual({ kind: "running", words: "1 working" });
    expect(teamStatus([onCloud, onMac], EMPTY_LIVE, waiting)).toEqual({ kind: "waiting", words: "Waiting for network" });
  });
});
