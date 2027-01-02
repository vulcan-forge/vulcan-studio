import { Zap } from "lucide-react";
import type { AISelection, ModelInfo } from "@/workspace/lib/ai";

export function modelName(name: string) {
  return name.replace(/^gpt-(\d+(?:\.\d+)?)-astra\b/i, "GPT-$1 Astra");
}

export function effortName(level?: string) {
  if (!level) return "";
  return level === "xhigh" ? "Extra high" : level.charAt(0).toUpperCase() + level.slice(1);
}

export function modelChoice(model: ModelInfo, current?: AISelection | null): AISelection {
  const same = current?.provider === "codex" && current.model === model.id;
  const effort = same && current.effort && model.efforts?.includes(current.effort)
    ? current.effort : model.defaultEffort || undefined;
  return { provider: "codex", model: model.id, effort, fast: !!(model.supportsFast && same && current.fast) };
}

export function ModelControls({ model, value, change, apply, disabled }: {
  model: ModelInfo;
  value: AISelection;
  change: (settings: AISelection) => void;
  apply: () => void;
  disabled: boolean;
}) {
  const levels = model.efforts ?? [];
  const index = Math.max(0, levels.indexOf(value.effort ?? model.defaultEffort ?? ""));
  const current = levels[index];
  const position = 100 * index / Math.max(1, levels.length - 1);
  return (
    <div className="codex-controls">
      <div className="codex-settings-title">
        <strong>{modelName(model.name)}</strong>
        <button type="button" disabled={disabled} onClick={apply}>Apply</button>
      </div>
      {current && (
        <div className="effort-control">
          <label>
            <span>Reasoning effort</span>
            <strong>{effortName(current)}{current === model.defaultEffort && <small> · Default</small>}</strong>
            <input type="range" aria-label="Reasoning effort" aria-valuetext={effortName(current)}
              min={0} max={levels.length-1} step={1} value={index} disabled={disabled || levels.length===1}
              style={{background: "linear-gradient(to right,#ff9750 "+position+"%,#344252 "+position+"%)"}}
              onChange={e=>change({...value, effort:levels[e.currentTarget.valueAsNumber]})}/>
          </label>
          {levels.length>1 && <div className="effort-scale" aria-hidden="true">
            <span>{effortName(levels[0])}</span>
            <span>{effortName(levels.at(-1))}</span>
          </div>}
        </div>
      )}
      {model.supportsFast && (
        <div className="codex-fast">
          <div><span><Zap size={15} aria-hidden /> Fast mode</span>
            <small>Faster responses use more of your plan.</small>
          </div>
          <button type="button" role="switch" aria-label="Fast mode" aria-checked={!!value.fast}
            disabled={disabled} onClick={() => change({ ...value, fast: !value.fast })}>
            {value.fast ? "On" : "Off"}
          </button>
        </div>
      )}
    </div>
  );
}
