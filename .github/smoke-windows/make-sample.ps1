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

  $englishVoices = @($voices | Where-Object { $_.Culture.Name -like 'en-*' })
  if ($englishVoices.Count -eq 0) { throw "No English text-to-speech voice is installed on this machine." }
  $english = $englishVoices[0]
  $synth.SelectVoice($english.Name)
  Write-Host "Using voice: $($english.Name)"

  # A sentence may name a voice by number (0 = the first English voice), for
  # a conversation between several voices.
  $wanted = @($meeting.sentences | Where-Object { $null -ne $_.voice } | ForEach-Object { [int]$_.voice })
  if ($wanted.Count -gt 0) {
    $most = ($wanted | Measure-Object -Maximum).Maximum
    if ($most -ge $englishVoices.Count) {
      throw "The script asks for voice $most, but only $($englishVoices.Count) English voice(s) are installed."
    }
    0..$most | ForEach-Object { Write-Host ("Voice {0}: {1}" -f $_, $englishVoices[$_].Name) }
  }

  $format = New-Object System.Speech.AudioFormat.SpeechAudioFormatInfo(
    16000,
    [System.Speech.AudioFormat.AudioBitsPerSample]::Sixteen,
    [System.Speech.AudioFormat.AudioChannel]::Mono)
  $prompt = New-Object System.Speech.Synthesis.PromptBuilder($english.Culture)
  foreach ($sentence in $meeting.sentences) {
    if ($null -ne $sentence.voice) {
      $prompt.StartVoice($englishVoices[[int]$sentence.voice])
      $prompt.AppendText([string]$sentence.text)
      $prompt.EndVoice()
    } else {
      $prompt.AppendText([string]$sentence.text)
    }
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
