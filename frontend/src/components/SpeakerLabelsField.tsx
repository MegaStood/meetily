import React from 'react';
import { Users } from 'lucide-react';
import { Switch } from './ui/switch';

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
}

/**
 * The "Label speakers" switch of the import and re-transcribe dialogs.
 */
export function SpeakerLabelsField({ checked, onChange, disabled, standardSplitting }: SpeakerLabelsFieldProps) {
  return (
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
  );
}
