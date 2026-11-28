import { Cloud, ExternalLink, Loader2, Pencil, Plus, RefreshCw, Trash2, Zap } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { api, type CfDns, type CfZone, type Item } from "../lib/api";
import { useStore } from "../store";
import { Button, Empty, IconButton, Label, Modal, Toggle, confirmDialog } from "./ui";

const TYPES = ["A", "AAAA", "CNAME", "TXT", "MX", "NS", "SRV", "CAA"];

function DnsEditor({
  initial,
  zone,
  onClose,
  onSave,
}: {
  initial: Partial<CfDns>;
  zone: CfZone;
  onClose: () => void;
  onSave: (r: Partial<CfDns>) => Promise<void>;
}) {
  const [r, setR] = useState<Partial<CfDns>>({ type: "A", ttl: 1, proxied: true, ...initial });
  const [busy, setBusy] = useState(false);
  const proxiable = ["A", "AAAA", "CNAME"].includes(r.type ?? "");
  const submit = async () => {
    setBusy(true);
    try {
      await onSave({ ...r, proxied: proxiable ? r.proxied : undefined });
    } finally {
      setBusy(false);
    }
  };
  return (
    <Modal
      title={`${r.id ? "Sửa" : "Thêm"} DNS record · ${zone.name}`}
      onClose={onClose}
      width="max-w-lg"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Hủy
          </Button>
          <Button variant="primary" onClick={submit} disabled={busy || !r.name || !r.content}>
            {busy && <Loader2 size={14} className="animate-spin" />} Lưu
          </Button>
        </>
      }
    >
      <div className="grid grid-cols-[110px_1fr] gap-3">
        <div>
          <Label>Loại</Label>
          <select className="field-input" value={r.type} onChange={(e) => setR({ ...r, type: e.target.value })}>
            {TYPES.map((t) => (
              <option key={t}>{t}</option>
            ))}
          </select>
        </div>
        <div>
          <Label hint={`@ hoặc sub — .${zone.name}`}>Tên</Label>
          <input className="field-input" value={r.name ?? ""} onChange={(e) => setR({ ...r, name: e.target.value })} placeholder="app" />
        </div>
      </div>
      <div className="mt-3">
        <Label>Nội dung</Label>
        <input
          className="field-input font-mono text-[12.5px]"
          value={r.content ?? ""}
          onChange={(e) => setR({ ...r, content: e.target.value })}
          placeholder={r.type === "CNAME" ? "target.example.com" : "203.0.113.10"}
        />
      </div>
      <div className="mt-3 grid grid-cols-2 gap-3">
        <div>
          <Label>TTL</Label>
          <select className="field-input" value={r.ttl} onChange={(e) => setR({ ...r, ttl: Number(e.target.value) })}>
            <option value={1}>Auto</option>
            <option value={300}>5 phút</option>
            <option value={3600}>1 giờ</option>
            <option value={86400}>1 ngày</option>
          </select>
        </div>
        {r.type === "MX" && (
          <div>
            <Label>Priority</Label>
            <input
              className="field-input"
              type="number"
              value={r.priority ?? 10}
              onChange={(e) => setR({ ...r, priority: Number(e.target.value) })}
            />
          </div>
        )}
      </div>
      {proxiable && (
        <div className="mt-4">
          <Toggle checked={!!r.proxied} onChange={(v) => setR({ ...r, proxied: v })} label="Proxied (đám mây cam)" />
        </div>
      )}
    </Modal>
  );
}

function AccountView({ item }: { item: Item }) {
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const [zones, setZones] = useState<CfZone[] | null>(null);
  const [zoneId, setZoneId] = useState<string>("");
  const [records, setRecords] = useState<CfDns[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [filter, setFilter] = useState("");
  const [editing, setEditing] = useState<Partial<CfDns> | null>(null);
  const [workers, setWorkers] = useState<{ id: string; modified_on?: string }[] | null>(null);
  const [pages, setPages] = useState<{ name: string; subdomain?: string; domains?: string[] }[] | null>(null);
  const [error, setError] = useState("");

  const loadZones = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const z = await api.cfZones(item.id);
      setZones(z);
      setZoneId((cur) => (cur && z.some((x) => x.id === cur) ? cur : (z[0]?.id ?? "")));
    } catch (e) {
      setError(typeof e === "object" && e && "message" in e ? String((e as { message: string }).message) : String(e));
      setZones([]);
    } finally {
      setLoading(false);
    }
    api.cfWorkers(item.id).then(setWorkers).catch(() => setWorkers(null));
    api.cfPages(item.id).then(setPages).catch(() => setPages(null));
  }, [item.id]);

  const loadDns = useCallback(async () => {
    if (!zoneId) return;
    setRecords(null);
    try {
      setRecords(await api.cfDns(item.id, zoneId));
    } catch (e) {
      fail(e);
      setRecords([]);
    }
  }, [item.id, zoneId, fail]);

  useEffect(() => {
    loadZones();
  }, [loadZones]);
  useEffect(() => {
    loadDns();
  }, [loadDns]);

  const zone = zones?.find((z) => z.id === zoneId);
  const shown = useMemo(() => {
    const q = filter.toLowerCase();
    return (records ?? []).filter((r) => !q || r.name.toLowerCase().includes(q) || r.content.toLowerCase().includes(q) || r.type.toLowerCase() === q);
  }, [records, filter]);

  const saveRecord = async (r: Partial<CfDns>) => {
    try {
      await api.cfSaveDns(item.id, zoneId, r);
      toast("Đã lưu DNS record");
      setEditing(null);
      loadDns();
    } catch (e) {
      fail(e);
    }
  };
  const del = async (r: CfDns) => {
    if (!(await confirmDialog(`Xóa record ${r.type} ${r.name} → ${r.content}?`))) return;
    try {
      await api.cfDeleteDns(item.id, zoneId, r.id);
      toast("Đã xóa record");
      loadDns();
    } catch (e) {
      fail(e);
    }
  };
  const purge = async () => {
    if (!zone || !(await confirmDialog(`Purge toàn bộ cache của ${zone.name}?`, false))) return;
    try {
      await api.cfPurge(item.id, zoneId);
      toast("Đã purge cache");
    } catch (e) {
      fail(e);
    }
  };

  return (
    <div className="mb-8">
      <div className="mb-3 flex items-center gap-2">
        <Cloud size={16} className="text-orange-400" />
        <span className="font-medium">{item.title}</span>
        <span className="text-[12px] text-faint">{zones ? `${zones.length} zone` : ""}</span>
        <div className="ml-auto flex gap-1.5">
          <Button size="sm" variant="ghost" onClick={loadZones} disabled={loading}>
            <RefreshCw size={13} className={loading ? "animate-spin" : ""} /> Tải lại
          </Button>
          <Button size="sm" onClick={() => api.openUrl("https://dash.cloudflare.com").catch(fail)}>
            <ExternalLink size={13} /> Dashboard
          </Button>
        </div>
      </div>
      {error && <div className="mb-3 rounded-lg bg-red-500/10 px-3 py-2 text-[12.5px] text-red-300">{error}</div>}

      {zones && zones.length > 0 && (
        <div className="grid grid-cols-[220px_1fr] gap-4">
          <div className="space-y-1">
            {zones.map((z) => (
              <button
                key={z.id}
                onClick={() => setZoneId(z.id)}
                className={`flex w-full items-center gap-2 rounded-lg px-2.5 py-2 text-left text-[13px] ${
                  z.id === zoneId ? "bg-panel-2 text-fg" : "text-muted hover:bg-panel-2/60"
                }`}
              >
                <span className={`h-1.5 w-1.5 rounded-full ${z.status === "active" ? "bg-emerald-400" : "bg-amber-400"}`} />
                <span className="truncate">{z.name}</span>
                <span className="ml-auto text-[10.5px] text-faint">{z.plan?.name?.replace(" Website", "")}</span>
              </button>
            ))}
          </div>
          <div className="min-w-0 rounded-xl border border-line bg-panel">
            <div className="flex items-center gap-2 border-b border-line p-2.5">
              <input
                className="field-input h-8 max-w-60"
                placeholder="Lọc record…"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
              />
              <span className="text-[11.5px] text-faint">{zone?.name_servers?.join(" · ")}</span>
              <div className="ml-auto flex gap-1.5">
                <Button size="sm" variant="ghost" onClick={purge}>
                  <Zap size={13} /> Purge cache
                </Button>
                <Button size="sm" variant="primary" onClick={() => setEditing({})}>
                  <Plus size={13} /> Record
                </Button>
              </div>
            </div>
            {records === null ? (
              <div className="flex justify-center py-10 text-faint">
                <Loader2 size={18} className="animate-spin" />
              </div>
            ) : (
              <table className="w-full table-fixed text-[12.5px]">
                <thead>
                  <tr className="text-left text-[11px] uppercase tracking-wider text-faint">
                    <th className="w-16 px-3 py-2 font-medium">Loại</th>
                    <th className="w-[34%] px-2 py-2 font-medium">Tên</th>
                    <th className="px-2 py-2 font-medium">Nội dung</th>
                    <th className="w-16 px-2 py-2 font-medium">Proxy</th>
                    <th className="w-16" />
                  </tr>
                </thead>
                <tbody>
                  {shown.map((r) => (
                    <tr key={r.id} className="group border-t border-line/70 hover:bg-panel-2/50">
                      <td className="px-3 py-1.5 font-mono text-[11.5px] text-muted">{r.type}</td>
                      <td className="selectable truncate px-2 py-1.5" title={r.name}>
                        {r.name}
                      </td>
                      <td className="selectable truncate px-2 py-1.5 font-mono text-[11.5px] text-muted" title={r.content}>
                        {r.content}
                      </td>
                      <td className="px-2 py-1.5">
                        {r.proxied ? <Cloud size={14} className="fill-orange-400 text-orange-400" /> : <span className="text-faint">—</span>}
                      </td>
                      <td className="px-1">
                        <span className="flex opacity-0 group-hover:opacity-100">
                          <IconButton title="Sửa" className="h-6 w-6" onClick={() => setEditing(r)}>
                            <Pencil size={12} />
                          </IconButton>
                          <IconButton title="Xóa" className="h-6 w-6 hover:text-red-300" onClick={() => del(r)}>
                            <Trash2 size={12} />
                          </IconButton>
                        </span>
                      </td>
                    </tr>
                  ))}
                  {shown.length === 0 && (
                    <tr>
                      <td colSpan={5} className="py-8 text-center text-faint">
                        Không có record
                      </td>
                    </tr>
                  )}
                </tbody>
              </table>
            )}
          </div>
        </div>
      )}
      {zones && zones.length === 0 && !error && <Empty icon={<Cloud size={24} />} title="Không có zone nào" />}

      {(workers?.length || pages?.length) ? (
        <div className="mt-4 grid grid-cols-2 gap-4">
          <div className="rounded-xl border border-line bg-panel p-3">
            <div className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Workers ({workers?.length ?? 0})</div>
            {(workers ?? []).map((w) => (
              <div key={w.id} className="flex justify-between py-1 text-[12.5px]">
                <span className="truncate">{w.id}</span>
                <span className="text-faint">{w.modified_on ? new Date(w.modified_on).toLocaleDateString("vi-VN") : ""}</span>
              </div>
            ))}
          </div>
          <div className="rounded-xl border border-line bg-panel p-3">
            <div className="mb-2 text-[12px] font-semibold uppercase tracking-wider text-faint">Pages ({pages?.length ?? 0})</div>
            {(pages ?? []).map((p) => (
              <div key={p.name} className="flex justify-between gap-2 py-1 text-[12.5px]">
                <span className="truncate">{p.name}</span>
                <span className="truncate text-faint">{p.domains?.[0] ?? p.subdomain}</span>
              </div>
            ))}
          </div>
        </div>
      ) : null}

      {editing && zone && <DnsEditor initial={editing} zone={zone} onClose={() => setEditing(null)} onSave={saveRecord} />}
    </div>
  );
}

export function CloudflarePanel({ items }: { items: Item[] }) {
  return (
    <div>
      {items.map((i) => (
        <AccountView key={i.id} item={i} />
      ))}
    </div>
  );
}
