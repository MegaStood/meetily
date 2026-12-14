import React from 'react';
import { Users } from 'lucide-react';
import { Switch } from './ui/switch';
import {
  SPEAKER_ENGINE_CHOICES,
  type SpeakerEngine,
  type SpeakerEnginesInfo,
} from '@/lib/speaker-engines';

interface SpeakerLabelsFieldProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  /**
   * True when "Standard" audio splitting is chosen. Labels need the pieces
   * cut where the speaker changes, which Standard cannot do, so the native
   * side uses Smart pauses instead; the note says so.
   */
  standardSplitting?: boolean;
  /** The chosen engine; the choice is shown only when this is given. */
  engine?: SpeakerEngine;
  onEngineChange?: (engine: SpeakerEngine) => void;
  /** What this machine offers; null while it is being checked. */
  engines?: SpeakerEnginesInfo | null;
}

/**
 * The "Label speakers" switch of the import and re-transcribe dialogs, with
 * the Fast / Accurate engine choice under it. Accurate is greyed out, with
 * the reason, unless a graphics chip was found (Nvidia RTX, or DirectX 12 on Windows).
 */
export function SpeakerLabelsField({
  checked,
  onChange,
  disabled,
  standardSplitting,
  engine,
  onEngineChange,
  engines,
}: SpeakerLabelsFieldProps) {
  const showEngines = checked && engine !== undefined && onEngineChange !== undefined;
  return (
    <div className="space-y-2">
      <div className="flex items-start justify-between gap-3">
        <div className="space-y-1">
          <div className="flex items-center gap-2">
            <Users className="h-4 w-4 text-muted-foreground" />
            <label htmlFor="speaker-labels" className="text-sm font-medium">
              Label speakers
            </label>
          </div>
          <p className="text-xs text-muted-foreground">
            Marks who is talking as Speaker 1, Speaker 2… You can rename them afterwards.
          </p>
          {checked && standardSplitting && (
            <p className="text-xs text-muted-foreground">
              The audio is then cut where the speaker changes, using Smart pauses splitting instead of Standard.
            </p>
          )}
        </div>
        <Switch
          id="speaker-labels"
          aria-label="Label speakers"
          checked={checked}
          onCheckedChange={onChange}
          disabled={disabled}
        />
      </div>

      {showEngines && (
        <div role="radiogroup" aria-label="Speaker engine" className="grid grid-cols-2 gap-2 pl-6">
          {SPEAKER_ENGINE_CHOICES.map((choice) => {
            const unavailable = choice.value === 'accurate' && !engines?.accurateAvailable;
            const off = unavailable || disabled === true;
            const selected = engine === choice.value;
            const note =
              choice.value === 'accurate'
                ? engines
                  ? engines.accurateNote
                  : 'Checking for a graphics chip…'
                : choice.hint;
            return (
              <label
                key={choice.value}
                className={`flex min-w-0 cursor-pointer flex-col gap-0.5 rounded-md border px-2.5 py-2 text-left ${
                  selected ? 'border-blue-500 bg-blue-50' : 'border-gray-200'
                } ${off ? 'cursor-not-allowed opacity-50' : ''}`}
              >
                <span className="flex items-center gap-2 text-sm font-medium">
                  <input
                    type="radio"
                    name="speaker-engine"
                    value={choice.value}
                    checked={selected}
                    disabled={off}
                    onChange={() => onEngineChange(choice.value)}
                    className="h-3.5 w-3.5 accent-blue-600"
                  />
                  {choice.label}
                </span>
                <span className="text-xs text-muted-foreground">{note}</span>
              </label>
            );
          })}
        </div>
      )}
    </div>
  );
}
