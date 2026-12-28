// @vitest-environment happy-dom
// Story 5.16: the first-run wizard with a fake server and the test's clock:
// which screen the status asks for, what step 1 sends and keeps, and when
// step 2 looks again, moves on by itself, or only turns Continue on.
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AccountCardDto } from "../api/generated/AccountCardDto";
import type { ProjectStatusDto } from "../api/generated/ProjectStatusDto";
import type { WizardDto } from "../api/generated/WizardDto";
import type { EventSocket } from "../api/events";
import type { SignInEnv } from "../api/session";
import { App } from "../app/App";
import { LOOK_AGAIN_MS } from "./ModelsStep";

const status = (over: Partial<ProjectStatusDto>): ProjectStatusDto => ({
  project: "not-open",
  folder: "/example/folder",
  refusal: null,
  step: 1,
  decision: null,
  ...over,
});
const AT_TWO = status({ project: "open", step: 2 });
const DONE = status({ project: "open", step: null });
const FACTS: WizardDto = {
  step: 1,
  companyFile: "/example/folder/company.yaml",
  timezone: "Europe/Berlin",
  currency: "EUR",
  currencies: ["EUR", "USD"],
  builtIn: [{ name: "Example tool", provider: "Example provider", state: "starting" }],
};
const card = (over: Partial<AccountCardDto>): AccountCardDto => ({
  id: "local-lmstudio",
  provider: "lmstudio",
  name: "LM Studio",
  onThisMac: true,
  host: "127.0.0.1:1234",
  key: null,
  state: "ready",
  words: "Run agentic accounts in a terminal.",
  models: ["model-a"],
  usedBy: [],
  action: "Check again",
  baseUrl: null,
  canChange: false,
  builtIn: true,
  ...over,
});
const OFF = card({ state: "not-running", models: [] });
const EMPTY = card({ state: "no-model", models: [] });
/** A keyless server the person added, as the list gives it: not asked yet. */
const bench = (state = "checking") =>
  card({
    id: "bench",
    provider: "openai-compatible",
    name: "bench",
    host: "127.0.0.1:8080",
    state,
    models: [],
    baseUrl: "http://127.0.0.1:8080/v1",
    canChange: true,
    builtIn: false,
  });
const BENCH_HEALTH = "/api/v1/accounts/bench/health";

const json = (code: number, body: unknown) => new Response(JSON.stringify(body), { status: code });

function rig(first: ProjectStatusDto) {
  const server = {
    status: first as ProjectStatusDto | null,
    facts: FACTS,
    /** What `GET /api/v1/wizard` answers in place of `facts`. */
    wizard: null as (() => Response) | null,
    cards: [OFF],
    /** What asking `bench`'s server answers (story 5.24's route). */
    health: (() => json(200, bench("not-running"))) as () => Response | Promise<Response>,
    /** What a post answers, by path. */
    posts: {} as Record<string, () => Response>,
  };
  const sent: Array<{ path: string; body: unknown }> = [];
  const gets: string[] = [];
  let hear: (raw: string) => void = () => {};
  const socket: EventSocket = {
    addEventListener: (type, listener) => {
      if (type === "message") hear = (raw) => listener({ data: raw });
    },
    close: () => {},
  };
  const env: SignInEnv = {
    hash: `#code=${"cd".repeat(32)}`,
    pathname: "/",
    replaceUrl: () => {},
    openSocket: () => socket,
    eventsUrl: "ws://example.invalid/events",
    fetch: async (input, init) => {
      const path = String(input);
      if (path === "/api/v1/session") return json(200, { csrf: "csrf-value" });
      if (init?.method === "POST") {
        sent.push({ path, body: JSON.parse(String(init.body)) });
        return server.posts[path]?.() ?? json(500, { code: "failed", message: "Not in this test." });
      }
      gets.push(path);
      if (path === "/api/v1/status" && server.status !== null) return json(200, server.status);
      if (path === "/api/v1/wizard") return server.wizard?.() ?? json(200, server.facts);
      if (path === "/api/v1/accounts") {
        return json(200, { cards: server.cards, defaultModel: null, pricesUpdated: null, problem: null });
      }
      if (path === BENCH_HEALTH) return server.health();
      if (path === "/api/v1/org") {
        return json(200, { company: "Example Co", teams: [], seats: [], hats: [], goals: [], guidance: [], companySha256: "" });
      }
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  render(<App env={env} />);
  return { server, sent, gets, hear: (raw: string) => act(async () => hear(raw)) };
}

/** Every answer on its way has come. */
const settle = () => act(async () => void (await vi.advanceTimersByTimeAsync(0)));
const pass = (ms: number) => act(async () => void (await vi.advanceTimersByTimeAsync(ms)));
const press = async (name: string | RegExp) => {
  fireEvent.click(screen.getByRole("button", { name }));
  await settle();
};
const next = () => screen.getByRole<HTMLButtonElement>("button", { name: "Continue" });
const inShell = () => screen.queryByText("Example Co", { selector: "[data-slot='company-name']" }) !== null;
const asked = (gets: string[], path: string) => gets.filter((p) => p === path).length;

beforeEach(() => void vi.useFakeTimers());
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("which screen", () => {
  it("asks for the status before the org, and reads no org while the wizard shows", async () => {
    const { gets } = rig(status({}));
    await settle();
    expect(screen.getByText("Step 1 of 4")).toBeTruthy();
    expect(gets).toEqual(["/api/v1/status", "/api/v1/wizard"]);
  });

  it("shows why a folder is refused, with nothing to press", async () => {
    rig(status({ step: null, refusal: "It holds no company.yaml." }));
    await settle();
    expect(screen.getByRole("alert").textContent).toContain("It holds no company.yaml.");
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("goes to the shell when the project is open, and when the status cannot be read", async () => {
    rig(DONE);
    await settle();
    expect(inShell()).toBe(true);
    cleanup();
    const failing = rig(DONE);
    failing.server.status = null;
    await settle();
    expect(inShell()).toBe(true);
  });

  it("follows another page: project.updated reads the status again, other frames do not", async () => {
    const { server, gets, hear } = rig(status({}));
    await settle();
    server.status = AT_TWO;
    await hear("not json");
    await hear(JSON.stringify({ kind: "run.updated", seq: 1, data: {} }));
    expect(asked(gets, "/api/v1/status")).toBe(1);
    await hear(JSON.stringify({ kind: "project.updated", seq: 2, data: {} }));
    await settle();
    expect(screen.getByText("Step 2 of 4")).toBeTruthy();
  });
});

describe("step 1", () => {
  it("fills in what this Mac says, sends the three answers, and goes on as the server says", async () => {
    const { server, sent } = rig(status({}));
    await settle();
    expect(screen.getByLabelText<HTMLInputElement>("Timezone").value).toBe("Europe/Berlin");
    expect(screen.getByLabelText<HTMLSelectElement>("Currency").value).toBe("EUR");
    fireEvent.change(screen.getByLabelText("Company name"), { target: { value: "Example Co" } });
    server.posts["/api/v1/wizard/company"] = () => json(200, AT_TWO);
    await press("Continue");
    expect(sent).toEqual([
      { path: "/api/v1/wizard/company", body: { name: "Example Co", timezone: "Europe/Berlin", currency: "EUR" } },
    ]);
    expect(screen.getByText("Step 2 of 4")).toBeTruthy();
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "Connect your models" }));
  });

  it("offers exactly the server's currencies", async () => {
    const { server } = rig(status({}));
    server.facts = { ...FACTS, currencies: ["EUR", "ZZQ"] };
    await settle();
    const select = screen.getByLabelText<HTMLSelectElement>("Currency");
    expect([...select.options].map((o) => o.value)).toEqual(["", "EUR", "ZZQ"]);
  });

  it("says which of the two this Mac does not give when it gives one", async () => {
    const { server } = rig(status({}));
    server.facts = { ...FACTS, timezone: null };
    await settle();
    expect(screen.getByText(/This Mac does not give a timezone/).textContent).toMatch(/choose/i);
    expect(screen.queryByText(/^From this Mac's settings/)).toBeNull();
    cleanup();
    const other = rig(status({}));
    other.server.facts = { ...FACTS, currency: null };
    await settle();
    expect(screen.getByText(/This Mac does not give a currency/).textContent).toMatch(/choose/i);
    expect(screen.queryByText(/^From this Mac's settings/)).toBeNull();
  });

  it("guesses nothing the Mac does not say", async () => {
    const { server } = rig(status({}));
    server.facts = { ...FACTS, timezone: null, currency: null };
    await settle();
    expect(screen.getByLabelText<HTMLInputElement>("Timezone").value).toBe("");
    expect(screen.getByLabelText<HTMLSelectElement>("Currency").value).toBe("");
  });

  it("says why it was refused and keeps what was typed", async () => {
    const { server } = rig(status({}));
    await settle();
    fireEvent.change(screen.getByLabelText("Company name"), { target: { value: "Example Co" } });
    server.posts["/api/v1/wizard/company"] = () => json(422, { code: "invalid", message: "No such timezone." });
    await press("Continue");
    expect(screen.getByRole("alert").textContent).toBe("No such timezone.");
    expect(screen.getByLabelText<HTMLInputElement>("Company name").value).toBe("Example Co");
    expect(next().disabled).toBe(false);
  });
});

describe.each<[string, () => Response, RegExp]>([
  [
    "the server is gone",
    () => {
      throw new TypeError("failed to fetch");
    },
    /could not be reached.*open the app again/i,
  ],
  [
    "the session is over",
    () =>
      json(401, {
        code: "session-required",
        message: "Sign in first: open the app from `agentic serve`, or enter its pairing code.",
        fix: "Run `agentic serve` and open the address it prints.",
      }),
    /no longer signed in.*open the app again/i,
  ],
  [
    "the words name another tool",
    () => json(500, { code: "failed", message: "Type this Command in a Terminal." }),
    /something went wrong/i,
  ],
])("when %s", (_, answer, words) => {
  const said = () => {
    const text = screen.getByRole("alert").textContent;
    expect(text).toMatch(words);
    for (const word of ["terminal", "command", "agentic "]) expect(text.toLowerCase()).not.toContain(word);
  };

  it("step 1 says so in the wizard's own words", async () => {
    const { server } = rig(status({}));
    await settle();
    fireEvent.change(screen.getByLabelText("Company name"), { target: { value: "Example Co" } });
    server.posts["/api/v1/wizard/company"] = answer;
    await press("Continue");
    said();
  });

  it("step 2's Continue says so too", async () => {
    const { server } = rig(AT_TWO);
    server.cards = [card({})];
    server.posts["/api/v1/wizard/complete"] = answer;
    await settle();
    await press("Continue");
    said();
  });

  it("so does a wizard that cannot be read", async () => {
    const { server } = rig(status({}));
    server.wizard = answer;
    await settle();
    said();
  });
});

describe("step 2", () => {
  const complete = (server: ReturnType<typeof rig>["server"]) => {
    server.posts["/api/v1/wizard/complete"] = () => json(200, DONE);
  };

  it("looks again while no model works; one found that way only turns Continue on", async () => {
    const { server, sent, gets } = rig(AT_TWO);
    await settle();
    expect(next().disabled).toBe(true);
    expect(screen.getByText("No model server found on this Mac.")).toBeTruthy();
    server.cards = [card({})];
    await pass(LOOK_AGAIN_MS);
    expect(next().disabled).toBe(false);
    expect(sent).toEqual([]);
    const before = asked(gets, "/api/v1/accounts");
    await pass(LOOK_AGAIN_MS * 3);
    expect(asked(gets, "/api/v1/accounts"), "a model works: nothing more to look for").toBe(before);
  });

  it("moves on by itself after Detect again, also when the model comes later", async () => {
    const { server, sent } = rig(AT_TWO);
    complete(server);
    await settle();
    await press("Detect again");
    expect(sent).toEqual([]);
    server.cards = [EMPTY];
    await pass(LOOK_AGAIN_MS);
    expect(sent).toEqual([]);
    server.cards = [card({})];
    await pass(LOOK_AGAIN_MS);
    expect(sent).toEqual([{ path: "/api/v1/wizard/complete", body: { step: 2 } }]);
    expect(inShell()).toBe(true);
  });

  it("stops looking while the Account dialog is open, and once the step is gone", async () => {
    const { gets } = rig(AT_TWO);
    await settle();
    await press(/Add a key later/);
    await press("Add API key");
    const before = asked(gets, "/api/v1/accounts");
    await pass(LOOK_AGAIN_MS * 3);
    expect(asked(gets, "/api/v1/accounts")).toBe(before);
    await press("Cancel");
    await pass(LOOK_AGAIN_MS);
    expect(asked(gets, "/api/v1/accounts")).toBe(before + 1);
    cleanup();
    await pass(LOOK_AGAIN_MS * 3);
    expect(asked(gets, "/api/v1/accounts")).toBe(before + 1);
  });

  // Story 5.30 (DR-468): the Account dialog the wizard opens names no tool either,
  // at its first call, at the new-key check and at the confirmed call.
  describe("the Add Account dialog when the app stops answering", () => {
    const ADD = "/api/v1/accounts/add";
    const gone = () => {
      throw new TypeError("failed to fetch");
    };
    const issued = () =>
      json(202, {
        requestId: "r1",
        expiresAt: new Date(Date.now() + 120_000).toISOString(),
        sentence: "What is confirmed.",
        hostWords: "Calls will go to api.anthropic.com",
        key: "new",
      });
    const token = JSON.stringify({ kind: "confirm.token", seq: 1, data: { requestId: "r1", token: "0".repeat(64) } });

    async function open(first: () => Response) {
      const { server, hear } = rig(AT_TWO);
      await settle();
      await press(/Add a key later/);
      await press("Add API key");
      const dialog = screen.getByRole("dialog", { name: "Add an Account" });
      fireEvent.change(within(dialog).getByLabelText("Provider"), { target: { value: "anthropic" } });
      fireEvent.change(within(dialog).getByLabelText("Id"), { target: { value: "cloud" } });
      server.posts[ADD] = first;
      fireEvent.click(within(dialog).getByRole("button", { name: "Continue" }));
      await settle();
      return { server, hear, dialog };
    }

    const plain = (dialog: HTMLElement) => {
      const text = within(dialog).getByRole("alert").textContent;
      expect(text).toMatch(/not answering.*open the app again.*reload this page/i);
      for (const word of ["agentic ", "terminal", "command"]) expect(dialog.textContent.toLowerCase()).not.toContain(word);
    };

    /** The dialog at its second step. */
    async function second() {
      const opened = await open(issued);
      await opened.hear(token);
      await settle();
      expect(within(opened.dialog).getByLabelText("Key")).toBeTruthy();
      return opened;
    }

    it("says it plainly at its first call", async () => {
      const { dialog } = await open(gone);
      plain(dialog);
    });

    it("says it plainly at the new-key check", async () => {
      const { server, dialog } = await second();
      server.posts[ADD] = gone;
      fireEvent.click(within(dialog).getByLabelText("Check the key with the provider"));
      await settle();
      plain(dialog);
    });

    it("says it plainly at the confirmed call", async () => {
      const { server, dialog } = await second();
      server.posts[ADD] = gone;
      fireEvent.change(within(dialog).getByLabelText("Key"), { target: { value: "sk-ant-canary-wizard-5a30-WXYZ" } });
      fireEvent.change(within(dialog).getByLabelText("Type cloud to confirm"), { target: { value: "cloud" } });
      fireEvent.click(within(dialog).getByRole("button", { name: "Add" }));
      await settle();
      plain(dialog);
    });
  });

  it("says every state in its own words, never the card's", async () => {
    const { server } = rig(AT_TWO);
    const states = [
      "no-model",
      "not-running",
      "key-missing",
      "key-refused",
      "not-confirmed",
      "unfinished",
      "not-in-file",
      "unknown",
    ];
    server.cards = [
      EMPTY,
      card({ id: "local-ollama", name: "Ollama", state: "no-model" }),
      ...states.map((state) => card({ id: `own-${state}`, name: state, state })),
    ];
    await settle();
    expect(screen.getByText(/^LM Studio is running, but no model is loaded\./)).toBeTruthy();
    expect(screen.getByText(/^Ollama is running, but no model /)).toBeTruthy();
    expect(screen.getByText(/^Nobody confirmed where its calls go\./)).toBeTruthy();
    const text = document.body.textContent.toLowerCase();
    for (const word of ["terminal", "command", "agentic "]) expect(text).not.toContain(word);
  });

  // Story 5.24: a keyless server the person added is ready only once asked.
  it("counts a keyless server only once it answered that it is ready", async () => {
    const { server, sent, gets } = rig(AT_TWO);
    server.cards = [OFF, bench()];
    let answer: (response: Response) => void = () => {};
    server.health = () => new Promise((resolve) => (answer = resolve));
    await settle();
    expect(asked(gets, BENCH_HEALTH)).toBe(1);
    expect(screen.getByText("Checking…")).toBeTruthy();
    expect(screen.queryByText("Ready")).toBeNull();
    expect(next().disabled).toBe(true);
    await pass(LOOK_AGAIN_MS * 3);
    expect(asked(gets, BENCH_HEALTH), "it is still being asked").toBe(1);
    answer(json(200, bench("ready")));
    await settle();
    expect(screen.getByText("Ready")).toBeTruthy();
    expect(next().disabled).toBe(false);
    expect(sent, "only Detect again moves on").toEqual([]);
    await pass(LOOK_AGAIN_MS * 3);
    expect(asked(gets, BENCH_HEALTH), "a model works: nothing more to look for").toBe(1);
  });

  it("asks a stopped keyless server again, and says so meanwhile", async () => {
    const { server, gets } = rig(AT_TWO);
    server.cards = [OFF, bench()];
    await settle();
    const stopped = "It is not answering. Start it, then Check again.";
    expect(screen.getByText(stopped)).toBeTruthy();
    expect(next().disabled).toBe(true);
    let answer: (response: Response) => void = () => {};
    server.health = () => new Promise((resolve) => (answer = resolve));
    await pass(LOOK_AGAIN_MS);
    expect(asked(gets, BENCH_HEALTH)).toBe(2);
    expect(screen.getByText(stopped), "what it last said stays while it is asked").toBeTruthy();
    answer(json(422, { code: "invalid", message: "Run this in a terminal." }));
    await settle();
    expect(screen.getByText("It could not be checked.")).toBeTruthy();
    expect(next().disabled).toBe(true);
    server.health = () => json(200, bench("ready"));
    await press("Check again");
    expect(next().disabled).toBe(false);
  });

  it("moves on by itself after Detect again once a keyless server answers", async () => {
    const { server, sent } = rig(AT_TWO);
    complete(server);
    await settle();
    server.cards = [OFF, bench()];
    await press("Detect again");
    expect(sent, "it is not answering").toEqual([]);
    server.health = () => json(200, bench("ready"));
    await pass(LOOK_AGAIN_MS);
    expect(sent).toEqual([{ path: "/api/v1/wizard/complete", body: { step: 2 } }]);
    expect(inShell()).toBe(true);
  });

  it("goes on looking after a health answer that was cut off", async () => {
    const { server } = rig(AT_TWO);
    server.cards = [OFF, bench()];
    server.health = () => new Response("{", { status: 200, headers: { "content-type": "application/json" } });
    await settle();
    expect(screen.getByText("It could not be checked.")).toBeTruthy();
    server.health = () => json(200, bench("ready"));
    await pass(LOOK_AGAIN_MS);
    expect(next().disabled).toBe(false);
  });

  it("drops a health answer that a newer look has replaced", async () => {
    const { server } = rig(AT_TWO);
    server.cards = [OFF, bench()];
    let late: (response: Response) => void = () => {};
    server.health = () => new Promise((resolve) => (late = resolve));
    await settle();
    server.health = () => json(200, bench("not-running"));
    await press("Check again");
    late(json(200, bench("ready")));
    await settle();
    expect(screen.queryByText("Ready")).toBeNull();
    expect(next().disabled).toBe(true);
  });

  it("is not held up by a slow keyless server when another model works", async () => {
    const { server } = rig(AT_TWO);
    server.cards = [card({}), bench()];
    server.health = () => new Promise(() => {});
    await settle();
    expect(next().disabled).toBe(false);
    expect(screen.getByText("Checking…")).toBeTruthy();
  });

  it("lists each built-in with what does it, starting until it is ready", async () => {
    const { server } = rig(AT_TWO);
    const [starting] = FACTS.builtIn;
    server.wizard = () => json(200, { ...FACTS, builtIn: [starting, { ...starting, name: "Other tool", state: "ready" }] });
    await settle();
    const list = document.querySelector(".wizard-built-in");
    expect([...(list?.children ?? [])].map((item) => item.textContent)).toEqual([
      "Example tool · Example providerStarting…",
      "Other tool · Example providerReady",
    ]);
    expect(screen.getByRole("heading", { name: "Built in, no key needed" })).toBeTruthy();
  });

  it("shows no built-in list and no heading for it when nothing is built in", async () => {
    const { server } = rig(AT_TWO);
    server.wizard = () => json(200, { ...FACTS, builtIn: [] });
    await settle();
    expect(screen.getByRole("heading", { name: "Connect your models" })).toBeTruthy();
    expect(screen.queryByText("Built in, no key needed")).toBeNull();
    expect(document.querySelector(".wizard-built-in")).toBeNull();
  });

  it("Return on the step advances once a model works; a refusal is said and the step stays", async () => {
    const { server, sent } = rig(AT_TWO);
    await settle();
    const title = screen.getByRole("heading", { name: "Connect your models" });
    fireEvent.keyDown(title, { key: "Enter" });
    await settle();
    expect(sent).toEqual([]);
    server.cards = [card({})];
    await press("Detect again");
    expect(screen.getByRole("alert").textContent).toBe("Not in this test.");
    expect(sent).toHaveLength(1);
    fireEvent.keyDown(title, { key: "Escape" });
    fireEvent.keyDown(title, { key: "Enter", repeat: true });
    await settle();
    expect(sent).toHaveLength(1);
    complete(server);
    fireEvent.keyDown(title, { key: "Enter" });
    await settle();
    expect(inShell()).toBe(true);
  });
});
