import type { CheckResult, Item, Project } from "./api";
import { fieldVal } from "./kinds";

export interface ExpiryAlert {
  item: Item;
  project?: Project;
  label: string;
  at: number;
  days: number;
}

function parseDate(v: string | undefined): number | null {
  if (!v) return null;
  const t = Date.parse(v);
  return Number.isNaN(t) ? null : t;
}

/** All known expiry dates (manual `expires` fields + checked domain / SSL), soonest first. */
export function collectExpiries(items: Item[], projects: Project[], checks: Record<string, CheckResult>): ExpiryAlert[] {
  const byId = new Map(projects.map((p) => [p.id, p]));
  const out: ExpiryAlert[] = [];
  const now = Date.now();
  for (const item of items) {
    const project = byId.get(item.projectId);
    const push = (label: string, at: number | null) => {
      if (at) out.push({ item, project, label, at, days: Math.floor((at - now) / 86_400_000) });
    };
    const c = checks[item.id];
    if (c?.domainExpiresAt) push("Domain", c.domainExpiresAt);
    else if (item.kind === "domain") push("Domain", parseDate(fieldVal(item, "expires")));
    if (c?.sslExpiresAt) push("SSL", c.sslExpiresAt);
    if (item.kind !== "domain") {
      const manual = parseDate(fieldVal(item, "expires"));
      if (manual) push(item.kind === "apikey" ? "Token" : "Gia hạn", manual);
    }
  }
  return out.sort((a, b) => a.at - b.at);
}

export function expiryTone(days: number): string {
  if (days < 0) return "text-red-400";
  if (days <= 14) return "text-red-300";
  if (days <= 30) return "text-amber-300";
  return "text-emerald-300";
}
