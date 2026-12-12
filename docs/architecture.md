# shipcased architecture

> Status: `shipcased guide` reads Playwright traces and the code changes since the last release (or in the pull request), and a model writes a guide with annotated screenshots and a release note, checked against the recorded steps and the commits. It needs a key; `--no-model` writes plain text with no key and no network. `action.yml` runs it on pull requests. `shipcased video` makes a narrated demo video from the same traces ("The video"). When the code changes the design, the same change updates this doc.

## Pipeline

```
trace.zip, or a test-results/ dir of them
   ▼
1. read      shipcased-trace::read_trace  → Run: calls, test.step titles, screencast frames
2. steps     shipcased-trace::steps       → the user's steps: sentence, target, frames to show
3. images    shipcased::annotate          → steps/NN.jpg with the target highlighted
4. context   shipcased::context, changes  → the pull request (flags or $GITHUB_EVENT_PATH); the range of commits, files, patches (assertrust-git)
5. write     shipcased::write + model     → the model's title, intro, headings, step sentences, release-note items; checked (skipped with --no-model)
6. render    shipcased::render            → guide.md, guide.html (images embedded), steps.json
             shipcased::release_note      → release-note.md
             shipcased::changes           → changes.json
```

Crates:
- `crates/shipcased-trace`: reading traces and picking steps. Knows nothing about output.
- `crates/shipcased`: the CLI (clap derive), image annotation, the model's text and rendering.
- `crates/shipcased-video`: the demo video (library): timeline, drawing, narration, encoding with ffmpeg. `shipcased video` (`video_command.rs`) calls it.

Reused from assertrust (github.com/BeyondFolder/assertrust, Apache-2.0), as a git dependency pinned to tag `v0.2.0`:
- `assertrust-ir` parses the test file that the trace embeds, to name the test exactly: its `describe` names and its name (see "Which test" below).
- `assertrust-git` reads the range's commits and changed files (`Repo::analyze` on `SINCE...HEAD`), lines added and removed per file (`Repo::diff_stats`), each file's patch cut to a byte budget (`Repo::patch`) and the last release tag (`Repo::latest_tag`).
- `assertrust-judge` (with its `llm` feature) is the model client: `ModelJudge::connect` picks the provider and model and reads the key, and its `Ask` trait sends a system prompt, a user prompt and a JSON schema and returns the JSON and the token usage. Tests implement `Ask` with a canned answer.
- Not yet: assertrust-ir does not record `test.step(...)` titles (it walks into the step callbacks but keeps no title), so a trace without the test runner's events (`test.trace`) gives steps with no titles. Recording step titles with their lines in assertrust-ir would let shipcased fill them in from the source.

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
- `changes.json`: the range, its commits and files, and the release note's items (below). Written whenever a model was asked, even if its answer wasn't used (then with no items); removed with `--no-model`, which doesn't read git.

`steps/` is cleared on each run. A step without a highlight and the "Result" image are the recorded frame as is; a highlighted step is re-encoded (JPEG quality 88). Exit code 0 on success, 2 on a tool error (no key without `--no-model`, no trace, unreadable zip, unwritable output, a `--since` git doesn't know). A trace that can't be read in a directory of several is skipped with a warning.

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

The model is required: `shipcased guide` checks the key of `--model`'s provider (`ANTHROPIC_API_KEY` for the default) before reading anything, and without one fails (exit 2) with a message naming the variable and saying why; a key with spaces or a line break around it fails the same way. `--no-model` skips the model and the code changes: plain text, no network.

One request goes to the model (`--model` / `SHIPCASED_MODEL`, `provider/model`, default `claude-sonnet-5-5`, assertrust's default judge model) through assertrust-judge's `Ask` (`model.rs` connects). Structured output: the JSON schema in `write::schema`. It is sent `write::SYSTEM` and a Markdown prompt: the pull request's title and description (cut at 6,000 characters), the code changes (below), then the guide as recorded: tests by number, titled sections by first step, step sentences, "you should see" lines. No screenshots.

The answer is text keyed by number: `tests[{test, heading}]`, `sections[{first_step, heading}]`, `steps[{step, text}]`, plus `title`, `intro` and `release_note{title, items[{text, commits, tests}]}`. Checked in code, not by the prompt:
- The test numbers, section first steps and step numbers must be exactly the recorded ones, in order, and every text non-empty. Otherwise the whole answer is dropped: the guide and the release note stay plain, with a warning.
- Each step sentence must be one line of at most 400 characters; every `**name**` in it must be in the recorded sentence, its "you should see" lines or its value; every `**name**` of the recorded sentence must still be in it (except a navigation, whose address may become "Open the app"); and a fill, type or select must keep the value. A sentence that fails keeps the recorded one (`recorded_text` is then absent), with a warning.
- The "you should see" lines are never rewritten.
- Plain prose only: a title, intro, test or section heading or release-note title holding `://`, `www.`, `mailto:`, `](`, `![`, `<` or an @mention throws the whole answer away; a release-note item holding one is dropped; a step sentence holding one outside the names and value it recorded keeps its recorded sentence. So injected text in the pull request, commits or patches can't put a link, an image or a ping into the guide or the comment.
- Release-note items (`changes::ground`): with commits in the range, an item must cite at least one, and every hash it cites (7+ hex characters) must be the prefix of exactly one commit of the range (merges included); with none read, it must cite none. Every test number it links must be one of the guide's. Its text must be non-empty prose. An item that fails is dropped with a warning (`release-note item N was left out: …`); the others are kept.

A failed request (no network, bad key, timeout of 180 s, a refusal) is a warning, never a failed run. `--title` wins over the model's title. The run prints the tokens used and, when the provider's prices are known, the cost.

The model is behind `assertrust_judge::Ask`; unit tests in `guide_command.rs` use a canned one, so no test calls the network.

## Code changes

`changes.rs`, only when a model is asked. The range is `SINCE...HEAD` (what HEAD adds since it split off from SINCE), read with assertrust-git:
- `SINCE`: `--since` (alias `--base`), else in a pull request the event's `pull_request.base.sha` (and `.head.sha` as the head, unless `--head`), else the newest tag reachable from the head (`Repo::latest_tag`, as `git describe --tags --abbrev=0`; when that tag is on the head itself, a release build, the newest one reachable from its first parent). `--head` defaults to `HEAD`.
- A `--since` git doesn't know (or a `--head` given with it) is an error. A range found on its own that can't be read (a shallow checkout) is a warning. No tag and no pull request is a warning, and the prompt says no code changes were read: the items then cite no commits.
- Collected: the commits (merges skipped by `Repo::analyze`, listed apart), the changed files since the merge-base with their kind (assertrust-git's classifier) and lines added and removed, and patches.
- Prompt limits: the newest 150 commits and 150 merges, 600 characters of each message, 300 files.
- Patches (`Repo::patch`, cut at a line end): 60 KB in all, 12 KB per file, in this order: source, other files (docs, HTML, CSS, config), tests, test support, CI and test config; reading stops when less than 400 bytes are left. Never read: files that look like secrets or env files (`.env`, `.env.*`, `*.env`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `*.asc`, `*.gpg`, `*.kdbx`, `*.tfvars`, `*.tfstate`, `.npmrc`, `.pypirc`, `.netrc`, `.htpasswd`, `.git-credentials`, `.dockercfg`, `id_rsa*`/`id_dsa*`/`id_ecdsa*`/`id_ed25519*`, names containing secret, credential, password, passwd, private_key), and as noise: binary files, lockfiles (`*.lock`, `package-lock.json`, `npm-shrinkwrap.json`, `pnpm-lock.yaml`, `bun.lockb`, `go.sum`, `packages.lock.json`), snapshots (`*.snap`, `__snapshots__/`, `*-snapshots/`), vendored code (`vendor/`, `third_party/`, `node_modules/`, …) and generated files (`*.min.js`, `*.min.css`, `*.map`, `*.generated.*`, `*.pb.go`, `*_pb2.py`, `*.g.dart`, `dist/`, `generated/`, `.next/`).
- In the patches sent, a line holding a private key, a token with a well-known prefix (`sk-`, `ghp_`, `github_pat_`, `glpat-`, `xox?-`, `AKIA`, `AIza`, `npm_`, …) of 20+ characters, or a word like password, secret, token, auth or api_key next to a 16+ character run of letters and digits, is replaced by `[line hidden: it looks like a key or token]`.
- One warning lists what the model wasn't given: patches cut short, left out for lack of room, noise, secret files, hidden lines.

### changes.json (`schema_version: 1`)

```jsonc
{
  "schema_version": 1,
  "model": "anthropic/claude-sonnet-5-5",  // null when the model's answer wasn't used
  "range": {                               // null when no range was read
    "since": "v0.1.0",                     // as given: the tag, the --since value, or the pull request's base SHA
    "from": "tag",                         // tag, flag or pull_request
    "base": "<sha>",                       // the merge-base the files are compared from
    "head": "<sha>"
  },
  "commits": [{ "sha": "<sha>", "subject": "Mark an invoice as paid", "merge": false }],  // oldest first, merges last
  "files": [{
    "path": "src/app.js", "status": "modified",   // added, modified, deleted, renamed
    "kind": "source",                              // test, test-support, gate, source, other
    "added": 12, "deleted": 3, "binary": false,
    "patch": "sent"      // sent, cut, budget (no room left), or never sent: secret, lockfile, generated, snapshot, vendored, binary
  }],
  "items": [{            // the release note's items that passed the checks, in order
    "text": "Mark an invoice as paid from the list, in one click.",
    "commits": ["<sha>"],                          // full SHAs; empty only when no commits were read
    "tests": [{ "test": 1, "heading": "Create, send and close an invoice", "trace": "invoices-…/trace.zip" }]  // guide tests that show it; empty: no walkthrough
  }]
}
```

Adding a field doesn't change `schema_version`; renaming or removing one does.

## Context

- Pull request: `--pr-title`, `--pr-body` / `--pr-body-file`; else `pull_request.title` / `.body` from `$GITHUB_EVENT_PATH`.

## The release note

`release-note.md`, written by `guide` rather than a second command: it needs the same steps and the same model answer, so one run and one request give both. Ends with a pointer to the guide (`--guide-link`, default `guide.html`; the action passes the run's page, which lists the artifacts).
- With a model: `## {release_note.title}`, "What changed since {since}:" (or "What changed:" in a pull request), then one bullet per kept item: its text, then "Walkthrough in the guide: “{test heading}”." (several: "Walkthroughs …") or "No walkthrough in the guide yet."; with no item kept, one bullet saying nothing users see changed. Then the pointer. Tests no item links aren't mentioned.
- Without: `## {PR title, else the guide's title}`, the first prose paragraph of the description (HTML comments, headings, checklists and code fences skipped; cut at 600 characters), "What you can do:" with each test's heading, the pointer. It doesn't say it wasn't model-written (readers don't need to know); the pull request comment does.

## The GitHub Action

`action.yml` (composite) with three scripts in `action/`:
1. `binary.sh`: the `path` input, or a build from the action's own source: `cargo install --locked --path crates/shipcased`, cached with `actions/cache` under the runner's OS, image (`ImageOS`, as a build needs its image's glibc), architecture and a hash of the action's Cargo files and `.rs` sources. No release binaries exist yet (the repo is private); once they do, this becomes a download like assertrust's `action/run.sh`.
2. `run.sh`: `shipcased guide --trace … --out … --guide-link <run URL>` (and `--base-url` from the `base-url` input), with the key from the `anthropic-api-key` input, whitespace removed so a secret pasted with a newline works. With `no-model: true`, `--no-model`. With no key: on a pull request from a fork (the event's head repository isn't this one) or Dependabot's, which get no secrets, `--no-model` and a notice; otherwise an error annotation naming `ANTHROPIC_API_KEY` and `no-model`, and the step fails (exit 2). The release note goes to the job summary.
3. Two uploads (`actions/upload-artifact@v7`): the folder as `<artifact-name>`, and a copy of `guide.html` named `<artifact-name>.html` with `archive: false` so it opens in a browser (an unzipped artifact is named after its file, so a matrix needs distinct names).
4. `comment.sh`, on pull requests when `comment` is true: one comment starting with `<!-- shipcased:<artifact-name> -->`, found again by that marker and edited on later pushes, so each job of a matrix keeps its own. Every `@` in the note gets a zero-width space after it, so a name quoted from the pull request doesn't notify anyone. Its footer links both artifacts and, when `steps.json` has no `model`, says the text was written without one. Failing to comment (a fork's read-only token) is a notice, not a failure.
5. With `video: true`: `actions/cache` restores the narration clips (`$RUNNER_TEMP/shipcased-speech`, a new key each run with the last one restored, so the cache follows the sentences), `video.sh` installs ffmpeg when missing (apt, brew or choco) and runs `shipcased video --guide <out>` into `$RUNNER_TEMP/<artifact-name>-video` with the `elevenlabs-api-key` input (whitespace removed; a notice without one), and that folder is uploaded as `<artifact-name>-video`.

## The video

`shipcased video --trace … [--guide <guide dir>] --out <dir>` → `demo.mp4`, `demo.vtt`, `poster.jpg`. In `crates/shipcased-video`:

```
traces ─ shipcased-trace (read_trace, steps; failed tests skipped as in guide)
   ▼
plan       lib.rs       → parts: title card, a card per test (2+ tests), a scene per step, end card;
                          per step the before and after pictures, target box and click point in
                          picture pixels, the changed region, the text (guide.rs: steps.json's)
speech     speech.rs    → a clip per part with text (ElevenLabs, cached), or none
timeline   timeline.rs  → scene starts and lengths; per step the camera, cursor, click, typing,
                          before→after swap, highlight (keyframes, cubic ease in and out)
render     draw.rs      → 1280×720 RGB frames, 30 fps, piped to ffmpeg with the narration WAV
           encode.rs    → demo.mp4, demo.vtt; poster.jpg is the title card
```

**Pictures.** A step's before picture is the last frame recorded before its input, its after picture the last one recorded after it and before the next step starts (`Step::frame_before`, `Step::frame_after` in shipcased-trace, the frames the guide picks from). A blank frame (one flat colour) is skipped; with only one of the two, both are it; a navigation shows only its after picture. Points and boxes are scaled by image width ÷ the frame's recorded width, as in the guide.

**Layout.** The page shows in a 1000×562 slot at the top (its shape is the camera's), on a dark background; under it a caption bar with the section heading (the guide's, else the `test.step` titles), "Step n of m" and the sentence (Inter Medium 34 px on up to two lines, else 29 px, else cut with "…"). Cards are the first screenshot blurred and darkened with the text centred (Inter Bold). The font is embedded (`fonts/`, SIL Open Font License, `fonts/OFL.txt`).

**A step scene.** Times from the scene's start:
- 0 to 0.8 s: the camera eases from where the last step left it to the target (`timeline::focus`: centred on it, zoomed until it fills 40% of the view along an axis, at most 1.8×, then moved to stay inside the picture; the whole page for a navigation), and the cursor eases from the last click to this one (the element's middle without a point). The target's box is drawn from 0.4 s.
- At 0.8 s: a click gets an expanding ring; a fill or type shows the text appearing left to right inside the field (the after picture left of a moving caret, the field's own colour right of it, so the placeholder doesn't show through; the caret stops where the typed text ends, found in the after picture), 60 ms a character, 0.4 to 1.2 s; a key press gets a key badge under the field.
- Then the before picture blends into the after one over 0.25 s. When the pixels that changed (brightness differs by more than 32 on a 3-pixel grid) reach outside the view, the camera eases out over 0.7 s to hold the target and the change, so a dialog that opens or a list that filters is seen.
- The scene lasts until 0.8 s after the animation ends, or the narration (which starts at 0.25 s) plus 0.45 s, whichever is longer. So pacing follows the narration, not the recording: a test's waits disappear and fast actions slow down.

Scenes blend into each other over 0.3 s. Lengths are whole frames, so captions and audio line up with the picture. Without narration, a scene's text gets 0.6 s plus 1 s per 15 characters.

**Text.** The title (`--title`, else the guide's, else the test's name for one test, else "Usage guide"), then the intro's first sentences up to about 120 characters (a long intro holds the video up; the rest usually lists the steps). Each test card says the test's heading, each step its sentence: Markdown removed (`**`, code marks, escapes). With `--guide`, `steps.json` is used only when it has the same tests and steps (action and selector) in the same order; otherwise a warning and the plain text.

**Narration.** `POST https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format=pcm_24000` with `xi-api-key` and `{text, model_id}` (raw 16-bit mono PCM, available on every plan, so no decoding; `ELEVENLABS_BASE_URL` overrides the host). Clips are cached as `<sha1 of voice name, model, format and text>.pcm`, written to a temporary name then renamed. The first failure (network, 401, quota) stops asking: the video is silent with captions and a warning. The audio track is the clips placed at their scenes' narration start, silence elsewhere, written as a WAV for ffmpeg; a silent video still has a (silent) AAC track.

**Encoding.** `ffmpeg -f rawvideo -pix_fmt rgb24 -s 1280x720 -r 30 -i - -i narration.wav -c:v libx264 -preset veryfast -crf 20 -pix_fmt yuv420p -profile:v high -level 4.0 -c:a aac -b:a 128k -ar 48000 -movflags +faststart`. ffmpeg is checked (`-version`) before anything is paid for. Once a scene's animation settles, its frame is sent again without being drawn; the page is drawn in bands of rows on up to eight threads. The demo's two tests (55 s of video) render in about 9 s, about half of it ffmpeg's.

## Screenshot size

Playwright's screencast for the trace is scaled to fit 800×800 (`Screencast._startScreencast` in playwright-core 1.66), unless the page's first screencast client asks for a size. A video client does: with `video: { mode: 'on', size: <viewport> }` the trace's frames are full size (verified: 1280×720 frames for a 1280×720 viewport). The annotation scales by image width ÷ the frame's recorded width, so both work. The demo app records that way now; the test fixtures are still the 800×450 ones.

## Tests

`crates/shipcased/tests/guide.rs` runs the binary on real traces in `tests/fixtures/demo-results/` (about 400 KB, recorded from the demo app in a neutral temp folder so no machine paths leak) and snapshots `steps.json` and `guide.md` with insta. Traces without screenshots or without `test.trace`, and traces with a failed check, a retry, a secret field, markup in a value or no fixed viewport, are made by copying a fixture with an entry dropped or edited (`tests/common`). Unit tests cover selector descriptions, URL joining, title resolution and drawing. `guide_command.rs`'s tests run the whole command on the fixtures and a throwaway git repository (fixed commit dates, so SHAs are stable) with a canned model: the prompt, the rewritten `guide.md`, `release-note.md` and `changes.json` (insta), answers that change the steps (thrown away), step sentences that name things not in the run (kept recorded), release-note items with unknown or out-of-range commits, unknown tests or links (dropped), the range from a tag, from a tag on the head, from the pull request event, from `--since`/`--base` and with none, and what of the patches is sent (lockfiles, generated files, snapshots and env files left out, a key-like line hidden, a big file cut). `tests/release_note.rs` covers the plain release note, the early failure without a key (and with another provider's model, or a key with a line break), and a key with an unreachable model (`ANTHROPIC_BASE_URL` on a closed local port). The integration tests run the binary outside any git repository, and the harness clears `ANTHROPIC_API_KEY`, `GITHUB_EVENT_PATH` and the like, so a developer's key, CI's event or this repository's history never reaches a test.

`crates/shipcased-video` has unit tests for the timeline (scene lengths follow the narration and start on frames, the cursor's path from click to click, the zoom always holding the target and staying inside the picture for targets everywhere and pictures of several shapes, the camera moving out to show a change, typing timing), the caption fitting, the speech cache (a canned voice), the WebVTT and WAV writers and reading a guide's `steps.json` (matching and not). `tests/render.rs` renders the demo's filter test from the fixture traces with a canned voice (a tone, 30 ms a character), checks the MP4 with ffprobe (H.264 yuv420p 1280×720, AAC, its length) and snapshots the captions; a voice that fails gives a silent video with a warning. They are skipped with a message when ffmpeg isn't installed (CI installs it). No test calls ElevenLabs.
