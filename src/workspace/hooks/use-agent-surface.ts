"use client";

import { Channel, invoke, isTauri } from "@tauri-apps/api/core";
import { useLayoutEffect, useRef } from "react";
import type { StudioAction } from "../lib/studio-actions";

type Call = { id: string; name: string; args: Record<string, unknown>; expires: number };

// This channel is created only by the main desktop webview. Browser previews
// never open a socket, accept page messages or receive workspace credentials.
export function useAgentSurface(view: "workspace" | "simulator", dispatch: StudioAction) {
  const handler = useRef(dispatch);
  useLayoutEffect(() => { handler.current = dispatch; });
  useLayoutEffect(() => {
    if (!isTauri()) return;
    let mounted = true;
    const generation = crypto.randomUUID();
    const channel = new Channel<Call>();
    channel.onmessage = async ({ id, name, args, expires }) => {
      if (!mounted || Date.now() >= expires) return;
      let value: unknown;
      let failure: string | undefined;
      try {
        value = await handler.current(name, args);
      } catch (error) {
        failure = error instanceof Error ? error.message : "Studio request failed.";
      }
      if (mounted) {
        await invoke("agent_surface_reply", { generation, requestId: id, value, failure })
          .catch(() => {}); // Expired request or navigation. Never replay a command.
      }
    };
    const registered = invoke("agent_surface_register", { generation, view, channel })
      .catch(() => { if (mounted) console.warn("Studio agent tools could not attach to this view."); });
    return () => {
      mounted = false;
      void registered.then(() => invoke("agent_surface_close", { generation })).catch(() => {});
    };
  }, [view]);
}
