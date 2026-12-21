// @vitest-environment happy-dom
// Story 5.1 (mockups/key-org.html §1): the shell after the sign-in, and the
// Org route listing the project's teams from /api/v1/org.
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import type { SignInEnv } from "../api/session";
import { App } from "./App";

const CODE = "cd".repeat(32);
const ORG = {
  company: "Example Co",
  teams: [
    { id: "alpha", name: "Alpha team", description: "Does the first thing", parent: null, seatCount: 3 },
    { id: "beta", name: "Beta team", description: null, parent: "alpha", seatCount: 1 },
  ],
};

interface Seen {
  path: string;
  headers: Record<string, string>;
}

function rig(hash: string, org: () => Response = () => json(200, ORG)) {
  const seen: Seen[] = [];
  const env: SignInEnv = {
    hash,
    pathname: "/",
    replaceUrl: () => {},
    fetch: async (input, init) => {
      const path = String(input);
      seen.push({ path, headers: Object.fromEntries(new Headers(init?.headers).entries()) });
      if (path === "/api/v1/session" || path === "/api/v1/pair") return json(200, { csrf: "csrf-value" });
      if (path === "/api/v1/org") return org();
      return json(404, { code: "not-found", message: "no such route" });
    },
  };
  return { env, seen };
}

const json = (status: number, body: unknown) => new Response(JSON.stringify(body), { status });

afterEach(cleanup);

describe("the app shell", () => {
  it("signs in with the launch code and shows the company, the breadcrumb and the sidebar", async () => {
    const { env, seen } = rig(`#code=${CODE}`);
    render(<App env={env} />);
    expect(await screen.findByText("Example Co", { selector: "[data-slot='company-name']" })).toBeTruthy();

    const crumbs = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(crumbs).getByText("Org")).toBeTruthy();

    const main = screen.getByRole("navigation", { name: "Main" });
    const labels = ["Org", "Inbox", "Runs", "Workflows", "Tables", "Connectors", "Dashboards", "Models & Costs", "Settings"];
    for (const label of labels) expect(within(main).getByText(label), label).toBeTruthy();
    expect(within(main).getByText("Org").closest("a")?.getAttribute("aria-current")).toBe("page");
    // Not built yet: drawn, but not links.
    expect(within(main).getByText("Inbox").closest("[aria-disabled='true']")).toBeTruthy();

    const org = seen.find((s) => s.path === "/api/v1/org");
    expect(org?.headers["x-am-csrf"]).toBe("csrf-value");
  });

  it("lists the teams on the Org route and in the sidebar", async () => {
    const { env } = rig(`#code=${CODE}`);
    render(<App env={env} />);
    const list = await screen.findByRole("list", { name: "Teams" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
    expect(within(list).getByText("Alpha team")).toBeTruthy();
    expect(within(list).getByText("3 seats")).toBeTruthy();
    expect(within(list).getByText("1 seat")).toBeTruthy();
    const side = screen.getByRole("navigation", { name: "Teams" });
    expect(within(side).getByText("Beta team")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 1, name: "Org" })).toBeTruthy();
  });

  it("says so when the project has no teams", async () => {
    const { env } = rig(`#code=${CODE}`, () => json(200, { company: "Example Co", teams: [] }));
    render(<App env={env} />);
    expect(await screen.findByText("No teams yet")).toBeTruthy();
  });

  it("shows the refusal's message and fix when the config cannot be read", async () => {
    const { env } = rig(`#code=${CODE}`, () =>
      json(409, { code: "config-unreadable", message: "The project's config cannot be read.", fix: "Run `agentic validate`." }),
    );
    render(<App env={env} />);
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("The project's config cannot be read.");
    expect(alert.textContent).toContain("Run `agentic validate`.");
  });

  it("asks for the pairing code when there is no launch code, then signs in", async () => {
    const { env, seen } = rig("");
    render(<App env={env} />);
    const field = await screen.findByLabelText("Pairing code");
    fireEvent.change(field, { target: { value: "abcd2345" } });
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    await waitFor(() => expect(screen.getByText("Example Co")).toBeTruthy());
    expect(seen.map((s) => s.path)).toEqual(["/api/v1/pair", "/api/v1/org"]);
  });

  it("keeps the extension points for later stories: hold banner, toolbar actions, content, dialog root", async () => {
    const { env } = rig(`#code=${CODE}`);
    const { container } = render(<App env={env} />);
    await screen.findByText("Example Co", { selector: "[data-slot='company-name']" });
    for (const slot of ["hold-banner", "toolbar-actions", "content"]) {
      expect(container.querySelector(`[data-slot='${slot}']`), slot).toBeTruthy();
    }
    expect(document.getElementById("am-dialog-root")).toBeTruthy();
  });
});
