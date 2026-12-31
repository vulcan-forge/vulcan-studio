import { useEffect, useState } from "react";
import { KeyRound, Check, LoaderCircle } from "lucide-react";
import { invoke } from "@tauri-apps/api/core";

type Reply = {user?:string; saved?:boolean; verify?:string; error?:string};
export function SshSettings({robot,ip,open=false,onDone}:{robot:string;ip?:string;open?:boolean;onDone?:()=>void}) {
  const [user,setUser]=useState("sourccey");
  const [password,setPassword]=useState("");
  const [saved,setSaved]=useState(false);
  const [pending,setPending]=useState(true);
  const [error,setError]=useState("");
  const [verify,setVerify]=useState("");
  const [checked,setChecked]=useState(false);
  const request=async(op:string)=>{
    setPending(true);setError("");
    try {
      const result=await invoke<{ok:boolean;data:Reply}>("workspace_request",{area:"robots",action:"ssh",
        body:{robot,ip,op,...(op==="save"?{user,password,pin:verify}:{})}});
      if(!result.ok) {setError(result.data.error||"SSH unavailable.");return;}
      if(result.data.verify){setVerify(result.data.verify);return;}
      setVerify("");setPassword("");setSaved(!!result.data.saved);setUser(result.data.user||"sourccey");
      setChecked(op==="save");
    } catch {setError("Update or reopen Desktop.");}
    finally {setPending(false);}
  };
  useEffect(()=>{void request("info")},[robot,ip]);
  return <details className="studio-ssh" open={open || undefined} onToggle={e=>{if(!e.currentTarget.open){setPassword("");setVerify("");}}}>
    <summary><KeyRound size={16}/>Robot SSH<span>{saved?"Saved":ip}</span></summary>
    <form onSubmit={e=>{e.preventDefault();if(!pending && !verify)void request("save")}}>
      <label>Username<input autoComplete="off" disabled={pending} value={user} onChange={e=>{setUser(e.target.value);setVerify("");setChecked(false)}} required/></label>
      <label>Password<input autoComplete="new-password" type="password" placeholder={saved?"••••••••":"Robot password"} value={password} disabled={pending} onChange={e=>{setPassword(e.target.value);setVerify("");setChecked(false)}} required/></label>
      {verify && <p>Verify the robot’s SSH fingerprint before trusting it.<br/>{verify}</p>}
      {error && <p role="alert">{error}</p>}
      <div>
        {verify ? <button type="button" disabled={pending} onClick={()=>void request("save")}>Trust &amp; save</button> :
        <button type="submit" disabled={pending||!password||!user}>{pending?<LoaderCircle size={14} className="animate-spin"/>:checked?<Check size={14}/>:null}{pending?"Checking…":checked?"Verified":"Test & save"}</button>}
        {saved && <button type="button" disabled={pending} onClick={()=>void request("forget")}>Forget</button>}
        {onDone && <button type="button" disabled={pending} onClick={onDone}>Done</button>}
      </div>
    </form>
  </details>
}
