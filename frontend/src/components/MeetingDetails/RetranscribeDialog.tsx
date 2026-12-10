import React, { useState, useEffect, useRef, useMemo } from 'react';
import { RefreshCw, Loader2, AlertCircle, CheckCircle2, X, Cpu } from 'lucide-react';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '../ui/dialog';
import { Button } from '../ui/button';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '../ui/select';
import { invoke } from '@tauri-apps/api/core';
import { listen, UnlistenFn } from '@tauri-apps/api/event';
import { toast } from 'sonner';
import { useConfig } from '@/contexts/ConfigContext';
import { useTranscriptionModels, ModelOption } from '@/hooks/useTranscriptionModels';
import Analytics from '@/lib/analytics';
import { AudioSplitterOptions } from '../AudioSplitterOptions';
import { TranscriptionDialogBody } from '../TranscriptionDialogBody';
import { TranscriptionLanguageField } from '../TranscriptionLanguageField';
import { GlossaryField } from '../GlossaryField';
import { SpeakerLabelsField } from '../SpeakerLabelsField';
import { readSpeakerLabels, writeSpeakerLabels } from '@/lib/speakers';
import {
  effectiveSpeakerEngine,
  readSpeakerEngine,
  writeSpeakerEngine,
  type SpeakerEngine,
} from '@/lib/speaker-engines';
import { useSpeakerEngines } from '@/hooks/useSpeakerEngines';
import { QwenAsrModelCard } from '../QwenAsrModelCard';
import { languageToSend } from '@/lib/transcription-language';
import { glossaryToSend, readGlossary, writeGlossary } from '@/lib/glossary';
import { findModel, modelHintFor, modelOptionLabel, writeLastModelKey } from '@/lib/transcription-models';
import {
  DEFAULT_SPLITTER_CHOICE,
  SplitterChoice,
  readSplitterChoice,
  toSplitterConfig,
  writeSplitterChoice,
} from '@/lib/audio-splitter';

interface RetranscribeDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  meetingId: string;
  meetingFolderPath: string | null;
  onComplete?: () => void;
}

interface RetranscriptionProgress {
  meeting_id: string;
  stage: string;
  progress_percentage: number;
  message: string;
}

interface RetranscriptionResult {
  meeting_id: string;
  segments_count: number;
  duration_seconds: number;
  language: string | null;
}

interface RetranscriptionWarning {
  meeting_id: string;
  warning: string;
  details?: string | null;
}

interface RetranscriptionError {
  meeting_id: string;
  error: string;
}

export function RetranscribeDialog({
  open,
  onOpenChange,
  meetingId,
  meetingFolderPath,
  onComplete,
}: RetranscribeDialogProps) {
  const { selectedLanguage, transcriptModelConfig } = useConfig();
  const [isProcessing, setIsProcessing] = useState(false);
  const [progress, setProgress] = useState<RetranscriptionProgress | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selectedLang, setSelectedLang] = useState(selectedLanguage || 'auto');
  const [splitterChoice, setSplitterChoice] = useState<SplitterChoice>(DEFAULT_SPLITTER_CHOICE);
  const [glossary, setGlossary] = useState('');
  const [speakerLabels, setSpeakerLabels] = useState(false);
  const [rememberedEngine, setRememberedEngine] = useState<SpeakerEngine>('fast');
  const speakerEngines = useSpeakerEngines();
  const speakerEngine = effectiveSpeakerEngine(rememberedEngine, speakerEngines);

  // Use centralized model fetching hook
  const {
    availableModels,
    selectedModelKey,
    setSelectedModelKey,
    loadingModels,
    fetchModels,
    resetSelection,
  } = useTranscriptionModels(transcriptModelConfig);

  // Stable refs for callbacks to avoid listener re-registration
  const onCompleteRef = useRef(onComplete);
  const onOpenChangeRef = useRef(onOpenChange);
  useEffect(() => { onCompleteRef.current = onComplete; }, [onComplete]);
  useEffect(() => { onOpenChangeRef.current = onOpenChange; }, [onOpenChange]);

  // Track previous open state to only reset on closed→open transition
  const prevOpenRef = useRef(false);

  // Helper to get selected model details (memoized)
  const selectedModelDetails = useMemo(
    (): ModelOption | undefined => findModel(availableModels, selectedModelKey),
    [selectedModelKey, availableModels]
  );
  const isParakeetModel = selectedModelDetails?.provider === 'parakeet';
  // A Qwen3-ASR model that is not on this computer yet: it is offered for
  // download below the model list, and the start waits for it.
  const modelNeedsDownload = selectedModelDetails?.needsDownload === true;

  useEffect(() => {
    if (isParakeetModel && selectedLang !== 'auto') {
      setSelectedLang('auto');
    }
  }, [isParakeetModel, selectedLang]);

  // Reset state only when dialog transitions from closed to open
  // This prevents re-initialization when config changes while dialog is already open
  useEffect(() => {
    const wasOpen = prevOpenRef.current;
    prevOpenRef.current = open;

    if (open && !wasOpen) {
      resetSelection();
      setIsProcessing(false);
      setProgress(null);
      setError(null);
      setSelectedLang(selectedLanguage || 'auto');
      setSplitterChoice(readSplitterChoice());
      setGlossary(readGlossary());
      setSpeakerLabels(readSpeakerLabels());
      setRememberedEngine(readSpeakerEngine());

      // Fetch available models using centralized hook
      fetchModels();
    }
  }, [open, selectedLanguage, transcriptModelConfig, fetchModels]);

  // Listen for retranscription events
  useEffect(() => {
    if (!open) return;

    const unlisteners: UnlistenFn[] = [];
    const cleanedUpRef = { current: false };

    const setupListeners = async () => {
      // Progress events
      const unlistenProgress = await listen<RetranscriptionProgress>(
        'retranscription-progress',
        (event) => {
          if (event.payload.meeting_id === meetingId) {
            setProgress(event.payload);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenProgress();
        return;
      }
      unlisteners.push(unlistenProgress);

      // Completion event
      const unlistenComplete = await listen<RetranscriptionResult>(
        'retranscription-complete',
        async (event) => {
          if (event.payload.meeting_id === meetingId) {
            await Analytics.track('enhance_transcript_completed', {
              success: 'true',
              duration_seconds: event.payload.duration_seconds.toString(),
              segments_count: event.payload.segments_count.toString()
            });

            setIsProcessing(false);
            toast.success(
              `Retranscription complete! ${event.payload.segments_count} segments created.`
            );
            onCompleteRef.current?.();
            onOpenChangeRef.current(false);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenComplete();
        unlisteners.forEach(u => u());
        return;
      }
      unlisteners.push(unlistenComplete);

      // Error event
      const unlistenError = await listen<RetranscriptionError>(
        'retranscription-error',
        async (event) => {
          if (event.payload.meeting_id === meetingId) {
            await Analytics.trackError('enhance_transcript_failed', event.payload.error);

            setIsProcessing(false);
            setError(event.payload.error);
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenError();
        unlisteners.forEach(u => u());
        return;
      }
      unlisteners.push(unlistenError);

      // Warning event: the job goes on (for example speaker labels made with
      // Fast because Accurate could not run)
      const unlistenWarning = await listen<RetranscriptionWarning>(
        'retranscription-warning',
        (event) => {
          if (event.payload.meeting_id === meetingId) {
            toast.warning(event.payload.warning, {
              description: event.payload.details ?? undefined,
            });
          }
        }
      );
      if (cleanedUpRef.current) {
        unlistenWarning();
        unlisteners.forEach(u => u());
        return;
      }
      unlisteners.push(unlistenWarning);
    };

    setupListeners();

    return () => {
      cleanedUpRef.current = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [open, meetingId]);

  const handleStartRetranscription = async () => {
    if (!meetingFolderPath) {
      setError('Meeting folder path not available');
      return;
    }

    setIsProcessing(true);
    setError(null);
    setProgress(null);

    writeSplitterChoice(splitterChoice);
    writeGlossary(glossary);
    writeSpeakerLabels(speakerLabels);
    writeSpeakerEngine(speakerEngine);
    writeLastModelKey(selectedModelKey);

    try {
      const language = languageToSend(selectedModelDetails?.provider, selectedLang);
      await Analytics.track('enhance_transcript_started', {
        language: language ?? 'auto',
        model_provider: selectedModelDetails?.provider || '',
        model_name: selectedModelDetails?.name || ''
      });

      await invoke('start_retranscription_command', {
        meetingId,
        meetingFolderPath,
        language,
        model: selectedModelDetails?.name || null,
        provider: selectedModelDetails?.provider || null,
        // null keeps the built-in splitting
        splitter: toSplitterConfig(splitterChoice),
        // names and terms for the speech engine; null sends no hint
        glossary: glossaryToSend(glossary, selectedModelDetails?.provider),
        // find who spoke when and label the rows "Speaker 1", "Speaker 2", ...
        speakerLabels,
        // Fast (any computer) or Accurate (Nvidia graphics card; falls back to Fast)
        speakerEngine: speakerLabels ? speakerEngine : null,
      });
    } catch (err: any) {
      setIsProcessing(false);
      const errorMsg = typeof err === 'string' ? err : (err?.message || String(err));
      setError(errorMsg);

      await Analytics.trackError('enhance_transcript_failed', errorMsg);
    }
  };

  const handleCancel = async () => {
    if (isProcessing) {
      try {
        await invoke('cancel_retranscription_command');
        setIsProcessing(false);
        setProgress(null);
        toast.info('Retranscription cancelled');
      } catch (err) {
        console.error('Failed to cancel retranscription:', err);
      }
    }
    onOpenChange(false);
  };

  // Prevent closing during processing
  const handleOpenChange = (newOpen: boolean) => {
    if (!newOpen && isProcessing) {
      return;
    }
    onOpenChange(newOpen);
  };

  const handleEscapeKeyDown = (event: KeyboardEvent) => {
    if (isProcessing) {
      event.preventDefault();
    }
  };

  const handleInteractOutside = (event: Event) => {
    if (isProcessing) {
      event.preventDefault();
    }
  };

  return (
    <Dialog open={open} onOpenChange={handleOpenChange}>
      <DialogContent
        className="sm:max-w-[450px]"
        onEscapeKeyDown={handleEscapeKeyDown}
        onInteractOutside={handleInteractOutside}
      >
        <DialogHeader>
          <DialogTitle className="flex items-center gap-2">
            {isProcessing ? (
              <>
                <Loader2 className="h-5 w-5 animate-spin text-blue-600" />
                Retranscribing...
              </>
            ) : error ? (
              <>
                <AlertCircle className="h-5 w-5 text-red-600" />
                Retranscription Failed
              </>
            ) : (
              <>
                <RefreshCw className="h-5 w-5 text-blue-600" />
                Retranscribe Meeting
              </>
            )}
          </DialogTitle>
          <DialogDescription>
            {isProcessing
              ? progress?.message || 'Processing audio...'
              : error
                ? 'An error occurred during retranscription'
                : 'Re-process the audio with different language settings'}
          </DialogDescription>
        </DialogHeader>

        <TranscriptionDialogBody>
          {/* Language: each engine has its own list */}
          {!isProcessing && !error && (
            <TranscriptionLanguageField
              provider={selectedModelDetails?.provider}
              value={selectedLang}
              onChange={setSelectedLang}
              helpText="Select a specific language to improve accuracy, or use auto-detect"
            />
          )}

          {!isProcessing && !error && availableModels.length > 0 && (
            <div className="space-y-3">
              <div className="flex items-center gap-2">
                <Cpu className="h-4 w-4 text-muted-foreground" />
                <span className="text-sm font-medium">Model</span>
              </div>
              <Select value={selectedModelKey} onValueChange={setSelectedModelKey} disabled={loadingModels}>
                <SelectTrigger className="w-full">
                  <SelectValue placeholder={loadingModels ? "Loading models..." : "Select model"} />
                </SelectTrigger>
                <SelectContent>
                  {availableModels.map((model) => (
                    <SelectItem key={`${model.provider}:${model.name}`} value={`${model.provider}:${model.name}`}>
                      {modelOptionLabel(model)}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
              {modelNeedsDownload && selectedModelDetails ? (
                <QwenAsrModelCard modelName={selectedModelDetails.name} onReady={fetchModels} />
              ) : (
                <p className="text-xs text-muted-foreground">
                  {modelHintFor(selectedModelDetails) ?? 'Choose a transcription model'}
                </p>
              )}
            </div>
          )}

          {/* Names and terms the engine should expect */}
          {!isProcessing && !error && (
            <GlossaryField
              value={glossary}
              onChange={setGlossary}
              provider={selectedModelDetails?.provider}
            />
          )}

          {/* Who spoke when */}
          {!isProcessing && !error && (
            <SpeakerLabelsField
              checked={speakerLabels}
              onChange={setSpeakerLabels}
              standardSplitting={splitterChoice.mode === 'original'}
              engine={speakerEngine}
              onEngineChange={setRememberedEngine}
              engines={speakerEngines}
            />
          )}

          {/* How the audio is cut into pieces for the model */}
          {!isProcessing && !error && (
            <AudioSplitterOptions
              value={splitterChoice}
              onChange={setSplitterChoice}
              provider={selectedModelDetails?.provider}
            />
          )}

          {isProcessing && progress && (
            <div className="space-y-2">
              <div className="relative">
                <div className="w-full bg-gray-200 rounded-full h-3">
                  <div
                    className="bg-blue-600 h-3 rounded-full transition-all duration-300 ease-out"
                    style={{ width: `${Math.min(progress.progress_percentage, 100)}%` }}
                  />
                </div>
                <div className="flex justify-between text-xs text-gray-600 mt-1">
                  <span>{progress.stage}</span>
                  <span>{Math.round(progress.progress_percentage)}%</span>
                </div>
              </div>
              <p className="text-sm text-muted-foreground text-center">
                {progress.message}
              </p>
            </div>
          )}

          {error && (
            <div className="bg-red-50 border border-red-200 rounded-lg p-3">
              <p className="text-sm text-red-800">{error}</p>
            </div>
          )}
        </TranscriptionDialogBody>

        <DialogFooter>
          {!isProcessing && !error && (
            <>
              <Button variant="outline" onClick={() => onOpenChange(false)}>
                Cancel
              </Button>
              <Button
                onClick={handleStartRetranscription}
                className="bg-blue-600 hover:bg-blue-700"
                disabled={!meetingFolderPath || modelNeedsDownload}
                title={modelNeedsDownload ? 'Download the selected model first' : undefined}
              >
                <RefreshCw className="h-4 w-4 mr-2" />
                Start Retranscription
              </Button>
            </>
          )}
          {isProcessing && (
            <Button variant="outline" onClick={handleCancel}>
              <X className="h-4 w-4 mr-2" />
              Cancel
            </Button>
          )}
          {error && (
            <>
              <Button variant="outline" onClick={() => onOpenChange(false)}>
                Close
              </Button>
              <Button
                onClick={() => {
                  setError(null);
                  setProgress(null);
                }}
                variant="outline"
              >
                Try Again
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
