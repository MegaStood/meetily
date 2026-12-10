// Pure checks on a transcript produced from the synthetic sample script.
// Nothing here touches the app, the network or the file system.

/** Lower-cased words of a text, without punctuation. */
export function normalizeWords(text) {
  return String(text ?? '')
    .toLowerCase()
    .replace(/[^\p{L}\p{N}']+/gu, ' ')
    .split(' ')
    .filter(Boolean);
}

/**
 * True when `keyword` is spoken in `words`. A word that only starts with the
 * keyword counts too ("receipt" matches "receipts", "thank" matches "thanks").
 */
export function hasKeyword(words, keyword) {
  const wanted = keyword.toLowerCase();
  return words.some((word) => word === wanted || (wanted.length >= 4 && word.startsWith(wanted)));
}

/** Problems in the sample script itself; empty when it is usable. */
export function validateScript(script) {
  const problems = [];
  const sentences = script?.sentences;
  if (!Array.isArray(sentences) || sentences.length < 2) {
    return ['the script needs at least two sentences'];
  }
  sentences.forEach((sentence, index) => {
    if (!sentence.text || !Array.isArray(sentence.keywords) || sentence.keywords.length === 0) {
      problems.push(`sentence ${index + 1} needs text and keywords`);
      return;
    }
    for (const keyword of sentence.keywords) {
      const owners = sentences.filter((other) => hasKeyword(normalizeWords(other.text), keyword));
      if (owners.length !== 1 || owners[0] !== sentence) {
        problems.push(`keyword "${keyword}" must occur in sentence ${index + 1} only`);
      }
    }
  });
  return problems;
}

/** Share of the script's keywords found anywhere in the transcript rows. */
export function keywordCoverage(script, rows) {
  const words = normalizeWords(rows.map((row) => row.text).join(' '));
  const found = [];
  const missing = [];
  for (const sentence of script.sentences) {
    for (const keyword of sentence.keywords) {
      (hasKeyword(words, keyword) ? found : missing).push(keyword);
    }
  }
  const total = found.length + missing.length;
  return { found, missing, total, ratio: total === 0 ? 0 : found.length / total };
}

/**
 * For every sentence, the first row that holds one of its keywords (-1 when
 * none does). In a correctly ordered transcript these never go backwards.
 */
export function sentenceRows(script, rows) {
  const rowWords = rows.map((row) => normalizeWords(row.text));
  return script.sentences.map((sentence) =>
    rowWords.findIndex((words) => sentence.keywords.some((keyword) => hasKeyword(words, keyword))),
  );
}

/** True when the sentences that were found appear in the order they were spoken. */
export function inSpokenOrder(sentenceRowIndexes) {
  const seen = sentenceRowIndexes.filter((index) => index >= 0);
  return seen.every((index, position) => position === 0 || seen[position - 1] <= index);
}

/** Problems with the rows' start and end times, in seconds. */
export function timestampProblems(rows, audioSeconds, toleranceSeconds = 2) {
  const problems = [];
  rows.forEach((row, index) => {
    const { start, end } = row;
    if (!Number.isFinite(start) || !Number.isFinite(end)) {
      problems.push(`row ${index + 1} has no start or end time`);
      return;
    }
    if (start < 0 || end < start) {
      problems.push(`row ${index + 1} runs from ${start} s to ${end} s`);
    }
    if (index > 0 && Number.isFinite(rows[index - 1].start) && start < rows[index - 1].start) {
      problems.push(`row ${index + 1} starts before row ${index}`);
    }
    if (Number.isFinite(audioSeconds) && end > audioSeconds + toleranceSeconds) {
      problems.push(`row ${index + 1} ends at ${end} s, after the audio (${audioSeconds} s)`);
    }
  });
  return problems;
}

/** Longest row in seconds (0 for no rows). */
export function longestRowSeconds(rows) {
  return rows.reduce((longest, row) => Math.max(longest, row.end - row.start), 0);
}

/**
 * The smallest number of word changes (a word replaced, left out or added)
 * that turns `spoken` into `heard`. Both are lists of words.
 */
export function wordChanges(spoken, heard) {
  let previous = Array.from({ length: heard.length + 1 }, (_, column) => column);
  for (let row = 1; row <= spoken.length; row += 1) {
    const current = [row];
    for (let column = 1; column <= heard.length; column += 1) {
      const replaced = previous[column - 1] + (spoken[row - 1] === heard[column - 1] ? 0 : 1);
      current[column] = Math.min(replaced, previous[column] + 1, current[column - 1] + 1);
    }
    previous = current;
  }
  return previous[heard.length];
}

/**
 * How close the transcript is to the script, word for word: the number of
 * script words, the word changes between the two and their share (the word
 * error rate). Case and punctuation do not count.
 */
export function wordAccuracy(script, rows) {
  const spoken = normalizeWords(script.sentences.map((sentence) => sentence.text).join(' '));
  const heard = normalizeWords(rows.map((row) => row.text).join(' '));
  const changes = wordChanges(spoken, heard);
  return { words: spoken.length, changes, errorRate: spoken.length ? changes / spoken.length : Number.NaN };
}

/**
 * All transcript checks in one place. Each result is
 * `{ name, ok, detail }`; the transcript passes when every `ok` is true.
 */
export function evaluateTranscript(script, rows, options = {}) {
  const {
    audioSeconds = Number.NaN,
    minRows = 2,
    minCoverage = 0.7,
    maxRowSeconds = Number.POSITIVE_INFINITY,
    rowSlackSeconds = 1.5,
  } = options;

  const coverage = keywordCoverage(script, rows);
  const order = sentenceRows(script, rows);
  const times = timestampProblems(rows, audioSeconds);
  const longest = longestRowSeconds(rows);

  return [
    {
      name: 'The audio was split into several transcript rows',
      ok: rows.length >= minRows,
      detail: `${rows.length} rows (at least ${minRows} expected)`,
    },
    {
      name: 'The spoken words were recognised',
      ok: coverage.ratio >= minCoverage,
      detail:
        `${coverage.found.length} of ${coverage.total} keywords found` +
        (coverage.missing.length ? `; missing: ${coverage.missing.join(', ')}` : ''),
    },
    {
      name: 'The sentences appear in the order they were spoken',
      ok: inSpokenOrder(order) && order.some((index) => index >= 0),
      detail: `first row of each sentence: ${order.map((index) => (index < 0 ? '?' : index + 1)).join(' ')}`,
    },
    {
      name: 'Row times are in order and inside the recording',
      ok: times.length === 0,
      detail: times.length ? times.join('; ') : 'all rows have valid start and end times',
    },
    {
      name: 'No row is longer than the requested piece length',
      ok: longest <= maxRowSeconds + rowSlackSeconds,
      detail: Number.isFinite(maxRowSeconds)
        ? `longest row ${longest.toFixed(1)} s (limit ${maxRowSeconds} s)`
        : `longest row ${longest.toFixed(1)} s (no limit set)`,
    },
  ];
}

/**
 * Which glossary terms are written in the transcript exactly as the glossary
 * spells them (case and punctuation aside). A term of several words has to
 * appear as those words in a row.
 */
export function glossaryHits(terms, rows) {
  const heard = normalizeWords(rows.map((row) => row.text).join(' '));
  const found = [];
  const missing = [];
  for (const term of terms) {
    const wanted = normalizeWords(term);
    const present =
      wanted.length > 0 &&
      heard.some((_, start) => wanted.every((word, offset) => heard[start + offset] === word));
    (present ? found : missing).push(term);
  }
  return { found, missing };
}

/**
 * Faults in how a dialog sits in the app window, from what the page measured:
 * `dialog` and `start` are boxes (`left`, `top`, `right`, `bottom`),
 * `viewport` is the window's inner size and `content` the dialog's
 * `scrollWidth` and `clientWidth`. A dialog taller than the window puts its
 * buttons out of reach; content wider than the dialog is cut off.
 * One pixel of rounding is allowed.
 */
export function dialogLayoutProblems({ dialog, viewport, content, start }) {
  const problems = [];
  if (!dialog || !viewport) return ['the dialog could not be measured'];
  const over = Math.max(-dialog.top, dialog.bottom - viewport.height);
  if (over > 1) {
    problems.push(
      `the dialog is ${Math.round(dialog.bottom - dialog.top)} px high, the window only ${Math.round(viewport.height)} px`,
    );
  }
  if (dialog.left < -1 || dialog.right > viewport.width + 1) {
    problems.push(
      `the dialog is ${Math.round(dialog.right - dialog.left)} px wide, the window only ${Math.round(viewport.width)} px`,
    );
  }
  if (content && content.scrollWidth > content.clientWidth + 1) {
    problems.push(`the content is ${Math.round(content.scrollWidth - content.clientWidth)} px wider than the dialog`);
  }
  if (!start) {
    problems.push('the start button was not found');
  } else if (start.top < -1 || start.bottom > viewport.height + 1 || start.left < -1 || start.right > viewport.width + 1) {
    problems.push('the start button is outside the window');
  }
  return problems;
}

/**
 * How the speaker labels of the rows match the voices of a two-voice script.
 * Each sentence is found by its keywords; its label is the label of the first
 * row that holds one of them. `ok` when every voice keeps one label and no two
 * voices share one. Rows without a label count as the label "none".
 */
export function speakerAgreement(script, rows) {
  const indexes = sentenceRows(script, rows);
  const labelsOfVoice = new Map();
  let unfound = 0;
  script.sentences.forEach((sentence, position) => {
    const index = indexes[position];
    if (index < 0) {
      unfound += 1;
      return;
    }
    const voice = Number(sentence.voice ?? 0);
    const label = rows[index].speaker ?? 'none';
    if (!labelsOfVoice.has(voice)) labelsOfVoice.set(voice, new Set());
    labelsOfVoice.get(voice).add(label);
  });
  const voices = [...labelsOfVoice.keys()].sort((a, b) => a - b);
  const byVoice = voices.map((voice) => ({ voice, labels: [...labelsOfVoice.get(voice)].sort() }));
  const firstLabels = byVoice.map((entry) => entry.labels[0]);
  const ok =
    unfound === 0 &&
    byVoice.length >= 2 &&
    byVoice.every((entry) => entry.labels.length === 1 && entry.labels[0] !== 'none') &&
    new Set(firstLabels).size === firstLabels.length;
  return { ok, byVoice, unfound };
}

/** Distinct speaker labels of the rows, in order of first appearance. */
export function speakerLabelsOf(rows) {
  return [...new Set(rows.map((row) => row.speaker).filter(Boolean))];
}
