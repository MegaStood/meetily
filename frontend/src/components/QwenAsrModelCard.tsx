import React from 'react';
import { CheckCircle2, Download, Loader2, Trash2, X } from 'lucide-react';
import { Button } from './ui/button';
import { useQwenAsrModel } from '@/hooks/useQwenAsrModel';
import {
  QwenAsrDownloadProgressEvent,
  QwenAsrModelInfo,
  describeDownload,
  downloadPercent,
  formatModelSize,
  modelDisplayName,
  modelPhase,
} from '@/lib/qwen-asr';

interface QwenAsrModelCardProps {
  /** The model to show; the first of the catalog when omitted. */
  modelName?: string | null;
  /** Called when a download has finished and the model can be used. */
  onReady?: () => void;
  /** Offer to delete a downloaded model (settings page). */
  allowDelete?: boolean;
}

export interface QwenAsrModelCardViewProps {
  model: QwenAsrModelInfo | null;
  progress: QwenAsrDownloadProgressEvent | null;
  error: string | null;
  busy?: boolean;
  allowDelete?: boolean;
  onDownload: () => void;
  onCancel: () => void;
  onDelete: () => void;
}

/** The card without its data fetching, so it can be shown in any state. */
export function QwenAsrModelCardView({
  model,
  progress,
  error,
  busy,
  allowDelete,
  onDownload,
  onCancel,
  onDelete,
}: QwenAsrModelCardViewProps) {
  if (!model) {
    return error ? <p className="text-xs text-red-700">{error}</p> : null;
  }

  const phase = progress ? 'downloading' : modelPhase(model.status);
  const percent = progress ? progress.progress : downloadPercent(model.status) ?? 0;
  const size = formatModelSize(model.size_mb);

  return (
    <div className="rounded-lg border bg-gray-50 p-3 space-y-2">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <p className="text-sm font-medium text-gray-900">{modelDisplayName(model.name)}</p>
          <p className="text-xs text-muted-foreground">{model.description}</p>
        </div>
        {phase === 'ready' && (
          <span className="flex items-center gap-1 text-xs text-green-700 whitespace-nowrap">
            <CheckCircle2 className="h-3.5 w-3.5" />
            Downloaded
          </span>
        )}
      </div>

      {phase === 'downloading' && (
        <div className="space-y-1">
          <div className="w-full bg-gray-200 rounded-full h-2">
            <div
              className="bg-blue-600 h-2 rounded-full transition-all duration-300 ease-out"
              style={{ width: `${Math.min(percent, 100)}%` }}
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-xs text-gray-600">
            <span className="flex items-center gap-1">
              <Loader2 className="h-3 w-3 animate-spin" />
              {percent}%{progress && describeDownload(progress) ? `, ${describeDownload(progress)}` : ''}
            </span>
            <Button variant="outline" size="sm" onClick={onCancel}>
              <X className="h-3.5 w-3.5 mr-1" />
              Cancel
            </Button>
          </div>
        </div>
      )}

      {(phase === 'missing' || phase === 'damaged' || phase === 'error') && (
        <div className="flex items-center justify-between gap-3">
          <p className="text-xs text-muted-foreground">
            {phase === 'damaged'
              ? 'The files on this computer are incomplete. Download the model again.'
              : `One download of ${size}, kept on this computer. A download that was interrupted continues where it stopped.`}
          </p>
          <Button size="sm" onClick={onDownload} className="bg-blue-600 hover:bg-blue-700 whitespace-nowrap">
            <Download className="h-3.5 w-3.5 mr-1" />
            Download ({size})
          </Button>
        </div>
      )}

      {phase === 'ready' && allowDelete && (
        <div className="flex justify-end">
          <Button variant="outline" size="sm" onClick={onDelete} disabled={busy}>
            <Trash2 className="h-3.5 w-3.5 mr-1" />
            Delete ({size})
          </Button>
        </div>
      )}

      {error && <p className="text-xs text-red-700">{error}</p>}
    </div>
  );
}

/**
 * Shows a Qwen3-ASR model with its download. Used in the import and
 * re-transcribe dialogs when the selected model is not on this computer yet,
 * and in the transcription settings.
 */
export function QwenAsrModelCard({ modelName, onReady, allowDelete }: QwenAsrModelCardProps) {
  const { model, progress, error, busy, download, cancel, remove } = useQwenAsrModel(modelName, onReady);
  return (
    <QwenAsrModelCardView
      model={model}
      progress={progress}
      error={error}
      busy={busy}
      allowDelete={allowDelete}
      onDownload={download}
      onCancel={cancel}
      onDelete={remove}
    />
  );
}
