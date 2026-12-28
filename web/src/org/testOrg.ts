// Story 5.2: abstract orgs the org chart's tests draw (no real project, no
// department vocabulary). `sampleOrg` is a human on top, a team with a head
// and three members, and a team under it whose head reports to the first
// team's head. `bigOrg(n)` is a head with n AI seats under a human.
import type { OrgDto } from "../api/generated/OrgDto";
import type { SeatDto } from "../api/generated/SeatDto";

export function seat(id: string, over: Partial<SeatDto> = {}): SeatDto {
  return {
    id,
    name: id.toUpperCase(),
    role: "Analyst",
    team: "core",
    reportsTo: null,
    human: false,
    account: "local-lmstudio",
    model: "example-local",
    tint: null,
    stepKeys: [],
    ...over,
  };
}

/** Story 5.8: a company with no hats, goals or notes. */
const NO_DIRECTION = { hats: [], goals: [], guidance: [], companySha256: "a1".repeat(32) };

export const sampleOrg: OrgDto = {
  ...NO_DIRECTION,
  company: "Example Co",
  teams: [
    { id: "top", name: "Top team", description: null, parent: null, seatCount: 1 },
    { id: "core", name: "Core team", description: null, parent: null, seatCount: 4 },
    { id: "support", name: "Support team", description: null, parent: "core", seatCount: 1 },
    { id: "empty", name: "Empty team", description: null, parent: null, seatCount: 0 },
  ],
  seats: [
    seat("boss", { name: "Boss", role: "Human seat", team: "top", human: true, account: null, model: null }),
    seat("lead", { name: "Lead", role: "Head", team: "core", reportsTo: "boss", stepKeys: ["gather"] }),
    seat("m1", { name: "M1", team: "core", stepKeys: ["summarise"] }),
    seat("m2", { name: "M2", team: "core", model: "other-model", account: "cloud" }),
    seat("m3", { name: "M3", team: "core" }),
    seat("sup", { name: "Sup", role: "Head", team: "support", reportsTo: "lead" }),
  ],
};

/** `sampleOrg` whose company declares the four hats with a live fact and one of its own (story 5.8). */
export const hatOrg: OrgDto = {
  ...sampleOrg,
  hats: [
    { id: "ceo", name: "CEO", seat: "boss" },
    { id: "vision-creator", name: "Vision Creator", seat: "boss" },
    { id: "reviewer", name: "Reviewer", seat: "boss" },
    { id: "developer", name: "Developer", seat: "boss" },
    { id: "chair", name: "Chair", seat: "boss" },
  ],
};

/** A human, a head under it and `n` more AI seats in the head's team. */
export function bigOrg(n: number): OrgDto {
  const seats: SeatDto[] = [
    seat("boss", { name: "Boss", role: "Human seat", team: "top", human: true, account: null, model: null }),
    seat("head", { name: "Head", role: "Head", team: "big", reportsTo: "boss" }),
  ];
  for (let i = 1; i <= n; i += 1) seats.push(seat(`s${i}`, { name: `S${i}`, team: "big" }));
  return {
    ...NO_DIRECTION,
    company: "Big Co",
    teams: [
      { id: "top", name: "Top team", description: null, parent: null, seatCount: 1 },
      { id: "big", name: "Big team", description: null, parent: null, seatCount: n + 1 },
    ],
    seats,
  };
}
