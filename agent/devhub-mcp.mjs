#!/usr/bin/env node
// DevHub agent bridge client — zero dependencies, Node >= 18.
//
//   MCP server (stdio):   node devhub-mcp.mjs
//   CLI:                  node devhub-mcp.mjs cli <command> [...]
//
// Talks to the running DevHub desktop app over 127.0.0.1 using the token in
// %APPDATA%\com.devhub.desktop\bridge.json (override: DEVHUB_BRIDGE_FILE).
// All diagnostics go to stderr; stdout carries only JSON-RPC.

import { readFileSync } from "node:fs";
import { request } from "node:http";
import { join } from "node:path";
import { homedir } from "node:os";
import { createInterface } from "node:readline";

const VERSION = "0.1.0";

function bridgeFile() {
  if (process.env.DEVHUB_BRIDGE_FILE) return process.env.DEVHUB_BRIDGE_FILE;
  const base =
    process.env.APPDATA ||
    (process.platform === "darwin"
      ? join(homedir(), "Library", "Application Support")
      : process.env.XDG_DATA_HOME || join(homedir(), ".local", "share"));
  return join(base, "com.devhub.desktop", "bridge.json");
}

function readBridge() {
  try {
    return JSON.parse(readFileSync(bridgeFile(), "utf8"));
  } catch {
    throw new Error(
      "DevHub chưa chạy hoặc agent bridge đang tắt (không đọc được " + bridgeFile() + "). Hãy mở DevHub và bật Agent bridge."
    );
  }
}

function call(method, path, body) {
  const info = readBridge();
  const payload = body === undefined ? undefined : Buffer.from(JSON.stringify(body));
  return new Promise((resolve, reject) => {
    const req = request(
      {
        host: "127.0.0.1",
        port: info.port,
        path,
        method,
        headers: {
          Authorization: `Bearer ${info.token}`,
          Host: `127.0.0.1:${info.port}`,
          ...(payload ? { "Content-Type": "application/json", "Content-Length": payload.length } : {}),
        },
      },
      (res) => {
        const chunks = [];
        res.on("data", (c) => chunks.push(c));
        res.on("end", () => {
          const text = Buffer.concat(chunks).toString("utf8");
          let json;
          try {
            json = JSON.parse(text);
          } catch {
            json = { ok: false, error: text || `HTTP ${res.statusCode}` };
          }
          if (res.statusCode >= 400) reject(new Error(json.error || `HTTP ${res.statusCode}`));
          else resolve(json);
        });
      }
    );
    req.on("error", (e) =>
      reject(new Error(`Không kết nối được DevHub (${e.code || e.message}). App có đang mở không?`))
    );
    if (payload) req.write(payload);
    req.end();
  });
}

const qs = (o) => {
  const p = new URLSearchParams();
  for (const [k, v] of Object.entries(o)) if (v !== undefined && v !== null && v !== "") p.set(k, String(v));
  const s = p.toString();
  return s ? `?${s}` : "";
};

function formatRun(r) {
  const parts = [`exit code: ${r.exitCode ?? "?"}${r.timedOut ? " (timed out)" : ""}`];
  if (r.stdout) parts.push(`--- stdout ---\n${r.stdout}`);
  if (r.stderr) parts.push(`--- stderr ---\n${r.stderr}`);
  return parts.join("\n");
}

const projectProp = {
  project: {
    type: "string",
    description: "Project id or name. Omit to use the project currently active in DevHub.",
  },
};

const TOOLS = [
  {
    name: "devhub_status",
    description: "Check DevHub is running/unlocked and which project is active.",
    inputSchema: { type: "object", properties: {} },
    run: async () => JSON.stringify(await call("GET", "/v1/status"), null, 2),
  },
  {
    name: "devhub_list_projects",
    description: "List projects the user has exposed to agents (name, repo path, policy, active flag).",
    inputSchema: { type: "object", properties: {} },
    run: async () => {
      const r = await call("GET", "/v1/projects");
      return r.projects
        .map(
          (p) =>
            `${p.active ? "★ " : "- "}${p.name}  [policy: ${p.policy}]${p.group ? `  group: ${p.group}` : ""}\n    id: ${p.id}${p.repoPath ? `\n    repo: ${p.repoPath}` : ""}${p.description ? `\n    ${p.description}` : ""}`
        )
        .join("\n") || "(no projects exposed to agents)";
    },
  },
  {
    name: "devhub_context",
    description:
      "Get the briefing for a project: owner instructions, infrastructure (servers, domains, Cloudflare, hosting, accounts), ssh targets and env var names. Call this first when starting work on a project. Never contains secret values.",
    inputSchema: { type: "object", properties: { ...projectProp } },
    run: async (a) => (await call("GET", `/v1/context${qs({ project: a.project })}`)).markdown,
  },
  {
    name: "devhub_ssh_exec",
    description:
      "Run a non-interactive shell command on a project's SSH server (key auth, BatchMode). May require the user's approval in DevHub.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        target: { type: "string", description: "SSH item title, id or host (see devhub_context)." },
        command: { type: "string", description: "Command executed by the remote shell." },
        timeout_sec: { type: "number", description: "Default 120, max 1800." },
      },
      required: ["target", "command"],
    },
    run: async (a) =>
      formatRun(
        await call("POST", "/v1/ssh/exec", {
          project: a.project,
          target: a.target,
          command: a.command,
          timeoutSec: a.timeout_sec,
        })
      ),
  },
  {
    name: "devhub_run",
    description:
      "Run a PowerShell command locally in the project's repo directory with the project's credentials injected as environment variables (e.g. CLOUDFLARE_API_TOKEN). May require approval.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        command: { type: "string", description: "PowerShell command line." },
        cwd: { type: "string", description: "Optional sub-directory (relative to repo) or absolute path." },
        timeout_sec: { type: "number", description: "Default 120, max 1800." },
      },
      required: ["command"],
    },
    run: async (a) =>
      formatRun(
        await call("POST", "/v1/run", { project: a.project, command: a.command, cwd: a.cwd, timeoutSec: a.timeout_sec })
      ),
  },
  {
    name: "devhub_wrangler",
    description:
      "Run Cloudflare wrangler (`npx wrangler <args>`) in the project's repo with the project's Cloudflare account/token, avoiding cross-account mistakes. May require approval.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        args: { type: "string", description: "Arguments, e.g. `deploy` or `d1 list` or `whoami`." },
        cwd: { type: "string", description: "Optional sub-directory containing wrangler config." },
        timeout_sec: { type: "number", description: "Default 600, max 1800." },
      },
      required: ["args"],
    },
    run: async (a) =>
      formatRun(
        await call("POST", "/v1/wrangler", { project: a.project, args: a.args, cwd: a.cwd, timeoutSec: a.timeout_sec })
      ),
  },
  {
    name: "devhub_get_secret",
    description:
      "Reveal one secret field (password, token, key). ALWAYS requires the user's explicit approval. Prefer devhub_run / devhub_ssh_exec which use secrets without revealing them.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        item: { type: "string", description: "Item title or id." },
        field: { type: "string", description: "Field key, e.g. password, api_token." },
      },
      required: ["item", "field"],
    },
    run: async (a) => (await call("POST", "/v1/secret", { project: a.project, item: a.item, field: a.field })).value,
  },
  {
    name: "devhub_cloudflare_zones",
    description: "List Cloudflare zones for the project's Cloudflare account.",
    inputSchema: {
      type: "object",
      properties: { ...projectProp, item: { type: "string", description: "Cloudflare item (optional)." } },
    },
    run: async (a) => JSON.stringify((await call("GET", `/v1/cloudflare/zones${qs(a)}`)).zones, null, 2),
  },
  {
    name: "devhub_cloudflare_dns",
    description: "List DNS records of a Cloudflare zone (zone name like example.com, or zone id).",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        zone: { type: "string" },
        item: { type: "string", description: "Cloudflare item (optional)." },
      },
      required: ["zone"],
    },
    run: async (a) => JSON.stringify((await call("GET", `/v1/cloudflare/dns${qs(a)}`)).records, null, 2),
  },
];

// ---------------- MCP stdio server ----------------

function startMcp() {
  const send = (msg) => process.stdout.write(JSON.stringify(msg) + "\n");
  const rl = createInterface({ input: process.stdin });
  rl.on("line", async (line) => {
    if (!line.trim()) return;
    let msg;
    try {
      msg = JSON.parse(line);
    } catch {
      send({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "Parse error" } });
      return;
    }
    const { id, method, params } = msg;
    const reply = (result) => id !== undefined && send({ jsonrpc: "2.0", id, result });
    const fail = (code, message) => id !== undefined && send({ jsonrpc: "2.0", id, error: { code, message } });
    try {
      switch (method) {
        case "initialize":
          reply({
            protocolVersion: params?.protocolVersion || "2025-06-18",
            capabilities: { tools: {} },
            serverInfo: { name: "devhub", version: VERSION },
            instructions:
              "DevHub manages the user's projects, servers, domains and cloud accounts. Start with devhub_context to learn the active project's infrastructure. Use devhub_run / devhub_wrangler / devhub_ssh_exec to act with the right credentials; secrets are injected, not revealed.",
          });
          break;
        case "ping":
          reply({});
          break;
        case "tools/list":
          reply({ tools: TOOLS.map(({ name, description, inputSchema }) => ({ name, description, inputSchema })) });
          break;
        case "tools/call": {
          const tool = TOOLS.find((t) => t.name === params?.name);
          if (!tool) return fail(-32602, `Unknown tool: ${params?.name}`);
          try {
            const text = await tool.run(params?.arguments || {});
            reply({ content: [{ type: "text", text: String(text) }] });
          } catch (e) {
            reply({ content: [{ type: "text", text: `Error: ${e.message}` }], isError: true });
          }
          break;
        }
        default:
          if (method?.startsWith("notifications/")) return;
          fail(-32601, `Method not found: ${method}`);
      }
    } catch (e) {
      process.stderr.write(`[devhub-mcp] ${e.stack || e}\n`);
      fail(-32603, String(e.message || e));
    }
  });
  process.stderr.write(`[devhub-mcp] ready (bridge file: ${bridgeFile()})\n`);
}

// ---------------- CLI ----------------

async function cli(args) {
  const opts = {};
  const rest = [];
  for (let i = 0; i < args.length; i++) {
    if (args[i] === "--project" || args[i] === "-p") opts.project = args[++i];
    else if (args[i] === "--timeout") opts.timeout_sec = Number(args[++i]);
    else rest.push(args[i]);
  }
  const [cmd, ...more] = rest;
  const byName = (n) => TOOLS.find((t) => t.name === n);
  let out;
  switch (cmd) {
    case "status":
      out = await byName("devhub_status").run({});
      break;
    case "projects":
      out = await byName("devhub_list_projects").run({});
      break;
    case "context":
      out = await byName("devhub_context").run({ project: more[0] || opts.project });
      break;
    case "ssh":
      out = await byName("devhub_ssh_exec").run({ ...opts, target: more[0], command: more.slice(1).join(" ") });
      break;
    case "run":
      out = await byName("devhub_run").run({ ...opts, command: more.join(" ") });
      break;
    case "wrangler":
      out = await byName("devhub_wrangler").run({ ...opts, args: more.join(" ") });
      break;
    case "secret":
      out = await byName("devhub_get_secret").run({ ...opts, item: more[0], field: more[1] });
      break;
    case "zones":
      out = await byName("devhub_cloudflare_zones").run(opts);
      break;
    case "dns":
      out = await byName("devhub_cloudflare_dns").run({ ...opts, zone: more[0] });
      break;
    default:
      out = `DevHub CLI
  status                         trạng thái app / project active
  projects                       danh sách project
  context [project]              briefing của project
  ssh <target> <command...>      chạy lệnh trên server
  run <command...>               chạy PowerShell trong repo với env của project
  wrangler <args...>             npx wrangler với tài khoản Cloudflare của project
  secret <item> <field>          lấy secret (cần duyệt)
  zones | dns <zone>             Cloudflare
Tùy chọn: --project <tên|id>  --timeout <giây>`;
  }
  process.stdout.write(out + "\n");
}

const argv = process.argv.slice(2);
if (argv[0] === "cli") {
  cli(argv.slice(1)).catch((e) => {
    process.stderr.write(`Error: ${e.message}\n`);
    process.exit(1);
  });
} else {
  startMcp();
}
