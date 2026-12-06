import { Eye, EyeOff, Lock, Plus, Trash2, Unlock } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { api, type Field, type Item } from "../lib/api";
import { KINDS, fieldPlaceholder, kindDef, lockSecretFields, mustBeSecret, templateFields } from "../lib/kinds";
import { useStore } from "../store";
import { Button, IconButton, Label, Modal, Toggle } from "./ui";

function emptyItem(projectId: string, kind: string): Item {
  return {
    id: "",
    projectId,
    linkedProjectIds: [],
    kind,
    title: "",
    section: kindDef(kind).defaultSection,
    tags: [],
    fields: templateFields(kind),
    notes: "",
    agentHidden: false,
    favorite: false,
    createdAt: 0,
    updatedAt: 0,
  };
}

/** Add template fields the stored item doesn't have yet (so the form stays discoverable). */
function withTemplate(item: Item): Item {
  const have = new Set(item.fields.map((f) => f.key.toLowerCase()));
  const extra = templateFields(item.kind).filter((f) => !have.has(f.key.toLowerCase()));
  if (item.kind === "env") return lockSecretFields(item.fields.length ? item : { ...item, fields: templateFields("env") });
  return lockSecretFields({ ...item, fields: [...item.fields, ...extra] });
}

function FieldInput({
  field,
  kind,
  onChange,
}: {
  field: Field;
  kind: string;
  onChange: (v: string) => void;
}) {
  const [show, setShow] = useState(false);
  const ph = fieldPlaceholder(kind, field.key);
  if (field.type === "multiline")
    return (
      <textarea
        className="field-input min-h-[84px] resize-y font-mono text-[12px]"
        value={field.value}
        placeholder={ph}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        style={field.secret && !show && field.value ? ({ WebkitTextSecurity: "disc" } as React.CSSProperties) : undefined}
      />
    );
  if (field.type === "date")
    return <input type="date" className="field-input" value={field.value} onChange={(e) => onChange(e.target.value)} />;
  const masked = field.secret && !show;
  return (
    <div className="relative">
      <input
        className={`field-input ${field.secret ? "pr-9 font-mono text-[12.5px]" : ""}`}
        type={masked ? "password" : "text"}
        value={field.value}
        placeholder={ph}
        spellCheck={false}
        autoComplete="off"
        onChange={(e) => onChange(e.target.value)}
      />
      {field.secret && (
        <button
          type="button"
          onClick={() => setShow((s) => !s)}
          className="absolute right-2 top-1/2 -translate-y-1/2 text-faint hover:text-fg"
          title={show ? "Ẩn" : "Hiện"}
        >
          {show ? <EyeOff size={14} /> : <Eye size={14} />}
        </button>
      )}
    </div>
  );
}

export function ItemEditor() {
  const editing = useStore((s) => s.editingItem)!;
  const close = useStore((s) => s.closeItemEditor);
  const upsertItem = useStore((s) => s.upsertItem);
  const settings = useStore((s) => s.settings);
  const projects = useStore((s) => s.projects);
  const toast = useStore((s) => s.toast);
  const fail = useStore((s) => s.fail);
  const isNew = !editing.item;
  const [item, setItem] = useState<Item | null>(() => {
    if (!isNew) return null;
    const it = emptyItem(editing.projectId, editing.kind ?? "account");
    return editing.section ? { ...it, section: editing.section } : it;
  });
  const [tags, setTags] = useState("");
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!editing.item) return;
    api
      .getItem(editing.item.id)
      .then((full) => {
        setItem(withTemplate(full));
        setTags(full.tags.join(", "));
      })
      .catch((e) => {
        fail(e);
        close();
      });
  }, [editing.item, fail, close]);

  const sections = useMemo(() => settings?.sections ?? [], [settings]);

  if (!item) return null;
  const def = kindDef(item.kind);
  const set = (patch: Partial<Item>) => setItem({ ...item, ...patch });
  const setField = (idx: number, patch: Partial<Field>) =>
    set({
      fields: item.fields.map((f, i) => {
        if (i !== idx) return f;
        const updated = { ...f, ...patch };
        if (mustBeSecret(item.kind, updated.key)) {
          updated.secret = true;
          if (!updated.type || updated.type === "text") updated.type = "password";
        }
        return updated;
      }),
    });
  const templateKeys = new Set(def.fields.map((f) => f.key));

  const changeKind = (kind: string) => {
    const keep = item.fields.filter((f) => f.value);
    const tpl = templateFields(kind).filter((t) => !keep.some((k) => k.key === t.key));
    setItem(lockSecretFields({ ...item, kind, section: kindDef(kind).defaultSection, fields: [...keep, ...tpl] }));
  };

  const save = async () => {
    if (!item.title.trim()) {
      toast("Cần nhập tiêu đề", "err");
      return;
    }
    setBusy(true);
    try {
      const payload: Item = {
        ...item,
        title: item.title.trim(),
        tags: tags
          .split(",")
          .map((t) => t.trim().replace(/^#/, ""))
          .filter(Boolean),
        fields: item.fields
          .filter((f) => f.key.trim() && f.value.trim() !== "")
          .map(({ hasValue: _h, ...f }) => ({ ...f, key: f.key.trim(), value: f.type === "multiline" ? f.value : f.value.trim() })),
      };
      const saved = await api.saveItem(lockSecretFields(payload));
      upsertItem(saved);
      toast(isNew ? "Đã thêm" : "Đã lưu");
      close();
    } catch (e) {
      fail(e);
    } finally {
      setBusy(false);
    }
  };

  const otherProjects = projects.filter((p) => p.id !== item.projectId);

  return (
    <Modal
      title={isNew ? "Thêm tài nguyên" : `Sửa: ${item.title}`}
      onClose={close}
      width="max-w-2xl"
      footer={
        <>
          <Button variant="ghost" onClick={close}>
            Hủy
          </Button>
          <Button variant="primary" onClick={save} disabled={busy}>
            {isNew ? "Thêm" : "Lưu"}
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          save();
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) save();
        }}
      >
        {isNew && (
          <div className="mb-4 grid grid-cols-4 gap-1.5">
            {KINDS.map((k) => {
              const I = k.icon;
              return (
                <button
                  type="button"
                  key={k.kind}
                  onClick={() => changeKind(k.kind)}
                  className={`flex items-center gap-2 rounded-lg border px-2.5 py-2 text-left text-[12px] transition-colors ${
                    item.kind === k.kind ? "border-accent bg-accent/10 text-fg" : "border-line text-muted hover:border-line-2 hover:text-fg"
                  }`}
                >
                  <I size={14} className={k.color} />
                  <span className="truncate">{k.label}</span>
                </button>
              );
            })}
          </div>
        )}
        {def.hint && <p className="mb-3 rounded-lg bg-panel-2 px-3 py-2 text-[12px] text-muted">{def.hint}</p>}

        <div className="mb-3 grid grid-cols-[1fr_180px] gap-3">
          <div>
            <Label>Tiêu đề</Label>
            <input
              autoFocus
              className="field-input"
              value={item.title}
              placeholder={item.kind === "ssh" ? "VPS production" : "Tên hiển thị"}
              onChange={(e) => set({ title: e.target.value })}
            />
          </div>
          <div>
            <Label>Nhóm (layer)</Label>
            <input
              className="field-input"
              list="devhub-sections"
              value={item.section}
              onChange={(e) => set({ section: e.target.value })}
            />
            <datalist id="devhub-sections">
              {sections.map((s) => (
                <option key={s} value={s} />
              ))}
            </datalist>
          </div>
        </div>

        <div className="space-y-2.5">
          {item.fields.map((f, idx) => {
            const isTpl = templateKeys.has(f.key) && item.kind !== "env";
            const alwaysSecret = mustBeSecret(item.kind, f.key);
            return (
              <div key={idx} className="grid grid-cols-[150px_1fr_auto] items-start gap-2">
                {isTpl ? (
                  <div className="pt-[7px] text-[12.5px] text-muted">{f.label || f.key}</div>
                ) : (
                  <input
                    className="field-input font-mono text-[12px]"
                    value={f.key}
                    placeholder={item.kind === "env" ? "VAR_NAME" : "tên_field"}
                    onChange={(e) => {
                      const key = item.kind === "env" ? e.target.value.toUpperCase().replace(/[^A-Z0-9_]/g, "_") : e.target.value;
                      setField(idx, { key });
                    }}
                  />
                )}
                <FieldInput field={f} kind={item.kind} onChange={(v) => setField(idx, { value: v })} />
                <div className="flex pt-0.5">
                  <IconButton
                    title={alwaysSecret ? "Tên này luôn được lưu bí mật" : f.secret ? "Đang là bí mật (mã hóa, ẩn với agent) — bấm để bỏ" : "Đánh dấu bí mật"}
                    disabled={alwaysSecret}
                    onClick={() => setField(idx, { secret: !f.secret, type: !f.secret && f.type === "text" ? "password" : f.type })}
                    className={f.secret ? "text-amber-300!" : ""}
                  >
                    {f.secret ? <Lock size={14} /> : <Unlock size={14} />}
                  </IconButton>
                  <IconButton title="Xóa field" onClick={() => set({ fields: item.fields.filter((_, i) => i !== idx) })}>
                    <Trash2 size={14} />
                  </IconButton>
                </div>
              </div>
            );
          })}
        </div>
        <div className="mt-2 flex gap-1.5">
          <Button
            type="button"
            size="sm"
            variant="ghost"
            onClick={() =>
              set({ fields: [...item.fields, { key: "", label: "", value: "", secret: item.kind === "env", type: "text" }] })
            }
          >
            <Plus size={13} /> {item.kind === "env" ? "Thêm biến" : "Thêm field"}
          </Button>
          {item.kind !== "env" && (
            <Button
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => set({ fields: [...item.fields, { key: "", label: "", value: "", secret: true, type: "password" }] })}
            >
              <Lock size={13} /> Thêm field bí mật
            </Button>
          )}
        </div>

        <div className="mt-4">
          <Label>Ghi chú</Label>
          <textarea
            className="field-input min-h-[70px] resize-y"
            value={item.notes}
            onChange={(e) => set({ notes: e.target.value })}
            placeholder="Thông tin thêm, quy trình deploy, liên hệ hỗ trợ…"
          />
        </div>

        <div className="mt-3 grid grid-cols-2 gap-3">
          <div>
            <Label>Tags (phân cách bằng dấu phẩy)</Label>
            <input className="field-input" value={tags} onChange={(e) => setTags(e.target.value)} placeholder="prod, khách hàng A" />
          </div>
          <div className="flex flex-col justify-end gap-2 pb-1">
            <Toggle checked={item.favorite} onChange={(v) => set({ favorite: v })} label="Ghim lên đầu" />
            <Toggle
              checked={item.agentHidden}
              onChange={(v) => set({ agentHidden: v })}
              label={<span>Ẩn với AI agent</span>}
            />
          </div>
        </div>

        {otherProjects.length > 0 && (
          <div className="mt-4">
            <Label hint="dùng chung 1 tài khoản/server cho nhiều dự án">Chia sẻ sang dự án khác</Label>
            <div className="flex flex-wrap gap-1.5">
              {otherProjects.map((p) => {
                const on = item.linkedProjectIds.includes(p.id);
                return (
                  <button
                    type="button"
                    key={p.id}
                    onClick={() =>
                      set({
                        linkedProjectIds: on ? item.linkedProjectIds.filter((x) => x !== p.id) : [...item.linkedProjectIds, p.id],
                      })
                    }
                    className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[12px] ${
                      on ? "border-accent bg-accent/10 text-fg" : "border-line text-muted hover:text-fg"
                    }`}
                  >
                    <span className="h-2 w-2 rounded-sm" style={{ background: p.color || "#6366f1" }} />
                    {p.name}
                  </button>
                );
              })}
            </div>
          </div>
        )}
        <button type="submit" className="hidden" />
      </form>
    </Modal>
  );
}
