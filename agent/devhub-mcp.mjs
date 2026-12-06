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

const VERSION = "0.2.0";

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
      "Run a PowerShell command locally in the project's repo directory with the project's credentials injected as environment variables (e.g. CLOUDFLARE_API_TOKEN). With ssh_identity, a vault private_key is written to an owner-only one-shot file whose path is in DEVHUB_SSH_IDENTITY and each identity_env name (which must end in _IDENTITY); an existing key_path is passed through. The one-shot file is deleted when the command exits. It always needs approval unless the project has full access, and the path is redacted from output.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        command: { type: "string", description: "PowerShell command line." },
        cwd: { type: "string", description: "Optional sub-directory (relative to repo) or absolute path." },
        timeout_sec: { type: "number", description: "Default 120, max 1800." },
        ssh_identity: { type: "string", description: "SSH item title, id or host in the same project." },
        identity_env: {
          type: "array",
          items: { type: "string" },
          description: "Extra environment variable names for the SSH identity path; each must end in _IDENTITY (max 8).",
        },
      },
      required: ["command"],
    },
    run: async (a) =>
      formatRun(
        await call("POST", "/v1/run", {
          project: a.project,
          command: a.command,
          cwd: a.cwd,
          timeoutSec: a.timeout_sec,
          sshIdentity: a.ssh_identity,
          identityEnv: a.identity_env,
        })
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
      "Reveal one secret field (password, token, key). Requires the user's explicit approval unless the project has the 'full' access policy. Prefer devhub_run / devhub_ssh_exec which use secrets without revealing them.",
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
  {
    name: "devhub_kinds",
    description:
      "List the item kinds DevHub stores (ssh, domain, cloudflare, account, server, database, apikey, env, command, repo, link, note) with their standard field keys and which are secret. Read before devhub_save_item.",
    inputSchema: { type: "object", properties: {} },
    run: async () =>
      (await call("GET", "/v1/kinds")).kinds
        .map(
          (k) =>
            `${k.kind} — ${k.label} (section mặc định: ${k.defaultSection})${k.hint ? `\n    ${k.hint}` : ""}\n    fields: ${
              k.fields.map((f) => `${f.key}${f.secret ? " [secret]" : ""}`).join(", ") || "(tự do)"
            }`
        )
        .join("\n"),
  },
  {
    name: "devhub_save_item",
    description:
      "Create or update a resource in a DevHub project (server, domain, account, API key, env vars, command, link, note…). Use it to record infrastructure details the user gives you or that you discover, so they are stored encrypted in DevHub. " +
      "Create: give kind + title + fields. Update: give `item` (id or title) and only what changes; fields are merged by key, `removeFields` deletes keys. " +
      "Credentials go in fields (secret ones are stored encrypted and never shown back). For a .env file use kind=env with one field per variable. " +
      "Depending on the project's policy the user may have to approve the change in DevHub; overwriting an existing secret needs approval unless the project has the 'full' access policy.",
    inputSchema: {
      type: "object",
      properties: {
        ...projectProp,
        item: { type: "string", description: "Existing item id or title to update. Omit to create a new item." },
        kind: { type: "string", description: "Required when creating. See devhub_kinds." },
        title: { type: "string" },
        section: { type: "string", description: "Layer, e.g. Frontend, Backend, Hosting, Domain, DevOps, Database, Accounts." },
        tags: { type: "array", items: { type: "string" } },
        notes: { type: "string" },
        fields: {
          type: "array",
          description: "Fields to set. Keys from devhub_kinds are preferred (e.g. host, user, key_path for ssh).",
          items: {
            type: "object",
            properties: {
              key: { type: "string" },
              value: { type: "string" },
              secret: { type: "boolean", description: "Mark as secret (password, token, key…)." },
              label: { type: "string" },
            },
            required: ["key", "value"],
          },
        },
        removeFields: { type: "array", items: { type: "string" }, description: "Field keys to delete (update only)." },
        linkProjects: {
          type: "array",
          items: { type: "string" },
          description: "Other projects that share this item (e.g. one Cloudflare account used by several projects).",
        },
      },
    },
    run: async (a) => {
      const r = await call("POST", "/v1/item/save", a);
      return `${r.created ? "Đã tạo" : "Đã cập nhật"} item:\n${JSON.stringify(r.item, null, 2)}`;
    },
  },
  {
    name: "devhub_delete_item",
    description: "Delete a resource from a DevHub project. Requires the user's approval unless the project has the 'full' access policy.",
    inputSchema: {
      type: "object",
      properties: { ...projectProp, item: { type: "string", description: "Item id or title." } },
      required: ["item"],
    },
    run: async (a) => `Đã xóa: ${(await call("POST", "/v1/item/delete", a)).deleted}`,
  },
  {
    name: "devhub_save_project",
    description:
      "Create a new DevHub project (omit `project`, give `name`) or update an existing one's name, group, description, local repo path or agent instructions. Creating a project always needs the user's approval; new projects start with the 'ask' agent policy.",
    inputSchema: {
      type: "object",
      properties: {
        project: { type: "string", description: "Existing project id or name to update. Omit to create." },
        name: { type: "string" },
        group: { type: "string", description: "Workspace / client, e.g. Cá nhân, Khách hàng A." },
        description: { type: "string" },
        repoPath: { type: "string", description: "Absolute path of the local git repo." },
        agentNotes: { type: "string", description: "Instructions for agents working on this project (changing it needs approval unless the project has the 'full' access policy)." },
      },
    },
    run: async (a) => {
      const r = await call("POST", "/v1/project/save", a);
      return `${r.created ? "Đã tạo" : "Đã cập nhật"} project: ${JSON.stringify(r.project, null, 2)}`;
    },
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
              "DevHub manages the user's projects, servers, domains and cloud accounts. Start with devhub_context to learn the active project's infrastructure. Use devhub_run / devhub_wrangler / devhub_ssh_exec to act with the right credentials; secrets are injected, not revealed. When the user gives you infrastructure details or credentials to keep, store them with devhub_save_item (see devhub_kinds) instead of writing them to files.",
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
  let runExitCode;
  const separator = args.indexOf("--");
  const beforeSeparator = separator < 0 ? args : args.slice(0, separator);
  const commandTail = separator < 0 ? [] : args.slice(separator + 1);
  for (let i = 0; i < beforeSeparator.length; i++) {
    if (beforeSeparator[i] === "--project" || beforeSeparator[i] === "-p") opts.project = beforeSeparator[++i];
    else if (beforeSeparator[i] === "--timeout") opts.timeout_sec = Number(beforeSeparator[++i]);
    else if (beforeSeparator[i] === "--ssh-identity") {
      const value = beforeSeparator[++i];
      if (!value || value.startsWith("--")) throw new Error("--ssh-identity cần có tên item SSH.");
      opts.ssh_identity = value;
    } else if (beforeSeparator[i] === "--identity-env") {
      const value = beforeSeparator[++i];
      if (!value || value.startsWith("--")) throw new Error("--identity-env cần có tên biến môi trường.");
      (opts.identity_env ??= []).push(value);
    } else {
      rest.push(beforeSeparator[i]);
    }
  }
  rest.push(...commandTail);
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
      {
        const result = await call("POST", "/v1/run", {
          project: opts.project,
          command: more.join(" "),
          timeoutSec: opts.timeout_sec,
          sshIdentity: opts.ssh_identity,
          identityEnv: opts.identity_env,
        });
        out = formatRun(result);
        runExitCode = result.timedOut ? 124 : Number.isInteger(result.exitCode) ? result.exitCode : 1;
      }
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
    case "kinds":
      out = await byName("devhub_kinds").run({});
      break;
    case "save-item":
      out = await byName("devhub_save_item").run({ ...(opts.project ? { project: opts.project } : {}), ...JSON.parse(more.join(" ") || "{}") });
      break;
    case "delete-item":
      out = await byName("devhub_delete_item").run({ ...opts, item: more.join(" ") });
      break;
    case "save-project":
      out = await byName("devhub_save_project").run(JSON.parse(more.join(" ") || "{}"));
      break;
    default:
      out = `DevHub CLI
  status                         trạng thái app / project active
  projects                       danh sách project
  context [project]              briefing của project
  ssh <target> <command...>      chạy lệnh trên server
  run [--ssh-identity <item>] [--identity-env <TÊN>]... [--] <lệnh...>
    chạy PowerShell trong repo với env của project; --ssh-identity đưa SSH key một lần qua DEVHUB_SSH_IDENTITY
  wrangler <args...>             npx wrangler với tài khoản Cloudflare của project
  secret <item> <field>          lấy secret (cần duyệt, trừ dự án Toàn quyền)
  zones | dns <zone>             Cloudflare
  kinds                          các loại item và field chuẩn
  save-item '<json>'             tạo / sửa item, VD: '{"kind":"ssh","title":"VPS","fields":[{"key":"host","value":"1.2.3.4"}]}'
  delete-item <item>             xóa item (cần duyệt, trừ dự án Toàn quyền)
  save-project '<json>'          tạo / sửa project, VD: '{"name":"Shop","repoPath":"C:\\code\\shop"}'
Tùy chọn: --project <tên|id> --timeout <giây> --ssh-identity <item> --identity-env <TÊN>`
  }
  process.stdout.write(out + "\n");
  if (typeof runExitCode === "number") process.exitCode = runExitCode;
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
