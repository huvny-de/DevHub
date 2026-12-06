import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const cliPath = fileURLToPath(new URL("./devhub-mcp.mjs", import.meta.url));
const repoRoot = fileURLToPath(new URL("..", import.meta.url));

async function fakeBridge(responses) {
  const tempDir = await mkdtemp(join(tmpdir(), "devhub-agent-test-"));
  const requests = [];
  const server = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    requests.push({ path: req.url, body: JSON.parse(Buffer.concat(chunks).toString("utf8")) });
    res.writeHead(200, { "Content-Type": "application/json" });
    res.end(JSON.stringify(responses.shift() ?? { exitCode: 0, timedOut: false }));
  });
  await new Promise((resolveListen) => server.listen(0, "127.0.0.1", resolveListen));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const bridgeFile = join(tempDir, "bridge.json");
  await writeFile(bridgeFile, JSON.stringify({ port: address.port, token: "test-token" }));
  return { server, tempDir, bridgeFile, requests };
}

async function runCli(bridgeFile, args) {
  const child = spawn(process.execPath, [cliPath, "cli", ...args], {
    cwd: repoRoot,
    env: { ...process.env, DEVHUB_BRIDGE_FILE: bridgeFile },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const stdout = [];
  const stderr = [];
  child.stdout.on("data", (chunk) => stdout.push(chunk));
  child.stderr.on("data", (chunk) => stderr.push(chunk));
  const code = await new Promise((resolveExit, reject) => {
    child.once("error", reject);
    child.once("close", resolveExit);
  });
  return {
    code,
    stdout: Buffer.concat(stdout).toString("utf8"),
    stderr: Buffer.concat(stderr).toString("utf8"),
  };
}

async function closeBridge(bridge) {
  await new Promise((resolveClose, reject) =>
    bridge.server.close((error) => (error ? reject(error) : resolveClose()))
  );
  await rm(bridge.tempDir, { recursive: true, force: true });
}

test("run CLI forwards SSH identity options and preserves command args after --", async () => {
  const bridge = await fakeBridge([
    { exitCode: 0, timedOut: false, stdout: "", stderr: "" },
    { exitCode: 0, timedOut: false, stdout: "", stderr: "" },
  ]);
  try {
    const withIdentity = await runCli(bridge.bridgeFile, [
      "--project",
      "p",
      "run",
      "--ssh-identity",
      "VPS X",
      "--identity-env",
      "ACME_SSH_IDENTITY",
      "--",
      "pnpm",
      "infra:apply",
      "--apply",
      "--timeout",
      "5",
    ]);
    assert.equal(withIdentity.code, 0, withIdentity.stderr);
    assert.deepEqual(bridge.requests[0], {
      path: "/v1/run",
      body: {
        project: "p",
        command: "pnpm infra:apply --apply --timeout 5",
        sshIdentity: "VPS X",
        identityEnv: ["ACME_SSH_IDENTITY"],
      },
    });
    assert.equal("timeoutSec" in bridge.requests[0].body, false);

    const plain = await runCli(bridge.bridgeFile, ["run", "echo", "hello"]);
    assert.equal(plain.code, 0, plain.stderr);
    assert.deepEqual(bridge.requests[1], {
      path: "/v1/run",
      body: { command: "echo hello" },
    });
  } finally {
    await closeBridge(bridge);
  }
});

test("run CLI exits with the command status, including timeout 124", async () => {
  const bridge = await fakeBridge([
    { exitCode: 3, timedOut: false, stdout: "three", stderr: "" },
    { exitCode: null, timedOut: true, stdout: "", stderr: "" },
  ]);
  try {
    const failed = await runCli(bridge.bridgeFile, ["run", "exit", "3"]);
    assert.equal(failed.code, 3);
    assert.match(failed.stdout, /exit code: 3/);

    const timedOut = await runCli(bridge.bridgeFile, ["run", "sleep", "10"]);
    assert.equal(timedOut.code, 124);
    assert.match(timedOut.stdout, /timed out/);
  } finally {
    await closeBridge(bridge);
  }
});

test("run CLI rejects missing SSH identity option values", async () => {
  const bridge = await fakeBridge([]);
  try {
    const missingIdentity = await runCli(bridge.bridgeFile, ["run", "--ssh-identity"]);
    assert.equal(missingIdentity.code, 1);
    assert.match(missingIdentity.stderr, /--ssh-identity.*item SSH/);

    const missingEnv = await runCli(bridge.bridgeFile, ["run", "--identity-env"]);
    assert.equal(missingEnv.code, 1);
    assert.match(missingEnv.stderr, /--identity-env.*môi trường/);
    assert.deepEqual(bridge.requests, []);
  } finally {
    await closeBridge(bridge);
  }
});
