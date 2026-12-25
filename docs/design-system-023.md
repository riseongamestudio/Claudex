# Claudex 0.1.23 interface verification

This is source UI evidence, separate from installation and native-device QA.
The capture fixture hosts the actual index, shell, account renderer, form renderer
and shared view-options components in an owned WebView2. Its data and HTTP replies
are synthetic. It never contacts a live backend, browser profile or phone.

## Changes

- Existing component rules now share semantic surfaces, readable secondary text,
  borders, focus ink, status colors and control/card/dialog radii. Quota green and
  the amber segment outside weekly availability retain their distinct meanings.
- Mobile conversation, full questions, choices and typed answers use 16px text.
  Primary actions and composer controls have 44px targets. The compact shared
  filter strip stays 36px rather than growing the entire screen.
- A new phone profile starts Accounts in its complete responsive list. A desktop
  profile starts in the table; explicit saved choices win on either platform and
  resizing does not reset them. Redundant account footer prose is removed; the
  existing quota-specific explanations remain available.
- Expanded requests have an integrated 20px SVG chevron with a 44px target,
  without an empty title row. Collapsed requests retain their one-line preview.
  Full content and choices remain in the outer transcript scroll, including while
  the keyboard is open; answer drafts and request identity are unchanged.
- Dialog headings and tabs stay available while scrolling. Close controls use
  the same SVG treatment, with a keyboard focus ring rather than a large outline
  caused by initial programmatic focus. Error, empty and waiting states retain
  their message and recovery controls. Reduced motion stops decorative movement
  while visible busy text remains.

## Measured checks

`work/design023-after-shots/report.json` records 40 actual source-DOM captures:
Overview, Accounts, conversation/question, Status information, Agent, filters,
Settings, account empty state, agent read error and submitted-question waiting.
Each runs at exact CSS widths 360, 411, 900 and 1280, with an independent cold
start and mobile/desktop user agent. No document overflow, out-of-viewport dialog
or inner question scrollbar was observed. Mobile conversation text is 16px;
primary question actions measured approximately 44px after device-pixel rounding.

Before images are in `work/design023-before-shots`. After images are in
`work/design023-after-shots`; filenames are `<width>-<screen>.png`.
These images show real components with synthetic data, not original native
approval completion or Android keyboard/IME proof.

All 31 JavaScript regression scripts passed, including parent-stop coordination,
answer fidelity, shared options, account quota semantics, attachment batches and
navigation. Results: `work/design023-js-regressions.log` and `.json`.
Both native WebView geometry suites also passed: shared 34px desktop / 36px phone
controls, single-row mobile filters and viewport-aligned options sheets.

The related source fixes retain separate tests: complete Windows CF_HDROP file
batches and source=exec classification despite inherited Desktop launch labels.
No production process was stopped or restarted by this design work.

## After installation

Native Android still needs an actual keyboard-open check with the larger composer
targets, gallery/typing return, and a long expanded question in the outer scroll.
The native gallery palette and image workload are being measured independently;
these WebView screenshots do not establish Android memory, battery or frame-time
improvements. Root also owns the actual Explorer 23-file paste and original
request/parent-stop checks. They are not replaced by the synthetic busy/error
states above. Windows startup/tray lifecycle and source-role tests have separate
reports, and this visual change makes no claim about all future Codex updates.
