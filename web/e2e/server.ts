// Story 5.1: a real `agentic serve --no-browser` for each test, on a scratch
// copy of a fixture project with its own HOME, so nothing of the owner's is
// touched. The terminal prints the port and a pairing code (the launch code
// goes only to the browser the server opens itself, AD-13).
import { test as base } from "@playwright/test";
import { type ChildProcess, spawn } from "node:child_process";
import { cpSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const ROOT = resolve(import.meta.dirname, "../..");

export interface Served {
  origin: string;
  pairingCode: string;
}

function binary(): string {
  if (process.env.AGENTIC_BIN) return process.env.AGENTIC_BIN;
  const target = process.env.CARGO_TARGET_DIR ?? join(ROOT, "target");
  return join(resolve(ROOT, target), "debug", "agentic");
}

async function start(): Promise<{ served: Served; stop: () => void }> {
  const scratch = mkdtempSync(join(tmpdir(), "am-e2e-"));
  const project = join(scratch, "project");
  cpSync(join(ROOT, "fixtures/projects/valid"), project, { recursive: true });
  const home = join(scratch, "home");
  const child: ChildProcess = spawn(binary(), ["serve", "--no-browser", "--port", "0", "--project", project], {
    env: { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), XDG_CONFIG_HOME: join(home, "config") },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let seen = "";
  const served = await new Promise<Served>((done, fail) => {
    const timer = setTimeout(() => fail(new Error(`agentic serve did not print its port and pairing code:\n${seen}`)), 30_000);
    const look = (chunk: Buffer) => {
      seen += chunk.toString();
      const port = /serving on http:\/\/127\.0\.0\.1:(\d+)/.exec(seen)?.[1];
      const code = /pairing code ([A-Z2-7]{8})/.exec(seen)?.[1];
      if (port && code) {
        clearTimeout(timer);
        done({ origin: `http://127.0.0.1:${port}`, pairingCode: code });
      }
    };
    child.stdout?.on("data", look);
    child.stderr?.on("data", look);
    child.on("exit", (status) => fail(new Error(`agentic serve exited (${status}):\n${seen}`)));
  });
  return {
    served,
    stop: () => {
      child.removeAllListeners("exit");
      child.kill("SIGTERM");
      rmSync(scratch, { recursive: true, force: true });
    },
  };
}

export const test = base.extend<{ served: Served }>({
  served: async ({}, use) => {
    const { served, stop } = await start();
    try {
      await use(served);
    } finally {
      stop();
    }
  },
});

export { expect } from "@playwright/test";
