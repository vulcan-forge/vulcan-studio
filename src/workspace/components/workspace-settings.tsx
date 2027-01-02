"use client";
import { useEffect, useRef, useState, type ReactNode } from "react";
import {
  Box,
  Wrench,
  ChevronRight,
  Download,
} from "lucide-react";
import { BackButton } from "./back-button";
export function WorkspaceSettings({
  open,
  tools,
  onClose,
  onPackages,
  onUpdates,
}: {
  open: boolean;
  tools: ReactNode;
  onClose: () => void;
  onPackages: () => void;
  onUpdates: () => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    if (open) dialog.current?.showModal();
    else dialog.current?.close();
  }, [open]);
  return (
    <dialog
      className="ai-dialog workspace-settings"
      aria-labelledby="workspace-settings-title"
      ref={dialog}
      onClose={() => setExpanded(false)}
      onCancel={onClose}
    >
      <div className="ai-dialog-heading panel-heading">
        <BackButton label="Close settings" onClick={onClose} />
        <div>
          <h2 id="workspace-settings-title">Settings</h2>
        </div>
      </div>
      <div className="workspace-settings-body">
        <button className="settings-row" aria-expanded={expanded} onClick={() => setExpanded(v => !v)}>
          <Wrench size={18} />
          <span>Tools</span>
          <ChevronRight size={16} style={{transform: expanded ? "rotate(90deg)" : undefined}} />
        </button>
        {expanded && tools}
        <button className="settings-row" onClick={onPackages}>
          <Box size={18} />
          <span>Packages</span>
          <ChevronRight size={16} />
        </button>
        <button className="settings-row" onClick={onUpdates}>
          <Download size={18} />
          <span>Update</span>
          <ChevronRight size={16} />
        </button>
      </div>
    </dialog>
  );
}
