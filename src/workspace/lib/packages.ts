export type DesktopPackage = {
  id: string; name: string; description: string; platforms: string[]; driver: string | null;
  integration?: string; status: "available" | "installed" | "planned" | "connected" | "offline"; error?: string; missing?: string[];
  managed?: {installed:boolean;running:boolean;supported:boolean;version:string;download:boolean;bytes:number};
  connection?: {port: number; connected: boolean; summary?: {tracking: string}};
};
export function formatBytes(bytes: number) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const index = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  return `${(bytes / 1024 ** index).toFixed(index > 1 ? 1 : 0)} ${units[index]}`;
}
