import { useCallback, useEffect, useRef, useState } from 'react';
import { listen, UnlistenFn } from '@tauri-apps/api/event';
import {
  QWEN_ASR_DOWNLOAD_COMPLETE_EVENT,
  QWEN_ASR_DOWNLOAD_ERROR_EVENT,
  QWEN_ASR_DOWNLOAD_PROGRESS_EVENT,
  QwenAsrAPI,
  QwenAsrDownloadErrorEvent,
  QwenAsrDownloadProgressEvent,
  QwenAsrModelInfo,
} from '@/lib/qwen-asr';

function messageOf(error: unknown): string {
  return typeof error === 'string' ? error : (error as { message?: string })?.message || String(error);
}

/**
 * State of one Qwen3-ASR model and the actions on it: download, cancel,
 * delete. Follows a download that another dialog started, too.
 *
 * @param modelName the model to follow; the first of the catalog when omitted
 * @param onReady called when a download has finished and the model can be used
 */
export function useQwenAsrModel(modelName?: string | null, onReady?: () => void) {
  const [model, setModel] = useState<QwenAsrModelInfo | null>(null);
  const [progress, setProgress] = useState<QwenAsrDownloadProgressEvent | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const onReadyRef = useRef(onReady);
  useEffect(() => { onReadyRef.current = onReady; }, [onReady]);
  // The name events are matched against, once the model is known.
  const nameRef = useRef<string | null>(modelName ?? null);

  const refresh = useCallback(async () => {
    try {
      const models = await QwenAsrAPI.getModels();
      const found = (modelName ? models.find((m) => m.name === modelName) : models[0]) ?? null;
      nameRef.current = found?.name ?? modelName ?? null;
      setModel(found);
    } catch (err) {
      setError(messageOf(err));
    }
  }, [modelName]);

  useEffect(() => {
    let disposed = false;
    const unlisteners: UnlistenFn[] = [];
    const keep = (unlisten: UnlistenFn) => (disposed ? unlisten() : unlisteners.push(unlisten));
    const mine = (name: string) => nameRef.current === null || name === nameRef.current;

    refresh();
    listen<QwenAsrDownloadProgressEvent>(QWEN_ASR_DOWNLOAD_PROGRESS_EVENT, (event) => {
      if (!mine(event.payload.modelName)) return;
      if (event.payload.status === 'downloading') {
        setProgress(event.payload);
      } else {
        setProgress(null);
        refresh();
      }
    }).then(keep);
    listen<{ modelName: string }>(QWEN_ASR_DOWNLOAD_COMPLETE_EVENT, (event) => {
      if (!mine(event.payload.modelName)) return;
      setProgress(null);
      refresh().then(() => onReadyRef.current?.());
    }).then(keep);
    listen<QwenAsrDownloadErrorEvent>(QWEN_ASR_DOWNLOAD_ERROR_EVENT, (event) => {
      if (!mine(event.payload.modelName)) return;
      setProgress(null);
      setError(event.payload.error);
      refresh();
    }).then(keep);

    return () => {
      disposed = true;
      unlisteners.forEach((unlisten) => unlisten());
    };
  }, [refresh]);

  const download = useCallback(async () => {
    const name = nameRef.current;
    if (!name) return;
    setError(null);
    setProgress({ modelName: name, progress: 0, status: 'downloading' });
    try {
      // Resolves when the download has ended; progress arrives as events.
      await QwenAsrAPI.downloadModel(name);
    } catch (err) {
      setError(messageOf(err));
    } finally {
      setProgress(null);
      refresh();
    }
  }, [refresh]);

  const cancel = useCallback(async () => {
    const name = nameRef.current;
    if (!name) return;
    try {
      await QwenAsrAPI.cancelDownload(name);
    } catch (err) {
      setError(messageOf(err));
    }
  }, []);

  const remove = useCallback(async () => {
    const name = nameRef.current;
    if (!name) return;
    setError(null);
    setBusy(true);
    try {
      await QwenAsrAPI.deleteModel(name);
    } catch (err) {
      setError(messageOf(err));
    } finally {
      setBusy(false);
      refresh();
    }
  }, [refresh]);

  return { model, progress, error, busy, download, cancel, remove, refresh };
}
