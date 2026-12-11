# shipcased architecture

> Status: **steps 1, 3 and 4.** `shipcased guide` reads Playwright traces and writes a guide with annotated screenshots and a release note, with no API key and no network; with `ANTHROPIC_API_KEY`, a model rewrites the text, checked against the recorded steps. `action.yml` runs it on pull requests. Video is not built (`docs/plan.md`). When the code changes the design, the same change updates this doc.

## Pipeline

```
trace.zip, or a test-results/ dir of them
   ▼
1. read      shipcased-trace::read_trace  → Run: calls, test.step titles, screencast frames
2. steps     shipcased-trace::steps       → the user's steps: sentence, target, frames to show
3. images    shipcased::annotate          → steps/NN.jpg with the target highlighted
4. context   shipcased::context           → the pull request (flags or $GITHUB_EVENT_PATH), its commits and files (assertrust-git)
5. write     shipcased::write + model     → with a key: the model's title, intro, headings, step sentences, release note; checked
6. render    shipcased::render            → guide.md, guide.html (images embedded), steps.json
             shipcased::release_note      → release-note.md
```

Crates:
- `crates/shipcased-trace`: reading traces and picking steps. Knows nothing about output.
- `crates/shipcased`: the CLI (clap derive), image annotation, the model's text and rendering.

Reused from assertrust (github.com/BeyondFolder/assertrust, Apache-2.0), as a git dependency pinned to tag `v0.2.0`:
- `assertrust-ir` parses the test file that the trace embeds, to name the test exactly: its `describe` names and its name (see "Which test" below).
- `assertrust-git` reads the pull request's commits and changed files (`Repo::analyze` on `BASE...HEAD`).
- Not yet: assertrust-ir does not record `test.step(...)` titles (it walks into the step callbacks but keeps no title), so a trace without the test runner's events (`test.trace`) gives steps with no titles. Recording step titles with their lines in assertrust-ir would let shipcased fill them in from the source.
- Not reused: `assertrust-judge`. Its model client (`ModelJudge`) only asks for its own verdict schema and parses the answer as a verdict, so shipcased has its own small client (`model.rs`) on the same pinned `rig-core`. A public "ask this system/user prompt with this JSON schema, get the text back" in assertrust-judge would replace it.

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
- `screencast-frame`: `pageId`, `file` (the zip entry), `width`/`height`, `timestamp` (same monotonic clock as `startTime`: when the tracer received the frame; in the demo's runs, 1 to 11 ms after the paint time converted to that clock), `frameSwapWallTime` (when Chromium painted it, wall-clock ms). `context-options` carries `wallTime` and `monotonicTime` to convert between the two clocks, but only to the millisecond, and converted paint times come out up to 4 ms after the receive time in the fixtures, so shipcased uses `timestamp`.
- Also `frame-snapshot` (DOM snapshots), `log`, `event`.

Events in `test.trace`: `before`/`after` with `callId`, `parentId`, `method` (`hook`, `fixture`, `pw:api`, `expect`, `test.step`), `title` (`Open the invoices page` for a step, `Click`, `Fill "980"`, `Expect "toBeVisible"`), `params.locator` as written in the test (`getByRole('button', { name: '+ New invoice' })`) and `params.expected`. **A library call and its runner call share the same `callId`**, so walking `parentId` up from a call gives its `test.step` titles.

Screencast frames:
- `width`/`height` in the event are the viewport when the frame was recorded (1280×720); **the JPEGs are 800×450**. Playwright scales frames down. Points and boxes are scaled by image width ÷ the frame's `width`, so a context with no fixed viewport (`viewport: null`) or a `setViewportSize` still lines up.
- A frame is recorded only when the page changes: one run of the demo's create-invoice test (8 user actions, no `slowMo`) has 10 frames. The first one is a blank page.
- **The first frame after a call often shows only part of it.** In the demo's create-invoice run, `fill('980')` ran 1450.2 to 1458.7 ms; the next frame (`timestamp` 1474.6, painted about 1463) shows the Amount field focused but empty, and the one after it (1485.0) shows 980. The same in the filter test: after `fill('orbit')` (ended 2623.1), the frame at 2642.1 shows an empty focused field and the one at 2648.7 shows `orbit` and the filtered list. Playwright's trace viewer picks, for an action's "after" tab in screenshot mode, the frame whose `frameSwapWallTime` is closest to the after snapshot's `wallTime` (`SnapshotRenderer.closestScreenshot` in playwright-core 1.66); here that is the empty-field frame, so shipcased doesn't copy that rule.
- **A fast test can end before the screencast catches up.** In one run without `slowMo`, no frame arrived after the last click (the context closed first), and none after the last `fill`, so those steps could only show the page from before. The DOM snapshots do have the state, but rendering them needs a browser; not done. The demo app sets `launchOptions: { slowMo: 100 }`, and its fixtures are recorded with it.

Older versions (not verified here): frames referenced by `sha1` under `resources/` instead of `file`, and the click point on `after`. The reader accepts both, without a fixture to prove it.

## Picking the steps

User steps are calls with these methods: `goto`, `goBack`, `click`, `dblclick`, `tap`, `hover`, `fill`, `type` / `pressSequentially`, `press` / `keyboardPress`, `selectOption`, `check`, `uncheck`, `setChecked`, `setInputFiles`. Everything else (fixtures, `newPage`, `waitFor…`, `evaluate`) is skipped. A passing `expect` with a selector and one of the expressions `to.be.visible`, `to.be.hidden`, `to.have.text`, `to.contain.text`, `to.have.count`, `to.have.value`, `to.be.checked`, `to.be.enabled`, `to.be.disabled` becomes a "You should see" line on the step before it; other checks are left out.

**Failed tests and retries.** A test is failed when a library call in it (an `expect` included) has an `error` on its `after`, or its `test.trace` has a call with an `error` or an `error` event. A failed test is left out with a warning (`steps.json` `warnings`), so a broken flow never reads as working; when every test failed, there is no guide (exit 2). Playwright writes a retry to `<test folder>-retryN/`; of each test folder only the highest attempt is read.

**Secrets.** What is typed (`fill`, `type`) into a field whose selector or locator, split into words, mentions a password, passcode, passphrase, secret, token, API key, card number, credit card, security code, one-time code, private key, or the words OTP, PIN, CVV, CVC, SSN, IBAN, MFA, 2FA (`type=password` included) is left out: `value` is `null`, the sentence reads "Fill in the **Password** field.", and an `expect` of that field's text or value gives no line. A value typed into another field is kept everywhere, the model's prompt included (README: "What the guide shows of your test data").

**Which frame shows a step.** Frames are placed by their position in the event file, which is the order things happened:
- A click (`click`, `dblclick`, `tap`) is shown **before** it lands: the last frame recorded before its `input` event, so the target is still on screen.
- Everything else (navigate, fill, select, check, press, hover, upload) is shown **after** it settled: the last frame recorded after its `input` event and with a `timestamp` before the user's next step (any kind, same context) starts. So in a form, each field's step shows the form filled up to that field, with that field highlighted, and the later fields still empty. When no frame falls in between (a fast test filled several fields within one repaint, or ended first), the step shows the last frame before its input, still with the highlight: the page from just before, never a later frame that shows the next steps. `slowMo: 100` gives every step of the demo its own frame.
- A blank frame (one flat colour) is skipped for the next candidate.
- After a test's last step, the last frame is added as "Result" when it differs from the last step's picture.

**The highlight.** The page is dimmed outside the element's box, and an orange box (with a thin white outline) is drawn around it. A click with a point but no box gets a ring at the point instead; on a button, a ring would hide the label.

**Which test.** The trace's title is split into file, line and names. When the trace embeds the test file (`src/`), it is parsed with assertrust-ir and the test starting on that line gives its `describe` names and name, so a name containing ` › ` stays whole. `steps.json` says which source was used (`"from": "source"` or `"title"`).

## The sentences

Built from the internal selector, without a model. Names and values are escaped for Markdown (`\*`, `\<`, `\[`, …) so they show as typed in `guide.md`, and `guide.html` reads those escapes back; a CSS selector is shown as code. Titles, the intro and headings are plain text, escaped when rendered.
- `internal:role=button[name="Save"i]` → "the **Save** button"; roles map to plain nouns (`textbox` → field, `combobox` → dropdown, `status` → status message).
- `internal:label="Customer"` → "the **Customer** field" for a fill, "checkbox" for a check, "dropdown" for a select.
- Placeholder, alt text, title, test id, text and CSS selectors each get a fallback. Only the last part of a chain (`a >> b`) is described.
- Regex names lose their escapes and anchors: `/Juniper Design Co\./` → "Juniper Design Co.".
- An address opened: with `--base-url`, its origin replaces the recorded one ("Open **https://app.example.com/invoices**."). Without, a local one (`localhost`, `127.0.0.1`, `[::1]`, `0.0.0.0`) is left out: "Open the app." for `/`, "Open the **/invoices** page." otherwise. `value` keeps the recorded address.
- Clearing a field (`fill('')`) reads "Clear the **Customer** field.".

## Output

`shipcased guide --trace <zip or dir> --out <dir>` writes:
- `steps/NN.jpg` (or `.png` if the frames were PNG): one annotated image per step, numbered across the guide. `NN-result.jpg`: a test's end state.
- `guide.md`: images linked from `steps/`.
- `guide.html`: one page, images embedded as `data:` URLs, so it can be sent on its own.
- `steps.json`: the data the other two are rendered from.
- `release-note.md`: see "The release note" below.

`steps/` is cleared on each run. A step without a highlight and the "Result" image are the recorded frame as is; a highlighted step is re-encoded (JPEG quality 88). With no key, the output is the same as before steps 3 and 4, plus `release-note.md`. Exit code 0 on success, 2 on a tool error (no trace, unreadable zip, unwritable output). A trace that can't be read in a directory of several is skipped with a warning.

### steps.json (`schema_version: 1`)

```jsonc
{
  "schema_version": 1,
  "title": "Usage guide",              // --title, the model's, the test's name for one test, or "Usage guide"
  "intro": "…",                        // only when a model wrote it
  "model": "anthropic/claude-sonnet-5-5",   // only when a model wrote the text
  "tests": [{
    "heading": "Billing › Create an invoice",
    "test": { "file": "invoices.spec.ts", "line": 3, "suites": [], "name": "create an invoice", "from": "source" },
    "trace": "invoices-create-…-chromium/trace.zip",   // relative to --trace
    "playwright_version": "1.66.0", "browser": "chromium",
    "has_screenshots": true,
    "result_screenshot": "steps/08-result.jpg",        // or null
    "section_headings": { "3": "Who pays and how much" },  // only with a model: by the section's first step
    "steps": [{
      "number": 2,                       // across the whole guide
      "recorded_text": "…",              // only when the model reworded `text`: the sentence from the trace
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
      "error": null                      // always null: failed tests are left out
    }]
  }],
  "warnings": []
}
```

Adding a field doesn't change `schema_version`; renaming or removing one does.

## Model-written text

With `ANTHROPIC_API_KEY` set (and no `--no-model`), one request goes to a Claude model (`--model` / `SHIPCASED_MODEL`, default `claude-sonnet-5-5`, assertrust's default judge model) through rig. Structured output: the JSON schema in `write::schema`. It is sent `write::SYSTEM` and a Markdown prompt: the pull request's title and description (cut at 6,000 characters), up to 40 commit messages (800 characters each), up to 80 changed files with their kind (`source`, `test`, …, from assertrust-git's classifier), then the guide as recorded: tests, titled sections by first step, step sentences, "you should see" lines. No screenshots, no diffs.

The answer is text keyed by number: `tests[{test, heading}]`, `sections[{first_step, heading}]`, `steps[{step, text}]`, plus `title`, `intro` and `release_note{title, body}`. Checked in code, not by the prompt:
- The test numbers, section first steps and step numbers must be exactly the recorded ones, in order, and every text non-empty. Otherwise the whole answer is dropped: the guide and the release note stay plain, with a warning.
- Each step sentence must be one line of at most 400 characters; every `**name**` in it must be in the recorded sentence, its "you should see" lines or its value; every `**name**` of the recorded sentence must still be in it (except a navigation, whose address may become "Open the app"); and a fill, type or select must keep the value. A sentence that fails keeps the recorded one (`recorded_text` is then absent), with a warning.
- The "you should see" lines are never rewritten.
- Plain prose only: a title, intro, test or section heading or release note holding `://`, `www.`, `mailto:`, `](`, `![`, `<` or an @mention throws the whole answer away; a step sentence holding one outside the names and value it recorded keeps its recorded sentence. So injected text in the pull request or commits can't put a link, an image or a ping into the guide or the comment.

A failed request (no network, bad key, timeout of 180 s, a refusal) is a warning, never a failed run. `--title` wins over the model's title.

The model is behind the `Writer` trait (`model.rs`); unit tests in `guide_command.rs` use a canned writer, so no test calls the network.

## Context

- Pull request: `--pr-title`, `--pr-body` / `--pr-body-file`; else `pull_request.title` / `.body` from `$GITHUB_EVENT_PATH`.
- Commits, read only when a model is asked (nothing else uses them): `--base` (and `--head`, default `HEAD`) → assertrust-git on `BASE...HEAD`: the commits HEAD adds since the merge-base (merges skipped), and the files changed since the merge-base. Without `--base`, the event's `pull_request.base.sha` / `.head.sha`. A bad `--base` is an error; an event range git can't read (a shallow checkout) is a warning.

## The release note

`release-note.md`, written by `guide` rather than a second command: it needs the same steps and the same model answer, so one run and one request give both. Ends with a pointer to the guide (`--guide-link`, default `guide.html`; the action passes the run's page, which lists the artifacts).
- With a model: `## {release_note.title}`, its body, the pointer.
- Without: `## {PR title, else the guide's title}`, the first prose paragraph of the description (HTML comments, headings, checklists and code fences skipped; cut at 600 characters), "What you can do:" with each test's heading, the pointer. It doesn't say it wasn't model-written (readers don't need to know); the pull request comment does.

## The GitHub Action

`action.yml` (composite) with three scripts in `action/`:
1. `binary.sh`: the `path` input, or a build from the action's own source: `cargo install --locked --path crates/shipcased`, cached with `actions/cache` under the runner's OS, image (`ImageOS`, as a build needs its image's glibc), architecture and a hash of the action's Cargo files and `.rs` sources. No release binaries exist yet (the repo is private); once they do, this becomes a download like assertrust's `action/run.sh`.
2. `run.sh`: `shipcased guide --trace … --out … --guide-link <run URL>` (and `--base-url` from the `base-url` input), the key from the `anthropic-api-key` input (shipcased trims it, so a secret pasted with a newline works); the release note goes to the job summary.
3. Two uploads (`actions/upload-artifact@v7`): the folder as `<artifact-name>`, and a copy of `guide.html` named `<artifact-name>.html` with `archive: false` so it opens in a browser (an unzipped artifact is named after its file, so a matrix needs distinct names).
4. `comment.sh`, on pull requests when `comment` is true: one comment starting with `<!-- shipcased:<artifact-name> -->`, found again by that marker and edited on later pushes, so each job of a matrix keeps its own. Every `@` in the note gets a zero-width space after it, so a name quoted from the pull request doesn't notify anyone. Its footer links both artifacts and, when `steps.json` has no `model`, says the text was written without one. Failing to comment (a fork's read-only token) is a notice, not a failure.

## Screenshot size

Playwright's screencast for the trace is scaled to fit 800×800 (`Screencast._startScreencast` in playwright-core 1.66), unless the page's first screencast client asks for a size. A video client does: with `video: { mode: 'on', size: <viewport> }` the trace's frames are full size (verified: 1280×720 frames for a 1280×720 viewport). The annotation scales by image width ÷ the frame's recorded width, so both work. The demo app records that way now; the test fixtures are still the 800×450 ones.

## Tests

`crates/shipcased/tests/guide.rs` runs the binary on real traces in `tests/fixtures/demo-results/` (about 400 KB, recorded from the demo app in a neutral temp folder so no machine paths leak) and snapshots `steps.json` and `guide.md` with insta. Traces without screenshots or without `test.trace`, and traces with a failed check, a retry, a secret field, markup in a value or no fixed viewport, are made by copying a fixture with an entry dropped or edited (`tests/common`). Unit tests cover selector descriptions, URL joining, title resolution and drawing. `guide_command.rs`'s tests run the whole command on the fixtures with a canned model: the prompt, the rewritten `guide.md` and `release-note.md` (insta), answers that change the steps (thrown away), step sentences that name things not in the run (kept recorded), and the commits and pull request read from an event file and a temp git repo. `tests/release_note.rs` covers the plain release note and a key with an unreachable model (`ANTHROPIC_BASE_URL` on a closed local port). The test harness clears `ANTHROPIC_API_KEY`, `GITHUB_EVENT_PATH` and the like, so a developer's key or CI's event never reaches a test.
