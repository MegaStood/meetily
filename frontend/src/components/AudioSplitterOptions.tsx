import React, { useEffect, useState } from 'react';
import { Scissors } from 'lucide-react';
import { Input } from './ui/input';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from './ui/select';
import {
  SPLITTER_SPAN_MAX_SECS,
  SPLITTER_SPAN_MIN_SECS,
  SplitterChoice,
  SplitterMode,
  clampSpanSecs,
  effectiveSpanSecs,
} from '@/lib/audio-splitter';

interface AudioSplitterOptionsProps {
  value: SplitterChoice;
  onChange: (choice: SplitterChoice) => void;
  /** Provider of the selected model, to explain its piece length limit. */
  provider?: string | null;
  disabled?: boolean;
}

/**
 * Lets the person choose how the recording is cut into pieces for the
 * transcription engine. Shared by the import and re-transcribe dialogs.
 */
export function AudioSplitterOptions({ value, onChange, provider, disabled }: AudioSplitterOptionsProps) {
  // The field keeps what is being typed; the value is tidied when focus leaves it.
  const [spanDraft, setSpanDraft] = useState(String(value.spanSecs));
  useEffect(() => {
    setSpanDraft(String(value.spanSecs));
  }, [value.spanSecs]);

  const commitSpan = () => {
    // An emptied or unreadable field goes back to the value it had.
    const typed = spanDraft.trim();
    const readable = typed !== '' && Number.isFinite(Number(typed));
    const spanSecs = readable ? clampSpanSecs(typed) : value.spanSecs;
    setSpanDraft(String(spanSecs));
    if (spanSecs !== value.spanSecs) onChange({ ...value, spanSecs });
  };

  const effectiveSecs = effectiveSpanSecs(value, provider);
  const limitedByModel = effectiveSecs < clampSpanSecs(value.spanSecs);

  return (
    <div className="space-y-2">
      <div className="flex items-center gap-2">
        <Scissors className="h-4 w-4 text-muted-foreground" />
        <span className="text-sm font-medium">Audio splitting</span>
      </div>
      <Select
        value={value.mode}
        onValueChange={(mode) => onChange({ ...value, mode: mode as SplitterMode })}
        disabled={disabled}
      >
        <SelectTrigger className="w-full" aria-label="Audio splitting">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="original">Standard</SelectItem>
          <SelectItem value="hybrid">Smart pauses (beta)</SelectItem>
        </SelectContent>
      </Select>

      {value.mode === 'hybrid' ? (
        <div className="space-y-2">
          <label className="flex items-center justify-between gap-3 text-sm">
            <span>Time span (seconds)</span>
            <Input
              type="number"
              inputMode="numeric"
              className="w-24"
              min={SPLITTER_SPAN_MIN_SECS}
              max={SPLITTER_SPAN_MAX_SECS}
              step={5}
              value={spanDraft}
              disabled={disabled}
              onChange={(e) => setSpanDraft(e.target.value)}
              onBlur={commitSpan}
            />
          </label>
          <p className="text-xs text-muted-foreground">
            Speech is packed into pieces of up to {effectiveSecs} seconds and cut only at pauses.
            Without a pause, neighbouring pieces share a few seconds and the repeated words are removed.
            {limitedByModel && ` This model reads ${effectiveSecs} seconds at a time, so longer spans are shortened.`}
          </p>
        </div>
      ) : (
        <p className="text-xs text-muted-foreground">
          Cuts at every silence of 2 seconds and splits anything longer than 25 seconds.
        </p>
      )}
    </div>
  );
}
