"use client";
import { invoke,isTauri } from "@tauri-apps/api/core";
import { Box,Check,ChevronDown } from "lucide-react";
import { useCallback,useEffect,useRef,useState,useSyncExternalStore } from "react";
import catalog from "../../../packages/catalog.json";
import type { DesktopPackage } from "../lib/packages";
import { BackButton } from "./back-button";
import { VoicePackage } from "./voice-input";
import { PackageSlam, type SlamFeed } from "./package-slam";
const subscribeToRuntime = () => () => {};
const serverRuntime = () => false;
export function Packages({ open, onClose, slam }: { open: boolean; onClose: () => void; slam:SlamFeed }) {
  const desktop = useSyncExternalStore(subscribeToRuntime, isTauri, serverRuntime);
  const dialog = useRef<HTMLDialogElement>(null);
  const [packages, setPackages] = useState<DesktopPackage[]>(catalog.packages.map(p => ({ ...p, status: p.driver || p.integration === "local-service" ? "available" : "planned" })));
  const [expanded, setExpanded] = useState<string | null>(null);
  const [error, setError] = useState("");
  const load = useCallback(async () => {
    if (!isTauri()) return;
    setError("");
    try { const result = await invoke<{ packages: DesktopPackage[] }>("list_packages"); setPackages(result.packages); }
    catch (e) { setError(String(e)); }
  }, []);
  useEffect(() => {
    if (!open) {dialog.current?.close(); return;}
    dialog.current?.showModal();
    const timer=window.setTimeout(()=>{if(slam.active||slam.error)setExpanded("slam");void load();},0);
    return ()=>window.clearTimeout(timer);
  }, [open, load, slam.active, slam.error]);
  return <dialog aria-labelledby="packages-title" className="ai-dialog packages-dialog" ref={dialog} onCancel={onClose}>
    <div className="ai-dialog-heading panel-heading"><BackButton label="Close packages" onClick={onClose} /><div><Box size={20} /><h2 id="packages-title">Packages</h2></div></div>
    <div className="packages-content">
      {!desktop && <p role="status">Manage packages in Vulcan Studio Desktop.</p>}
      {error && <p className="provider-error" role="alert">{error}</p>}
      {packages.map(p => <article className="package-entry" key={p.id}>
        <div className="package-card"><div><h3>{p.name}</h3><p>{p.description}</p>{p.error && <p role="alert">{p.error}</p>}</div>
          {p.id==="whisper-base"?null:p.status === "planned" ? <span className="package-status">Coming soon</span> : p.status === "connected" ? <span className="package-status"><Check size={14} />Connected</span> : p.integration === "local-service" ? <span className="package-status">{p.status === "offline" ? "Offline" : p.managed?.installed?"Installed":p.managed?.supported?"Optional":"Local service"}</span> : null}
        </div>
        {p.id==="whisper-base"?(open && <VoicePackage onChange={load}/>):p.status !== "planned" && <>
          <button className="package-manage" aria-expanded={expanded === p.id} onClick={() => setExpanded(expanded === p.id ? null : p.id)}>Manage {p.name}<ChevronDown size={15} /></button>
          {expanded === p.id && <div className="package-detail">
            {p.integration === "local-service" && <PackageSlam slam={slam} pkg={p} desktop={desktop} onChange={load} />}
          </div>}
        </>}
      </article>)}

    </div>
  </dialog>;
}
