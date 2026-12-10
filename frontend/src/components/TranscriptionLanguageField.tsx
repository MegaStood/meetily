import React from 'react';
import { Globe } from 'lucide-react';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from './ui/select';
import { languageNoteFor, languageOptionsFor, resolveLanguage } from '@/lib/transcription-language';

interface TranscriptionLanguageFieldProps {
  /** Provider of the selected model; each engine has its own language list. */
  provider?: string | null;
  value: string;
  onChange: (code: string) => void;
  /** Shown under the list when the engine has no note of its own. */
  helpText?: string;
  disabled?: boolean;
}

/**
 * The language choice of the import and re-transcribe dialogs: the list of
 * the selected engine, and a note where the engine needs one.
 */
export function TranscriptionLanguageField({
  provider,
  value,
  onChange,
  helpText,
  disabled,
}: TranscriptionLanguageFieldProps) {
  const options = languageOptionsFor(provider);
  const note = languageNoteFor(provider) ?? helpText ?? null;

  return (
    <div className="space-y-2">
      <div className="flex items-center gap-2">
        <Globe className="h-4 w-4 text-muted-foreground" />
        <span className="text-sm font-medium">Language</span>
      </div>
      {options && (
        <Select value={resolveLanguage(provider, value)} onValueChange={onChange} disabled={disabled}>
          <SelectTrigger className="w-full" aria-label="Language">
            <SelectValue placeholder="Select language" />
          </SelectTrigger>
          <SelectContent className="max-h-60">
            {options.map((language) => (
              <SelectItem key={language.code} value={language.code}>
                {language.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
      {note && <p className="text-xs text-muted-foreground">{note}</p>}
    </div>
  );
}
