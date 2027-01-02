import { Paperclip, X } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";

type Attachment = { name: string; content: string };

export function useChatFile(scope: string) {
  const input = useRef<HTMLInputElement>(null);
  const revision = useRef(0);
  const [previousScope, setPreviousScope] = useState(scope);
  const [file, setFile] = useState<Attachment>();
  const [error, setError] = useState("");

  function clear() {
    revision.current++;
    setFile(undefined);
    setError("");
  }

  // Discard the previous chat's attachment before rendering a different target.
  if (previousScope !== scope) {
    setPreviousScope(scope);
    setFile(undefined);
    setError("");
  }
  useLayoutEffect(() => { revision.current++; }, [scope]);

  async function read(selected: File) {
    clear();
    const key = revision.current;
    try {
      if (selected.size > 16000) throw Error("Choose a file under 4,000 characters.");
      const content = new TextDecoder("utf-8", { fatal: true }).decode(await selected.arrayBuffer());
      if (!content.trim() || content.includes("\0")) throw Error("Choose a nonempty text file.");
      if (content.length > 4000) throw Error("Choose a file under 4,000 characters.");
      if (key === revision.current) setFile({ name: selected.name, content });
    } catch (e) {
      if (key === revision.current) setError(e instanceof TypeError ? "Choose a UTF-8 text file." : String(e instanceof Error ? e.message : e));
    }
  }

  return {
    file, clear, pick: () => input.current?.click(),
    preview: <>
      <input ref={input} type="file" hidden aria-label="Attach file"
        accept="text/*,.txt,.md,.csv,.json,.log,.yaml,.toml,.rs,.py,.js,.ts,.tsx,.cpp,.h"
        onChange={event => {
          const selected = event.target.files?.[0];
          event.target.value = "";
          if (selected) void read(selected);
        }} />
      {(file || error) && <div className="chat-file" role="status">
        <Paperclip size={14}/>
        <span>{error || file?.name}</span>
        {file && <small>Shared on send · Tools off this turn</small>}
        <button type="button" onClick={clear} aria-label="Remove attachment"><X size={15}/></button>
      </div>}
    </>
  };
}
