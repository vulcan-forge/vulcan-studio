import { invoke } from "@tauri-apps/api/core";
import { useCallback, useLayoutEffect, useRef, useState } from "react";

// Convert the webview's recording to Whisper's 16 kHz mono PCM input locally.
async function pcm16(recording: Blob) {
  const context = new OfflineAudioContext(1, 1, 16000);
  const audio = await context.decodeAudioData(await recording.arrayBuffer());
  const samples = audio.getChannelData(0);
  const bytes = new Uint8Array(Math.min(samples.length, 320000) * 2);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < bytes.length / 2; i++) {
    view.setInt16(2 * i, Math.round(Math.max(-1, Math.min(1, samples[i] ?? 0)) * 32767), true);
  }
  let binary = "";
  for (let i = 0; i < bytes.length; i += 8192) {
    binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  }
  return btoa(binary);
}

type Capture = { finish?: () => void };
export function useComputerMic(scope: string, draft: string, setDraft: (value: string) => void) {
  const active = useRef<Capture | null>(null);
  const [source, setSource] = useState<MediaStream>();
  const [phase, setPhase] = useState("");
  const [error, setError] = useState("");
  const [setup, setSetup] = useState(false);
  const cancel = useCallback(() => {
    const capture = active.current;
    active.current = null;
    capture?.finish?.();
    setSource(undefined);
    setPhase("");
    setError("");
    setSetup(false);
  }, []);

  useLayoutEffect(() => {
    const escape = (e: KeyboardEvent) => {
      if (e.key === "Escape" && active.current) {
        e.preventDefault();
        cancel();
      }
    };
    window.addEventListener("blur", cancel);
    window.addEventListener("keydown", escape, true);
    window.addEventListener("pagehide", cancel);
    return () => {
      window.removeEventListener("blur", cancel);
      window.removeEventListener("keydown", escape, true);
      window.removeEventListener("pagehide", cancel);
      cancel();
    };
  }, [scope, cancel]);

  async function start() {
    if (active.current) return;
    const capture: Capture = {};
    active.current = capture;
    const live = () => active.current === capture;
    setError("");
    setSetup(false);
    setPhase("Connecting…");
    let stream: MediaStream | undefined;
    let timer: number | undefined;
    const stopTracks = () => stream?.getTracks().forEach(track => track.stop());
    try {
      const status = await invoke<{ installed: boolean }>("whisper_package", { action: "status" });
      if (!live()) return;
      if (!status.installed) { setSetup(true); return; }
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } });
      if (!live()) return;
      setSource(stream);
      const recorder = new MediaRecorder(stream);
      const recording = await new Promise<Blob>((resolve, reject) => {
        const parts: Blob[] = [];
        recorder.ondataavailable = event => parts.push(event.data);
        recorder.onerror = () => reject(Error("Could not record from the computer microphone."));
        recorder.onstop = () => resolve(new Blob(parts, { type: recorder.mimeType }));
        recorder.start();
        capture.finish = () => {
          if (recorder.state === "recording") recorder.stop();
          stopTracks();
        };
        timer = window.setTimeout(capture.finish, 20000);
        setPhase("Listening");
      });
      stopTracks();
      if (!live()) return;
      setPhase("Transcribing locally…");
      const pcm = await pcm16(recording);
      if (!live()) return;
      const { text } = await invoke<{ text: string }>("voice_input", {
        action: "computer_dictation", body: { id: crypto.randomUUID(), confirmed: true, pcm },
      });
      if (live()) setDraft([draft.trimEnd(), text.trim()].filter(Boolean).join(" ").slice(0, 4000));
    } catch (e) {
      if (live()) setError(e instanceof Error ? e.message : String(e));
    } finally {
      window.clearTimeout(timer);
      stopTracks();
      if (live()) { active.current = null; setSource(undefined); setPhase(""); }
    }
  }
  return { start, cancel, phase, source, error, setup, finish: () => active.current?.finish?.() };
}
