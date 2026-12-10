import React, { useMemo } from 'react';
import { BookA } from 'lucide-react';
import { Textarea } from './ui/textarea';
import {
  GLOSSARY_MAX_CHARS,
  glossaryHintFor,
  parseGlossary,
  providerUsesGlossary,
} from '@/lib/glossary';

interface GlossaryFieldProps {
  value: string;
  onChange: (text: string) => void;
  /** Provider of the selected model; not every engine can use a glossary. */
  provider?: string | null;
  disabled?: boolean;
}

/**
 * A box for the names and terms expected in the recording. Shared by the
 * import and re-transcribe dialogs.
 */
export function GlossaryField({ value, onChange, provider, disabled }: GlossaryFieldProps) {
  const parsed = useMemo(() => parseGlossary(value), [value]);
  const usable = providerUsesGlossary(provider);

  return (
    <div className="space-y-2">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <BookA className="h-4 w-4 text-muted-foreground" />
          <span className="text-sm font-medium">Glossary</span>
        </div>
        {parsed.terms.length > 0 && (
          <span className="text-xs text-muted-foreground">
            {parsed.terms.length} {parsed.terms.length === 1 ? 'term' : 'terms'}, {parsed.chars} of {GLOSSARY_MAX_CHARS} characters
          </span>
        )}
      </div>
      <Textarea
        aria-label="Glossary"
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder={'Chan Tai Man\n陳大文\nKowloon Tong'}
        rows={3}
        disabled={disabled || !usable}
        className="resize-y"
      />
      <p className="text-xs text-muted-foreground">{glossaryHintFor(provider)}</p>
      {usable && parsed.dropped > 0 && (
        <p className="text-xs text-amber-700">
          The glossary is full: the last {parsed.dropped} {parsed.dropped === 1 ? 'term is' : 'terms are'} not used.
        </p>
      )}
    </div>
  );
}
