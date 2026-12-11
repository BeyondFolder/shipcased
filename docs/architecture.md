# shipcased architecture

> Status: **step 1.** `shipcased guide` reads Playwright traces and writes a guide with annotated screenshots, with no API key and no network. Model-written text, the release note, the GitHub Action and video come in later steps (`docs/plan.md`). When the code changes the design, the same change updates this doc.

## Pipeline

```
trace.zip, or a test-results/ dir of them
   ▼
1. read      shipcased-trace::read_trace  → Run: calls, test.step titles, screencast frames
2. steps     shipcased-trace::steps       → the user's steps: sentence, target, frames to show
3. images    shipcased::annotate          → steps/NN.jpg with the target highlighted
4. render    shipcased::render            → guide.md, guide.html (images embedded), steps.json
```

Crates:
- `crates/shipcased-trace`: reading traces and picking steps. Knows nothing about output.
- `crates/shipcased`: the CLI (clap derive), image annotation and rendering.

Reused from assertrust (github.com/BeyondFolder/assertrust, Apache-2.0), as a git dependency pinned to tag `v0.2.0`:
- `assertrust-ir` parses the test file that the trace embeds, to name the test exactly: its `describe` names and its name (see "Which test" below).
- Not yet: assertrust-ir does not record `test.step(...)` titles (it walks into the step callbacks but keeps no title), so a trace without the test runner's events (`test.trace`) gives steps with no titles. Recording step titles with their lines in assertrust-ir would let shipcased fill them in from the source. Later steps add `assertrust-git` (PR commits) and `assertrust-judge` (model calls).

## The trace format

Verified on Playwright **1.66.0** (trace `version: 10`), Chromium, `trace: 'on'`, from the demo app's tests (`examples/demo-app`). Older formats are not verified; see the end of this section.

A trace zip for one test holds:

| Entry | What it is |
|---|---|
| `test.trace` | The test runner's events, ndjson. Only present when the trace came from `@playwright/test`. |
| `0-trace.trace`, `1-trace.trace`, … | One ndjson event file per browser context (`0-` here was an empty library context). |
| `N-trace.network`, `N-trace.stacks` | Network events; call stacks with the absolute test file paths. |
| `screencast/page@<pageId>-<wall ms>.jpeg` | Screencast frames. |
| `resources/<sha1>.html`, `.css` | DOM snapshot resources. Not used. |
| `src/<sha1 of the test file's absolute path>.ts` | The test file's source. |

Events in a context file (`N-trace.trace`):
- `context-options`: `playwrightVersion`, `browserName`, `options.baseURL`, `options.viewport` (`{width, height}`), and `title`: `invoices.spec.ts:3 › create an invoice and mark it as paid` (file relative to `testDir`, line, then `describe` names and name joined with ` › `).
- `before`: `callId`, `startTime` (monotonic ms), `class` (`Frame`, `Page`, `BrowserContext`), `method` (`goto`, `click`, `fill`, `selectOption`, `check`, `press`, `expect`, …), `params`. Locator calls carry `params.selector` in Playwright's internal form, e.g. `internal:role=button[name="+ New invoice"i]`, `internal:label="Customer"s`. An `expect` carries `params.expression` (`to.be.visible`, `to.have.text`, `to.have.count`, …), `isNot`, `expectedText`, `expectedNumber`.
- `input`: `callId`, `box` (the element's box, CSS pixels) and, for clicks and `check`, `point` (where it clicked). `fill` and `selectOption` have only `box`. `goto` and `expect` have none.
- `after`: `callId`, `endTime`, and `error` when the call failed.
- `screencast-frame`: `pageId`, `file` (the zip entry), `width`/`height`, `timestamp` (same monotonic clock as `startTime`), `frameSwapWallTime`.
- Also `frame-snapshot` (DOM snapshots), `log`, `event`.

Events in `test.trace`: `before`/`after` with `callId`, `parentId`, `method` (`hook`, `fixture`, `pw:api`, `expect`, `test.step`), `title` (`Open the invoices page` for a step, `Click`, `Fill "980"`, `Expect "toBeVisible"`), `params.locator` as written in the test (`getByRole('button', { name: '+ New invoice' })`) and `params.expected`. **A library call and its runner call share the same `callId`**, so walking `parentId` up from a call gives its `test.step` titles.

Screencast frames:
- `width`/`height` in the event are the viewport (1280×720); **the JPEGs are 800×450**. Playwright scales frames down. Points and boxes are scaled by image width ÷ viewport width.
- A frame is recorded only when the page changes: one run of the demo's create-invoice test (8 user actions, no `slowMo`) has 10 frames. The first one is a blank page.
- **Frames lag by about one frame.** In the filter test, a frame recorded 0.5 ms after `fill('orbit')` ended still showed the empty field; the next one, 16 ms later (already inside the following `press`), showed the value.
- **A fast test can end before the screencast catches up.** In one run without `slowMo`, no frame arrived after the last click (the context closed first), and none after the last `fill`, so those steps could only show the page from before. The DOM snapshots do have the state, but rendering them needs a browser; not done. The demo app sets `launchOptions: { slowMo: 100 }`, and its fixtures are recorded with it.

Older versions (not verified here): frames referenced by `sha1` under `resources/` instead of `file`, and the click point on `after`. The reader accepts both, without a fixture to prove it.

## Picking the steps

User steps are calls with these methods: `goto`, `goBack`, `click`, `dblclick`, `tap`, `hover`, `fill`, `type` / `pressSequentially`, `press` / `keyboardPress`, `selectOption`, `check`, `uncheck`, `setChecked`, `setInputFiles`. Everything else (fixtures, `newPage`, `waitFor…`, `evaluate`) is skipped. Each passing `expect` becomes a "You should see" line on the step before it.

**Which frame shows a step.** Frames are placed by their position in the event file, which is the order things happened:
- A click (`click`, `dblclick`, `tap`) is shown **before** it lands: the last frame recorded before its `input` event, so the target is still on screen.
- Everything else (navigate, fill, select, check, press, hover, upload) is shown **after** it settled: the last frame before the next step that changes the page (a click, a press, a navigation). Because frames lag, a frame that arrives within 16 ms of that next step's start still counts. So in a form, each field's step shows the form as filled so far, with that field highlighted.
- A blank frame (one flat colour) is skipped for the next candidate.
- After a test's last step, the last frame is added as "Result" when it differs from the last step's picture.

**The highlight.** The page is dimmed outside the element's box, and an orange box (with a thin white outline) is drawn around it. A click with a point but no box gets a ring at the point instead; on a button, a ring would hide the label.

**Which test.** The trace's title is split into file, line and names. When the trace embeds the test file (`src/`), it is parsed with assertrust-ir and the test starting on that line gives its `describe` names and name, so a name containing ` › ` stays whole. `steps.json` says which source was used (`"from": "source"` or `"title"`).

## The sentences

Built from the internal selector, without a model:
- `internal:role=button[name="Save"i]` → "the **Save** button"; roles map to plain nouns (`textbox` → field, `combobox` → dropdown, `status` → status message).
- `internal:label="Customer"` → "the **Customer** field" for a fill, "checkbox" for a check, "dropdown" for a select.
- Placeholder, alt text, title, test id, text and CSS selectors each get a fallback. Only the last part of a chain (`a >> b`) is described.
- Regex names lose their escapes and anchors: `/Juniper Design Co\./` → "Juniper Design Co.".

## Output

`shipcased guide --trace <zip or dir> --out <dir>` writes:
- `steps/NN.jpg` (or `.png` if the frames were PNG): one annotated image per step, numbered across the guide. `NN-result.jpg`: a test's end state.
- `guide.md`: images linked from `steps/`.
- `guide.html`: one page, images embedded as `data:` URLs, so it can be sent on its own.
- `steps.json`: the data the other two are rendered from, for later steps (model-written text, release note, video).

`steps/` is cleared on each run. Exit code 0 on success, 2 on a tool error (no trace, unreadable zip, unwritable output). A trace that can't be read in a directory of several is skipped with a warning.

### steps.json (`schema_version: 1`)

```jsonc
{
  "schema_version": 1,
  "title": "Usage guide",              // --title, the test's name for one test, or "Usage guide"
  "tests": [{
    "heading": "Billing › Create an invoice",
    "test": { "file": "invoices.spec.ts", "line": 3, "suites": [], "name": "create an invoice", "from": "source" },
    "trace": "invoices-create-…-chromium/trace.zip",   // relative to --trace
    "playwright_version": "1.66.0", "browser": "chromium",
    "has_screenshots": true,
    "result_screenshot": "steps/08-result.jpg",        // or null
    "steps": [{
      "number": 2,                       // across the whole guide
      "screenshot": "steps/02.jpg",      // or null
      "action": "click",                 // navigate, go_back, click, double_click, tap, hover, fill, type, press, select, check, uncheck, upload
      "group": ["Start a new invoice"],  // test.step titles, outermost first
      "text": "Click the **+ New invoice** button.",   // Markdown
      "locator": "getByRole('button', { name: '+ New invoice' })",  // as written; null without test.trace
      "selector": "internal:role=button[name=\"+ New invoice\"i]",
      "value": null,                     // typed text, chosen option, key, file names, URL
      "start_ms": 114.2, "duration_ms": 27.9,   // since the run's first call
      "point": { "x": 1175.13, "y": 46.14 },    // CSS pixels, or null
      "box": { "x": 1106.3, "y": 28, "width": 137.7, "height": 36.3 },
      "highlight": "click",              // none, box, click
      "expectations": ["The dialog is shown."],
      "error": null                      // the error message when the step failed
    }]
  }],
  "warnings": []
}
```

Adding a field doesn't change `schema_version`; renaming or removing one does.

## Tests

`crates/shipcased/tests/guide.rs` runs the binary on real traces in `tests/fixtures/demo-results/` (about 400 KB, recorded from the demo app in a neutral temp folder so no machine paths leak) and snapshots `steps.json` and `guide.md` with insta. Traces without screenshots or without `test.trace` are made by copying a fixture without those entries. Unit tests cover selector descriptions, URL joining, title resolution and drawing.
