import React from 'react';

interface TranscriptionDialogBodyProps {
  children: React.ReactNode;
}

/**
 * The part of the import and re-transcribe dialogs between the title and the
 * buttons.
 *
 * It scrolls when the window is too low for all options, so that the title
 * and the buttons stay in view, and it never grows wider than the dialog: a
 * long model name is cut short instead of pushing the content over the edge.
 */
export function TranscriptionDialogBody({ children }: TranscriptionDialogBodyProps) {
  return (
    <div
      data-testid="transcription-dialog-body"
      className="-mx-1 min-w-0 max-h-[calc(100vh-14rem)] space-y-4 overflow-y-auto px-1 py-4"
    >
      {children}
    </div>
  );
}
