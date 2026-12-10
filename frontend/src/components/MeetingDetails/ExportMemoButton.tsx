"use client";

import { useState } from 'react';
import { FileDown, Loader2 } from 'lucide-react';
import { toast } from 'sonner';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import Analytics from '@/lib/analytics';
import { MEMO_FORMATS, MemoFormat, exportMeetingMemo, fileNameOf } from '@/lib/memo-export';

interface ExportMemoButtonProps {
  meetingId: string;
  disabled?: boolean;
}

/** Saves the meeting's transcript as a word-for-word memo in a chosen format. */
export function ExportMemoButton({ meetingId, disabled }: ExportMemoButtonProps) {
  const [saving, setSaving] = useState(false);

  const handleExport = async (format: MemoFormat) => {
    Analytics.trackButtonClick('export_memo', 'meeting_details');
    setSaving(true);
    const result = await exportMeetingMemo(meetingId, format);
    setSaving(false);

    if (result.status === 'saved') {
      toast.success('Memo saved', { description: fileNameOf(result.path) });
    } else if (result.status === 'failed') {
      toast.error('Could not save the memo', { description: result.message });
    }
  };

  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button
          variant="outline"
          size="sm"
          className="px-2 @[32rem]:px-3"
          disabled={disabled || saving}
          title={disabled ? 'No transcript available' : 'Save the transcript as a memo file'}
        >
          {saving ? <Loader2 className="animate-spin" /> : <FileDown />}
          <span className="hidden @[32rem]:inline">Export</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent align="start">
        {MEMO_FORMATS.map(({ format, label, hint }) => (
          <DropdownMenuItem
            key={format}
            onClick={() => handleExport(format)}
            className="flex items-center justify-between gap-4"
          >
            <span>{label}</span>
            <span className="text-xs text-muted-foreground">{hint}</span>
          </DropdownMenuItem>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
