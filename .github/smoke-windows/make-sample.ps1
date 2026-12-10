<#
.SYNOPSIS
  Speaks the synthetic meeting script with the Windows text-to-speech voice
  and saves it as a WAV file (16 kHz, 16 bit, mono).

.DESCRIPTION
  Run with Windows PowerShell (powershell.exe), which has System.Speech built
  in. The pause after each sentence comes from the script, so the recording
  has silences of known length for the audio splitter to find.
#>
param(
  [Parameter(Mandatory = $true)][string]$ScriptJson,
  [Parameter(Mandatory = $true)][string]$OutWav,
  # A recording shorter than this is treated as a failure of the voice.
  [int]$MinSeconds = 30
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech

$meeting = Get-Content -Raw -Encoding UTF8 -Path $ScriptJson | ConvertFrom-Json
$synth = New-Object System.Speech.Synthesis.SpeechSynthesizer
try {
  $voices = $synth.GetInstalledVoices() | Where-Object { $_.Enabled } | ForEach-Object { $_.VoiceInfo }
  Write-Host "Installed voices:"
  $voices | ForEach-Object { Write-Host ("  {0} ({1})" -f $_.Name, $_.Culture.Name) }

  $english = $voices | Where-Object { $_.Culture.Name -like 'en-*' } | Select-Object -First 1
  if (-not $english) { throw "No English text-to-speech voice is installed on this machine." }
  $synth.SelectVoice($english.Name)
  Write-Host "Using voice: $($english.Name)"

  $format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(
    16000,
    [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,
    [System.Speech.AudioFormat.AudioChannel]::Mono)
  $prompt = New-Object System.Speech.Synthesis.PromptBuilder($english.Culture)
  foreach ($sentence in $meeting.sentences) {
    $prompt.AppendText([string]$sentence.text)
    if ([int]$sentence.pause_ms -gt 0) {
      $prompt.AppendBreak([TimeSpan]::FromMilliseconds([int]$sentence.pause_ms))
    }
  }

  $folder = Split-Path -Parent $OutWav
  if ($folder -and -not (Test-Path $folder)) { New-Item -ItemType Directory -Path $folder | Out-Null }
  $synth.SetOutputToWaveFile($OutWav, $format)
  $synth.Speak($prompt)
  $synth.SetOutputToNull()
}
finally {
  $synth.Dispose()
}

$bytes = (Get-Item $OutWav).Length
# 16 kHz * 2 bytes per sample, after a 44 byte header.
$seconds = [math]::Round(($bytes - 44) / 32000, 1)
Write-Host "Wrote $OutWav ($bytes bytes, about $seconds s)"
if ($seconds -lt $MinSeconds) { throw "The recording is only $seconds s long; expected more than $MinSeconds s." }
