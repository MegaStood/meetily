import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { loadSpeakerEngines, type SpeakerEnginesInfo } from '@/lib/speaker-engines';

/**
 * Which speaker engines this machine offers; null while the native side is
 * being asked (the first time per session only).
 */
export function useSpeakerEngines(): SpeakerEnginesInfo | null {
  const [info, setInfo] = useState<SpeakerEnginesInfo | null>(null);
  useEffect(() => {
    let alive = true;
    loadSpeakerEngines((command, args) => invoke(command, args)).then((value) => {
      if (alive) setInfo(value);
    });
    return () => {
      alive = false;
    };
  }, []);
  return info;
}
