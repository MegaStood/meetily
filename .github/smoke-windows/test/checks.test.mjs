import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

import {
  dialogLayoutProblems,
  evaluateTranscript,
  glossaryHits,
  hasKeyword,
  inSpokenOrder,
  keywordCoverage,
  longestRowSeconds,
  normalizeWords,
  sentenceRows,
  timestampProblems,
  validateScript,
  wordAccuracy,
  wordChanges,
  speakerAgreement,
  speakerLabelsOf,
} from '../lib/checks.mjs';

const sampleScript = JSON.parse(readFileSync(new URL('../sample-script.json', import.meta.url), 'utf8'));

const script = {
  sentences: [
    { text: 'We review the marketing budget today.', keywords: ['marketing', 'budget'] },
    { text: 'The warehouse reported a delay.', keywords: ['warehouse', 'delay'] },
    { text: 'Send your travel receipts.', keywords: ['travel', 'receipts'] },
  ],
};

const goodRows = [
  { text: 'We review the marketing budget today.', start: 0.2, end: 3.1 },
  { text: 'The warehouse reported a delay. Send your travel receipts.', start: 4.0, end: 9.5 },
];

test('normalizeWords lowers case and drops punctuation', () => {
  assert.deepEqual(normalizeWords("Hello, World! It's 9 a.m."), ['hello', 'world', "it's", '9', 'a', 'm']);
  assert.deepEqual(normalizeWords(null), []);
});

test('hasKeyword accepts the word and longer forms of it', () => {
  assert.ok(hasKeyword(['the', 'receipts'], 'receipts'));
  assert.ok(hasKeyword(['many', 'thanks'], 'thank'));
  assert.ok(!hasKeyword(['plan'], 'planning'));
  assert.ok(!hasKeyword(['rainbow'], 'rai'), 'short keywords must match exactly');
});

test('the shipped sample script is usable', () => {
  assert.deepEqual(validateScript(sampleScript), []);
  assert.ok(sampleScript.sentences.length >= 6);
});

test('validateScript reports keywords shared by two sentences', () => {
  const broken = {
    sentences: [
      { text: 'The budget is fine.', keywords: ['budget'] },
      { text: 'The budget is late.', keywords: ['late'] },
    ],
  };
  assert.deepEqual(validateScript(broken), ['keyword "budget" must occur in sentence 1 only']);
  assert.deepEqual(validateScript({ sentences: [] }), ['the script needs at least two sentences']);
});

test('keywordCoverage counts found and missing keywords', () => {
  const coverage = keywordCoverage(script, [{ text: 'the marketing budget and a delay' }]);
  assert.deepEqual(coverage.found, ['marketing', 'budget', 'delay']);
  assert.deepEqual(coverage.missing, ['warehouse', 'travel', 'receipts']);
  assert.equal(coverage.ratio, 0.5);
});

test('sentenceRows and inSpokenOrder detect swapped rows', () => {
  assert.deepEqual(sentenceRows(script, goodRows), [0, 1, 1]);
  assert.ok(inSpokenOrder([0, 1, 1]));
  assert.ok(inSpokenOrder([0, -1, 2]), 'a sentence that was not found is ignored');
  const swapped = [goodRows[1], goodRows[0]];
  assert.deepEqual(sentenceRows(script, swapped), [1, 0, 0]);
  assert.ok(!inSpokenOrder([1, 0, 0]));
});

test('timestampProblems accepts good rows and names bad ones', () => {
  assert.deepEqual(timestampProblems(goodRows, 10), []);
  assert.deepEqual(timestampProblems([{ text: 'x', start: 5, end: 4 }], 10), ['row 1 runs from 5 s to 4 s']);
  assert.deepEqual(timestampProblems([{ text: 'x', start: 1, end: 20 }], 10), [
    'row 1 ends at 20 s, after the audio (10 s)',
  ]);
  assert.deepEqual(
    timestampProblems(
      [
        { text: 'a', start: 5, end: 6 },
        { text: 'b', start: 2, end: 3 },
      ],
      10,
    ),
    ['row 2 starts before row 1'],
  );
  assert.deepEqual(timestampProblems([{ text: 'x', start: Number.NaN, end: 1 }], 10), [
    'row 1 has no start or end time',
  ]);
});

test('longestRowSeconds finds the longest row', () => {
  assert.equal(longestRowSeconds([]), 0);
  assert.equal(longestRowSeconds(goodRows), 5.5);
});

test('evaluateTranscript passes a good transcript', () => {
  const results = evaluateTranscript(script, goodRows, { audioSeconds: 10, maxRowSeconds: 6 });
  assert.equal(results.length, 5);
  assert.deepEqual(results.filter((result) => !result.ok), []);
});

test('evaluateTranscript fails on one row, poor recognition and long rows', () => {
  const rows = [{ text: 'something about a budget', start: 0, end: 9 }];
  const failed = evaluateTranscript(script, rows, { audioSeconds: 10, maxRowSeconds: 6 })
    .filter((result) => !result.ok)
    .map((result) => result.name);
  assert.deepEqual(failed, [
    'The audio was split into several transcript rows',
    'The spoken words were recognised',
    'No row is longer than the requested piece length',
  ]);
});

test('evaluateTranscript fails an empty transcript on order too', () => {
  const failed = evaluateTranscript(script, [], {}).filter((result) => !result.ok).map((result) => result.name);
  assert.ok(failed.includes('The sentences appear in the order they were spoken'));
});

test('wordChanges counts replaced, missing and added words', () => {
  const words = (text) => text.split(' ').filter(Boolean);
  assert.equal(wordChanges(words('the notes will be shared by email'), words('the notes will be shared by email')), 0);
  assert.equal(wordChanges(words('the notes will be shared by email'), words('the notes by email')), 3, 'three left out');
  assert.equal(wordChanges(words('people asked for coffee'), words('people ask for coffee')), 1, 'one replaced');
  assert.equal(wordChanges(words('good morning'), words('a very good morning')), 2, 'two added');
  assert.equal(wordChanges(words('a b c d'), words('a x c')), 2, 'one replaced and one left out');
  assert.equal(wordChanges([], words('two words')), 2);
  assert.equal(wordChanges(words('two words'), []), 2);
  assert.equal(wordChanges([], []), 0);
});

test('wordAccuracy compares the whole script with all rows, ignoring case and punctuation', () => {
  const spoken = { sentences: [{ text: 'Good morning, everyone.' }, { text: 'The notes will be shared by email tonight.' }] };
  const exact = wordAccuracy(spoken, [{ text: 'good morning everyone' }, { text: 'The notes will be shared by email tonight' }]);
  assert.deepEqual(exact, { words: 11, changes: 0, errorRate: 0 });

  const slips = wordAccuracy(spoken, [{ text: 'Good morning everyone. The notes by email tonigh.' }]);
  assert.equal(slips.words, 11);
  assert.equal(slips.changes, 4);
  assert.ok(Math.abs(slips.errorRate - 4 / 11) < 1e-12);

  assert.deepEqual(wordAccuracy(spoken, []), { words: 11, changes: 11, errorRate: 1 });
  assert.ok(Number.isNaN(wordAccuracy({ sentences: [] }, []).errorRate));
});

test('glossaryHits finds terms spelled as in the glossary, whole words only', () => {
  const rows = [
    { text: 'Anna Kowalczyk finished the zyntrix dashboard.' },
    { text: 'The team moves to Brightwater, Quay next month. Lumetras are late.' },
  ];
  assert.deepEqual(glossaryHits(['Zyntrix', 'Kowalczyk', 'Okonkwo', 'Brightwater Quay', 'Lumetra'], rows), {
    found: ['Zyntrix', 'Kowalczyk', 'Brightwater Quay'],
    missing: ['Okonkwo', 'Lumetra'],
  });
});

test('glossaryHits handles a term that spans two rows, an empty term and no rows', () => {
  assert.deepEqual(glossaryHits(['Brightwater Quay'], [{ text: 'at Brightwater' }, { text: 'Quay.' }]).found, ['Brightwater Quay']);
  assert.deepEqual(glossaryHits(['', 'Acme'], []), { found: [], missing: ['', 'Acme'] });
  assert.deepEqual(glossaryHits(['陳大文'], [{ text: '由陳大文主持' }]).found, []);
  assert.deepEqual(glossaryHits(['陳大文'], [{ text: '由 陳大文 主持' }]).found, ['陳大文']);
});

test('dialogLayoutProblems accepts a dialog that sits inside the window', () => {
  const fine = {
    dialog: { left: 325, top: 30, right: 775, bottom: 630 },
    viewport: { width: 1100, height: 660 },
    content: { scrollWidth: 448, clientWidth: 448 },
    start: { left: 560, top: 570, right: 750, bottom: 606 },
  };
  assert.deepEqual(dialogLayoutProblems(fine), []);
  // One pixel of rounding is not a fault.
  assert.deepEqual(
    dialogLayoutProblems({ ...fine, dialog: { left: -0.5, top: -0.6, right: 1100.4, bottom: 660.8 }, content: { scrollWidth: 449, clientWidth: 448 } }),
    [],
  );
});

test('dialogLayoutProblems names a dialog that is too high or too wide, cut-off content and a lost start button', () => {
  const viewport = { width: 1100, height: 660 };
  assert.deepEqual(
    dialogLayoutProblems({
      dialog: { left: 325, top: -60, right: 775, bottom: 720 },
      viewport,
      content: { scrollWidth: 518, clientWidth: 448 },
      start: { left: 560, top: 680, right: 750, bottom: 716 },
    }),
    [
      'the dialog is 780 px high, the window only 660 px',
      'the content is 70 px wider than the dialog',
      'the start button is outside the window',
    ],
  );
  assert.deepEqual(
    dialogLayoutProblems({
      dialog: { left: -50, top: 10, right: 450, bottom: 300 },
      viewport: { width: 400, height: 660 },
      content: { scrollWidth: 498, clientWidth: 498 },
      start: null,
    }),
    ['the dialog is 500 px wide, the window only 400 px', 'the start button was not found'],
  );
  assert.deepEqual(dialogLayoutProblems({ dialog: null, viewport }), ['the dialog could not be measured']);
});

const twoVoices = {
  sentences: [
    { voice: 1, text: 'The port budget.', keywords: ['port'] },
    { voice: 0, text: 'The supplier in October.', keywords: ['supplier'] },
    { voice: 1, text: 'Agreed by Wednesday.', keywords: ['wednesday'] },
  ],
};

test('speakerAgreement passes when each voice keeps its own label', () => {
  const rows = [
    { text: 'the port budget', speaker: 'Speaker 1' },
    { text: 'the supplier in october', speaker: 'Speaker 2' },
    { text: 'agreed by wednesday', speaker: 'Speaker 1' },
  ];
  assert.deepEqual(speakerAgreement(twoVoices, rows), {
    ok: true,
    unfound: 0,
    byVoice: [
      { voice: 0, labels: ['Speaker 2'] },
      { voice: 1, labels: ['Speaker 1'] },
    ],
  });
  assert.deepEqual(speakerLabelsOf(rows), ['Speaker 1', 'Speaker 2']);
});

test('speakerAgreement fails for a split voice, a shared label, a missing label or a lost sentence', () => {
  const split = [
    { text: 'the port budget', speaker: 'Speaker 1' },
    { text: 'the supplier in october', speaker: 'Speaker 2' },
    { text: 'agreed by wednesday', speaker: 'Speaker 3' },
  ];
  assert.equal(speakerAgreement(twoVoices, split).ok, false);
  const shared = split.map((row) => ({ ...row, speaker: 'Speaker 1' }));
  assert.equal(speakerAgreement(twoVoices, shared).ok, false);
  const none = split.map((row) => ({ ...row, speaker: null }));
  assert.deepEqual(speakerAgreement(twoVoices, none).byVoice, [
    { voice: 0, labels: ['none'] },
    { voice: 1, labels: ['none'] },
  ]);
  assert.equal(speakerAgreement(twoVoices, none).ok, false);
  const lost = [split[0], split[1]];
  assert.equal(speakerAgreement(twoVoices, lost).unfound, 1);
  assert.equal(speakerAgreement(twoVoices, lost).ok, false);
  assert.deepEqual(speakerLabelsOf(none), []);
});
