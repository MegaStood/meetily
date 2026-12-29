"use client";

import { useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Loader2, Users } from 'lucide-react';
import { toast } from 'sonner';
import { isSubmitEnter } from '@/lib/ime';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import {
  MeetingSpeaker,
  SPEAKER_NAME_MAX_CHARS,
  SpeakerCommands,
  renameSpeaker,
  speakerColourClass,
} from '@/lib/speakers';

const tauriSpeakerCommands: SpeakerCommands = {
  list: (meetingId) => invoke<MeetingSpeaker[]>('get_meeting_speakers_command', { meetingId }),
  rename: (meetingId, from, to) =>
    invoke<number>('rename_meeting_speaker_command', { meetingId, from, to }),
};

interface SpeakersDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  meetingId: string;
  /** Called after a rename, so the transcript can be shown again. */
  onRenamed?: () => Promise<void> | void;
  commands?: SpeakerCommands;
}

/** Lists the speakers of a meeting and lets the person give them names. */
export function SpeakersDialog({
  open,
  onOpenChange,
  meetingId,
  onRenamed,
  commands = tauriSpeakerCommands,
}: SpeakersDialogProps) {
  const [speakers, setSpeakers] = useState<MeetingSpeaker[] | null>(null);
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      const list = await commands.list(meetingId);
      setSpeakers(list);
      setDrafts(Object.fromEntries(list.map((s) => [s.name, s.name])));
    } catch (err) {
      setSpeakers([]);
      toast.error('Could not read the speakers', { description: String(err) });
    }
  }, [commands, meetingId]);

  useEffect(() => {
    if (open) {
      setSpeakers(null);
      void load();
    }
  }, [open, load]);

  const save = async (from: string) => {
    if (!speakers) return;
    setSaving(from);
    const result = await renameSpeaker(
      commands,
      meetingId,
      speakers.map((s) => s.name),
      from,
      drafts[from] ?? from
    );
    setSaving(null);
    if (result.status === 'invalid' || result.status === 'failed') {
      toast.error('Could not rename the speaker', { description: result.message });
      return;
    }
    if (result.status === 'merged') {
      toast.success(`${from} merged into ${drafts[from]?.trim()}`);
    }
    if (result.status !== 'unchanged') {
      await load();
      await onRenamed?.();
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="sm:max-w-[420px] max-h-[85vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            <Users className="h-5 w-5" />
            Speakers
          </DialogTitle>
          <DialogDescription>
            Give each speaker a name for this meeting. Using a name twice merges the two speakers.
          </DialogDescription>
        </DialogHeader>

        {speakers === null ? (
          <div className="flex justify-center py-6">
            <Loader2 className="h-5 w-5 animate-spin text-muted-foreground" />
          </div>
        ) : speakers.length === 0 ? (
          <p className="text-sm text-muted-foreground py-2">
            This transcript has no speaker labels. Use Enhance with "Label speakers" turned on to add them.
          </p>
        ) : (
          <ul className="space-y-2">
            {speakers.map((speaker) => {
              const draft = drafts[speaker.name] ?? speaker.name;
              const changed = draft.trim() !== speaker.name;
              return (
                <li key={speaker.name} className="flex items-center gap-2">
                  <span
                    className={`w-24 shrink-0 truncate text-xs font-semibold ${speakerColourClass(speaker.name)}`}
                    title={`${speaker.rows} ${speaker.rows === 1 ? 'line' : 'lines'}`}
                  >
                    {speaker.name}
                  </span>
                  <Input
                    aria-label={`Name for ${speaker.name}`}
                    value={draft}
                    maxLength={SPEAKER_NAME_MAX_CHARS * 2}
                    onChange={(e) => setDrafts((d) => ({ ...d, [speaker.name]: e.target.value }))}
                    onKeyDown={(e) => {
                      if (isSubmitEnter(e) && changed) void save(speaker.name);
                    }}
                    className="h-8"
                  />
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={!changed || saving !== null}
                    onClick={() => void save(speaker.name)}
                  >
                    {saving === speaker.name ? <Loader2 className="h-4 w-4 animate-spin" /> : 'Save'}
                  </Button>
                </li>
              );
            })}
          </ul>
        )}
      </DialogContent>
    </Dialog>
  );
}
