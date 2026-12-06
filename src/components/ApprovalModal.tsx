import { Bot, KeyRound, PencilLine, ShieldAlert, Trash2 } from "lucide-react";
import { useState } from "react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { Button } from "./ui";

const ACTION_LABEL: Record<string, string> = {
  run_ssh_key: "Chạy lệnh local với SSH key",
  ssh_exec: "Chạy lệnh trên server (SSH)",
  run: "Chạy lệnh local trong repo",
  wrangler: "Chạy wrangler (Cloudflare)",
  get_secret: "Đọc giá trị bí mật",
  create_item: "Thêm tài nguyên",
  update_item: "Sửa tài nguyên",
  delete_item: "Xóa tài nguyên",
  create_project: "Tạo dự án mới",
  update_project: "Sửa thông tin dự án",
};

const WRITE_ACTIONS = new Set(["create_item", "update_item", "delete_item", "create_project", "update_project"]);

function strictNote(action: string): string {
  if (action === "get_secret")
    return "Giá trị bí mật sẽ được gửi nguyên văn cho agent (và có thể vào log/lịch sử chat của agent).";
  if (action === "delete_item") return "Xóa vĩnh viễn — không hoàn tác được (trừ khi có backup / bản đồng bộ cũ).";
  if (action === "create_project") return "Dự án mới bắt đầu với quyền agent “Hỏi trước”.";
  if (action === "update_project") return "Thay đổi hướng dẫn cho agent ảnh hưởng mọi phiên agent sau này — đọc kỹ nội dung.";
  return "Thao tác này ghi đè hoặc xóa một giá trị bí mật đang lưu.";
}

export function ApprovalModal() {
  const approvals = useStore((s) => s.approvals);
  const setApprovals = useStore((s) => s.setApprovals);
  const fail = useStore((s) => s.fail);
  const [grant, setGrant] = useState(0);
  const req = approvals[0];
  if (!req) return null;

  const resolve = async (approved: boolean) => {
    try {
      await api.resolveApproval(req.id, approved, approved ? grant : 0);
    } catch (e) {
      fail(e);
    }
    setApprovals(approvals.filter((a) => a.id !== req.id));
    setGrant(0);
  };

  return (
    <div className="fixed inset-0 z-[55] flex items-center justify-center bg-black/65 backdrop-blur-[2px]">
      <div className="animate-pop w-[560px] overflow-hidden rounded-xl border border-amber-500/40 bg-panel shadow-2xl shadow-black/70">
        <div className="flex items-center gap-3 border-b border-line bg-amber-500/[0.06] px-5 py-3.5">
          <div className="flex h-9 w-9 items-center justify-center rounded-lg bg-amber-500/15 text-amber-300">
            {req.action === "delete_item" ? (
              <Trash2 size={18} />
            ) : req.secret && req.action === "get_secret" ? (
              <KeyRound size={18} />
            ) : WRITE_ACTIONS.has(req.action) ? (
              <PencilLine size={18} />
            ) : (
              <Bot size={18} />
            )}
          </div>
          <div className="min-w-0">
            <div className="font-semibold">AI agent xin phép</div>
            <div className="text-[12px] text-muted">
              {ACTION_LABEL[req.action] ?? req.action} · dự án <b className="text-fg">{req.projectName}</b>
            </div>
          </div>
          {approvals.length > 1 && (
            <span className="ml-auto rounded-full bg-panel-2 px-2 py-0.5 text-[11px] text-muted">+{approvals.length - 1} yêu cầu</span>
          )}
        </div>
        <div className="p-5">
          <pre className="selectable max-h-[240px] overflow-auto whitespace-pre-wrap break-all rounded-lg border border-line bg-bg p-3 font-mono text-[12.5px] text-fg">
            {req.detail}
          </pre>
          {req.secret ? (
            <p className="mt-3 flex items-start gap-2 text-[12px] text-amber-200/90">
              <ShieldAlert size={14} className="mt-0.5 shrink-0" />
              {strictNote(req.action)}
            </p>
          ) : (
            <label className="mt-3 flex items-center gap-2 text-[12.5px] text-muted">
              Tự động cho phép thêm {WRITE_ACTIONS.has(req.action) ? "thao tác" : "lệnh"} của dự án này trong
              <select className="field-input h-7 w-auto py-0" value={grant} onChange={(e) => setGrant(Number(e.target.value))}>
                <option value={0}>— chỉ lần này —</option>
                <option value={10}>10 phút</option>
                <option value={30}>30 phút</option>
                <option value={120}>2 giờ</option>
              </select>
            </label>
          )}
        </div>
        <div className="flex justify-end gap-2 border-t border-line px-5 py-3">
          <Button variant="danger" onClick={() => resolve(false)}>
            Từ chối
          </Button>
          <Button variant="primary" onClick={() => resolve(true)}>
            Cho phép
          </Button>
        </div>
      </div>
    </div>
  );
}
