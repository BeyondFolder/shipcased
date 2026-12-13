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

Reused from assertrust (github.com/BeyondFolder/assertrust, Apache-2.0), as a git dependency pinned to commit `86b3e86` (`v0.2.0-1`, one commit after the `v0.2.0` tag):
- `assertrust-ir` parses the test file that the trace embeds, to name the test exactly: its `describe` names and its name (see "Which test" below).
- `assertrust-git` reads the range's commits and changed files (`Repo::analyze` on `SINCE...HEAD`; it also diffs each commit, which shipcased doesn't use, but the pinned version has no call that lists only the commits), lines added and removed per file (`Repo::diff_stats`), each file's patch cut to a byte budget (`Repo::patch`) and the last release tag (`Repo::latest_tag`).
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
- `frame-snapshot`: a DOM snapshot, with `callId`, `frameId`, `phase` (`before`, `action`, `after`; older versions name it in `snapshotName`, `before@call@12`) and `html`, a tree: a string is a text node, `["TAG", {attributes}, ...children]` an element, `[[n, i]]` node `i` (counted in post-order) of the snapshot `n` places earlier in the same frame, a subtree that didn't change. In a call's `before` or `action` snapshot, the element it acts on carries a `__playwright_target__` attribute (its value is the call id or empty). A field's value is in `__playwright_value_`; shipcased never reads it. shipcased keeps each snapshot's event line as read and parses it only when a call's target is looked up (and what it references); a lookup visits at most 200,000 nodes, as references can point at one subtree many times (a crafted trace of a few hundred bytes would otherwise take 2^n steps).
- Also `log`, `event`.

Events in `test.trace`: `before`/`after` with `callId`, `parentId`, `method` (`hook`, `fixture`, `pw:api`, `expect`, `test.step`), `title` (`Open the invoices page` for a step, `Click`, `Fill "980"`, `Expect "toBeVisible"`), `params.locator` as written in the test (`getByRole('button', { name: '+ New invoice' })`) and `params.expected`. **A library call and its runner call share the same `callId`** (1.64 and later; in 1.61 the library call names its runner call in `stepId`, e.g. `pw:api@40`, and its own `callId` is `call@21`), so walking `parentId` up from a call gives its `test.step` titles.

A library `before` can carry a `title` too: `locator.evaluate` first finds the element with a `waitForSelector` titled `Evaluate` (state `attached`), then runs the script on the element handle, a call the trace doesn't record (1.61 to 1.65).

`N-trace.stacks`: `{files: [...], stacks: [[callId, [[file index, line, column, function], …]], …]}`. With a loader that transpiles the test file without source maps (`NODE_OPTIONS=--import tsx`), every frame is on line 2, and so is the line in the context's `title`.

Screencast frames:
- `width`/`height` in the event are the viewport when the frame was recorded (1280×720); **the JPEGs are 800×450**. Playwright scales frames down. Points and boxes are scaled by image width ÷ the frame's `width`, so a context with no fixed viewport (`viewport: null`) or a `setViewportSize` still lines up.
- A frame is recorded only when the page changes: one run of the demo's create-invoice test (8 user actions, no `slowMo`) has 10 frames. The first one is a blank page.
- **The first frame after a call often shows only part of it.** In the demo's create-invoice run, `fill('980')` ran 1450.2 to 1458.7 ms; the next frame (`timestamp` 1474.6, painted about 1463) shows the Amount field focused but empty, and the one after it (1485.0) shows 980. The same in the filter test: after `fill('orbit')` (ended 2623.1), the frame at 2642.1 shows an empty focused field and the one at 2648.7 shows `orbit` and the filtered list. Playwright's trace viewer picks, for an action's "after" tab in screenshot mode, the frame whose `frameSwapWallTime` is closest to the after snapshot's `wallTime` (`SnapshotRenderer.closestScreenshot` in playwright-core 1.66); here that is the empty-field frame, so shipcased doesn't copy that rule.
- **A fast test can end before the screencast catches up.** In one run without `slowMo`, no frame arrived after the last click (the context closed first), and none after the last `fill`, so those steps could only show the page from before. The DOM snapshots do have the state, but rendering them needs a browser; not done. The demo app sets `launchOptions: { slowMo: 100 }`, and its fixtures are recorded with it.

Older versions: frames referenced by `sha1` under `resources/` instead of `file` (seen in 1.61), and the click point on `after` (not seen). 1.61's `input` event has the click `point` but no `box`, and none at all for typing. Real traces of three open-source apps recorded with 1.61, 1.64 and 1.65 were read; no fixture of them is in the repository (their licences and seed data), so these cases are tested on made-up events.

## Picking the steps

User steps are calls with these methods: `goto`, `goBack`, `click` (and `dispatchEvent('click')`), `dblclick`, `tap`, `hover`, `fill`, `type` / `pressSequentially`, `press` / `keyboardPress`, `selectOption`, `check`, `uncheck`, `setChecked`, `setInputFiles`. Everything else (fixtures, `newPage`, `waitFor…`, `page.evaluate`) is skipped. A passing `expect` with a selector and one of the expressions `to.be.visible`, `to.be.hidden`, `to.have.text`, `to.contain.text`, `to.have.count`, `to.have.value`, `to.be.checked`, `to.be.enabled`, `to.be.disabled` becomes a "You should see" line on the step before it; other checks are left out, and a line said twice under one step is kept once.

**Scripts.** The element lookups of `locator.evaluate` (a `waitForSelector` titled `Evaluate`) and `$eval` calls (`evalOnSelector`, `evalOnSelectorAll`) in a row make one step of action `script`, kept only when a screencast frame was recorded between the first of them and the next step (a script that only read the page changed nothing): "Use the **Name** field, the **Amount** field and the **Save** button. The recording doesn't show how: the test did this with a script." It shows the page as the script left it, with no mark. A model never rewords it.

**Folding.** After the steps are built, noise is folded into the step it belongs to, never dropped with what it did (`steps::fold`):
- the same address opened twice in a row (even from a fixture's page in another context) is one step;
- an action, then **Escape**, then the same action (a test retrying a menu that didn't open) is the action once;
- the same click (tap, double-click, key) twice in a row is one step, "…, then click it again"; the same text typed, option chosen or box ticked twice is one step;
- a key pressed in a field just typed into, or on the page (`keyboard.press`) right after typing, is said in the typing step: "Type “48.50” in the **Amount** field, then press **Tab**.", so an Enter that submits stays in the text; the step's picture is the page after the key. A key pressed in a field typed into next is said in that step: "Press **Ctrl+A (Cmd+A on a Mac)** in the field, then type “By region”.";
- text typed on the keyboard with no target (`keyboard.type`) right after a click goes into the click's step: "Click the **Name** field, then type “Sam”."
- a key pressed with no target after a `focus` call names the focused element: "Press **Enter** on the button in the **Ana** row."

Hooks and fixtures (`Before Hooks`, `beforeEach`) give no section title: their steps are steps without a heading.

**Which tests.** The guide and the video read traces with the same function (`shipcased_trace::passing_runs`), so they have the same tests: a trace that can't be read, a failed test (below) and a test with no user steps (an API-only test) are left out, each with a warning.

**Failed tests and retries.** A test is failed when its `test.trace` has an `error` event: the test's own error, which the runner records for every way a test fails (a call or `expect` that threw out of the test, a soft `expect`, a timeout, a hook; `testInfo._failWithError`, read in playwright 1.57 and 1.66). An `error` on a call's `after` only says that call threw: a test can catch it (Cal.com's login fixture waits 2 s for a response in a `try`) and still pass, so such a call is not a failure; it is not a step either, as it did nothing. Without `test.trace` there is no telling, so a call with an `error` (an `expect` included) fails the test. A failed test is left out with a warning (`steps.json` `warnings`), so a broken flow never reads as working; when every test failed, there is no guide (exit 2). Playwright writes a retry to `<test folder>-retryN/`; of each test folder only the highest attempt is read.

**Secrets.** What is typed (`fill`, `type`) into a field whose selector, locator, or name on the page (its label or `aria-label`, placeholder, title or text, from the DOM snapshot), split into words, mentions a password, passcode, passphrase, secret, token, API key, card number, credit card, security code, one-time code, private key, or the words OTP, PIN, CVV, CVC, SSN, IBAN, MFA, 2FA (`type=password` included), or whose recorded element is an `input` of type `password`, is left out: `value` is `null`, the sentence reads "Fill in the **Password** field.", and an `expect` of that field's text or value gives no line. Typing with no target (`keyboard.type`) is checked against the element the step before acted on (a click, a fill, a key pressed in it) or a `focus` call since chose: in a secret field it reads "Fill in the field." and isn't folded into the click. A value typed into another field is kept everywhere, the model's prompt included (README: "What the guide shows of your test data").

**Addresses** (`url.rs`) are printed by their shape everywhere, `steps.json`'s `value` included: the origin (only when the address starts with a scheme: `/login?next=https://…` is a path) without a user or password, the path without its query string, fragment or `;param=` path parameters, a segment that looks like an id or a token (tested percent-decoded) as `…` (6+ digits, a UUID, 8+ hex characters with digits and letters, 12+ letters and digits with 2+ of each, `prefix_` and 14+ random characters, 20+ token characters with a digit), and every segment after one naming a secret link (`invit…`, `verif…`, `confirm`, `reset`, `token`, `magic`, `activat…`, `unsubscribe`, `recover`, `passwordless`, `otp`) as `…`. Addresses inside typed text, checked text and names are shaped the same way.

**Which frame shows a step.** Frames are placed by their position in the event file, which is the order things happened. The guide and the video also look at them (`looks.rs`, in `passing_runs`): each frame as a 160×90 grey thumbnail, compared with the frames around it by mean brightness difference (0 to 255), with no image recognition. A frame is *still* when no frame of the next 200 ms differs from it by more than 1, *settled* when not by more than 0.5 (a dialog or form fading in over 300 ms changes by 0.3 to 10 a frame; a caret, a spinner or a loading skeleton's shimmer by under 0.3); a frame 40 or more apart from the one before it is a new page, which ends the old one as it was. Real traces showed why (Cal.com, Playwright 1.57, `slowMo` 30 to 250): Playwright acts as soon as an element exists, so a test types into a dialog while it is still fading in, and the screencast can stall for 100 to 250 ms, so the list a test checked and then clicked in shows only after the click.
- A click (`click`, `dblclick`, `tap`) is shown **before** it lands: the last frame recorded before its `input` event, so the target is still on screen. When that frame is stale, the first frame after the click is used instead (`steps::caught_up`): a check or wait passed after the frame and before the click (the test saw more than it shows), the next frame differs from it and came within 50 ms of the click's end, and the page changes again within a second after it (the click's own effect came later; a page that was only idle sends no frame until the click changes it). The step before the click then shows that frame too.
- Everything else (navigate, fill, select, check, press, hover, upload) is shown **after** it settled: the last frame that isn't blank recorded after its `input` event and before the user's next step (any kind, same context) acts, that is before its input (a click waits there for its element while the page goes on loading). So in a form, each field's step shows the form filled up to that field, with that field highlighted, and the later fields still empty. When that frame isn't still (a dialog fading in), the change is followed to the first settled frame: for typing, through later typing up to the next step that isn't typing (the later fields may show filled, as the dialog was still appearing), else up to the next step; never past a scroll (moving one thumbnail up or down makes it match the other: the box would no longer fit) or a new page, nor for more than a second; without a settled frame, the last one reached. Typing whose change was followed, or whose frame before caught the page mid-change (the frames on both sides of it, within 200 ms, differ from it by more than 1), shows the after frame as its before frame too: the page before it didn't show the field yet. When no frame falls in between (a fast test filled several fields within one repaint, or ended first), the step shows the last frame before its input, still with the highlight: the page from just before, never a later frame that shows the next steps. `slowMo: 100` gives every step of the demo its own frame.
- A blank frame (one flat colour) is skipped for the next candidate.
- A step with a box whose picture shows flat page inside the box (the screencast painted before the element appeared, so the box would mark nothing: `annotate::shows_element`, brightness range under 24) takes the step's other frame (after for a click, before for the rest) when that one shows the element; never a later frame.
- After a test's last step, the last frame is added as "Result" when it differs from the last step's picture.

**The highlight.** The page is dimmed outside the element's box, and an orange box (with a thin white outline) is drawn around it. A click with a point but no box (1.61) gets an orange arrow pointing up at the point, its tip 12 pixels below it (down from above near the bottom edge), so the label the click landed on stays readable. Typing with no box or point, into a field inside the element the step before clicked (its selector extends the click's), takes that click's point. The intro says which of these marks the guide draws, and that a step without one shows the page as it was.

**Which test.** The trace's title is split into file, line and names. When the trace embeds the test file (`src/`), it is parsed with assertrust-ir and the test starting on that line gives its `describe` names and name, so a name containing ` › ` stays whole. `steps.json` says which source was used (`"from": "source"` or `"title"`). When every call stack in the trace is on one line (3 or more frames; a transpiling loader), the title's line is not trusted: the test is found in the source by its names (its real line then), or the line is left out (`null`).

## The sentences

Built from the internal selector and the element the trace's DOM snapshot marks (`snapshot.rs`), without a model. Names and values are escaped for Markdown (`\*`, `\<`, `\[`, …) so they show as typed in `guide.md`, and `guide.html` reads those escapes back. Titles, the intro and headings are plain text, escaped when rendered.
- `internal:role=button[name="Save"i]` → "the **Save** button"; roles map to plain nouns (`textbox` → field, `combobox` → dropdown, `status` → status message). Typing is always into a "field", whatever the role.
- `internal:label="Customer"` → "the **Customer** field" for a fill, "checkbox" for a check, "dropdown" for a select. A trailing `*` (required) is dropped.
- Only the last part of a chain (`a >> b`) is described; with no name, the closest named part before it says where: "the button in the **Ana** row". `internal:has-text` filters are kept in checks: "There is one row with “Paid” on screen."
- The element (`Element`: tag, role, label, text up to 60 characters, placeholder, title, alt; never the value) names what the selector doesn't: a test id, a CSS selector, a regex with wildcards, a role without a name. Its name is its `aria-label`, the text of its `aria-labelledby`, its `<label>` (around it or `for` it), its text when the text names it (buttons, links, tabs, options, menu items, headings: not rows or cells, whose text is content; a trailing shortcut such as "Ctrl ⏎" dropped), its placeholder, title or alt. Its noun comes from its role or tag (`button`, `a` → link, `input` → field, checkbox, file picker, `svg` → icon, …). In a check of text or value, the element's text isn't its name (it is what is checked).
- Without an element, a regex reads as the text it matches, `…` for wildcards: `/^Welcome to .+ space$/` → "Welcome to … space", `/Juniper Design Co\./` → "Juniper Design Co."; a test id becomes words and the noun it ends with: `photo-upload-dialog-button` → "the **photo upload dialog** button"; a CSS selector is never printed: "the highlighted field" when the picture marks it, else "the field".
- A name loses the ids in it (`url::without_ids`): "Region 1765432109876" → "Region"; a name that is only an id ("9a8b7c6d5e") is no name. A field whose name is the text typed into it is unnamed.
- Checks: `to.be.hidden` (or a negated `to.be.visible`) reads "is no longer shown" only for an element acted on or shown before, else "is not shown"; an empty expected text reads "is empty"; counts read "There is one row with “Paid” on screen.", "There are 3 rows on screen.", "The **Pay** button is shown twice."
- An address opened: with `--base-url`, its origin replaces the recorded one ("Open **https://app.example.com/invoices**."). Without, a local one (`localhost`, `*.localhost`, `*.local`, `127.*`, `[::1]`, `0.0.0.0`, `10.*`, `172.16–31.*`, `192.168.*`, `169.254.*`) is left out: "Open the app." for `/`, "Open the **/invoices** page." otherwise. Its path is shaped (see "Addresses" above); `value` keeps the recorded origin with the shaped path.
- Clearing a field (`fill('')`) reads "Clear the **Customer** field."; a key reads as a reader presses it (`ControlOrMeta+a` → "Ctrl+A (Cmd+A on a Mac)"); an upload with no target reads "Upload **budget.json**."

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
      "action": "click",                 // navigate, go_back, click, double_click, tap, hover, fill, type, press, select, check, uncheck, upload, script
      "group": ["Start a new invoice"],  // test.step titles, outermost first
      "text": "Click the **+ New invoice** button.",   // Markdown
      "locator": "getByRole('button', { name: '+ New invoice' })",  // as written; null without test.trace
      "selector": "internal:role=button[name=\"+ New invoice\"i]",
      "value": null,                     // typed text, chosen option, key, file names, URL (its shape: no query, ids and tokens as …)
      "start_ms": 114.2, "duration_ms": 27.9,   // since the run's first call
      "point": { "x": 1175.13, "y": 46.14 },    // CSS pixels, or null; for typing with no box, the opening click's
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
- Plain prose only (`shipcased_trace::markup`, the check the video's spoken lines use too): a title, intro, test or section heading or release-note title holding `://`, `www.`, `mailto:`, `](`, `![`, `<`, an @mention or a GitHub reference (`#123`, `GH-123`, `owner/repo#123`, which GitHub links, and which add a "mentioned this" event to another repository's issue) throws the whole answer away; a release-note item holding one is dropped; a step sentence holding one outside the names and value it recorded keeps its recorded sentence. So injected text in the pull request, commits or patches can't put a link, an image or a ping into the guide or the comment.
- Release-note items (`changes::ground`): with commits in the range, an item must cite at least one, and every hash it cites (7+ hex characters) must be the prefix of exactly one commit of the range (merges included); with none read, it must cite none. Every test number it links must be one of the guide's. Its text must be non-empty prose; it is cut to its first sentence (up to a `.`, `!` or `?` followed by a space and a capital), which must have at most 20 words (the prompt asks for 15). An item that fails is dropped with a warning (`release-note item N was left out: …`); the others are kept.

A failed request (no network, bad key, timeout of 180 s, a refusal) is a warning, never a failed run. `--title` wins over the model's title. The run prints the tokens used and, when the provider's prices are known, the cost, also when the answer was thrown away. A guide of more than `--max-model-steps` (200) steps isn't sent: the answer (one sentence per step) wouldn't fit assertrust's 16,000-token cap, so it would be cut off, paid for and thrown away; a warning says so and the text is the plain one.

The model is behind `assertrust_judge::Ask`; unit tests in `guide_command.rs` use a canned one, so no test calls the network.

## Code changes

`changes.rs`, only when a model is asked. The range is `SINCE...HEAD` (what HEAD adds since it split off from SINCE), read with assertrust-git:
- `SINCE`: `--since` (alias `--base`), else in a pull request the event's `pull_request.base.sha` (and `.head.sha` as the head, unless `--head`), else the newest tag reachable from the head (`Repo::latest_tag`, as `git describe --tags --abbrev=0`; when that tag is on the head itself, a release build, the newest one reachable from its first parent). `--head` defaults to `HEAD`.
- A `--since` git doesn't know (or a `--head` given with it) is an error. A range found on its own that can't be read (a shallow checkout) is a warning. No tag and no pull request is a warning, and the prompt says no code changes were read: the items then cite no commits.
- Collected: the commits (merges skipped by `Repo::analyze`, listed apart), the changed files since the merge-base with their kind (assertrust-git's classifier) and lines added and removed, and patches.
- Prompt limits: the newest 150 commits and 150 merges, 600 characters of each message, 300 files.
- Patches (`Repo::patch`, cut at a line end): 60 KB in all, 12 KB per file, in this order: source, other files (docs, HTML, CSS, config), tests, test support, CI and test config; reading stops when less than 400 bytes are left. Never read: files that look like secrets or env files (`.env`, `.env.*`, `*.env`, `*.pem`, `*.key`, `*.p12`, `*.pfx`, `*.jks`, `*.keystore`, `*.asc`, `*.gpg`, `*.kdbx`, `*.tfvars`, `*.tfstate`, `.npmrc`, `.pypirc`, `.netrc`, `.htpasswd`, `.git-credentials`, `.dockercfg`, `id_rsa*`/`id_dsa*`/`id_ecdsa*`/`id_ed25519*`, names containing secret, credential, password, passwd, private_key), and as noise: binary files, lockfiles (`*.lock`, `package-lock.json`, `npm-shrinkwrap.json`, `pnpm-lock.yaml`, `bun.lockb`, `go.sum`, `packages.lock.json`), snapshots (`*.snap`, `__snapshots__/`, `*-snapshots/`), vendored code (`vendor/`, `third_party/`, `node_modules/`, …) and generated files (`*.min.js`, `*.min.css`, `*.map`, `*.generated.*`, `*.pb.go`, `*_pb2.py`, `*.g.dart`, `dist/`, `generated/`, `.next/`).
- In the patches sent, every line of a private key (from a `-----BEGIN … KEY` line to its `-----END … KEY` line), a line with a password in an address (`scheme://user:pass@`), a line of 40+ base64 characters alone (quotes and a trailing comma aside), and a line holding a private key's header, a token with a well-known prefix (`sk-`, `ghp_`, `github_pat_`, `glpat-`, `xox?-`, `AKIA`, `AIza`, `npm_`, …) of 20+ characters, or a word like password, secret, token, auth or api_key next to a 16+ character run of letters and digits, is replaced by `[line hidden: it looks like a key or token]`.
- One warning lists what the model wasn't given: patches cut short, left out for lack of room, noise, secret files, hidden lines (and that only those shapes are found).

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
- With a model: `## {release_note.title}`, "What changed since {since}:" (or "What changed:" in a pull request), then one bullet per kept item: its sentence, then, when it links a test, " [See how]({guide link}#step-{n})" with the first step of the first test it links (the `step-N` anchors of `guide.html`; a `--guide-link` that isn't an `.html` page, such as the action's run page, or that already has a `#`, is linked as given), then, only with `--commits`, the commits it cites, short (7 characters, bare so GitHub links them in a comment): " (commit 1a2b3c4)", " (commits 1a2b3c4, 5d6e7f8)", nothing when no commits were read. By default the note has no commit hashes, so it can go to customers as written; `changes.json` records each item's commits either way, and the checks on them are the same; with no item kept, one bullet saying nothing users see changed. Then the pointer. Tests no item links aren't mentioned.
- Without: `## {PR title, else the guide's title}`, the first prose paragraph of the description (HTML comments, headings, checklists and code fences skipped; cut at 600 characters; left out when it isn't plain prose by the check above, since it is copied as written into the job summary and the comment), "What you can do:" with each test's heading, the pointer. It doesn't say it wasn't model-written (readers don't need to know); the pull request comment does.

## The GitHub Action

`action.yml` (composite) with three scripts in `action/`:
1. `binary.sh`: the `path` input; at the tag of its version (`@v0.1.0`), the prebuilt binary for the runner from `shipcased.tech/dl/<version>/`, checked against `SHA256SUMS` there; otherwise (or when there's none) a build from the action's own source: `cargo install --locked --path crates/shipcased`, cached with `actions/cache` under the runner's OS, image (`ImageOS`, as a build needs its image's glibc), architecture and a hash of the action's Cargo files and `.rs` sources.
2. `run.sh`: `shipcased guide --trace … --out … --guide-link <run URL> --commits` (the note goes to reviewers in the pull request comment, where the commits help; and `--base-url` from the `base-url` input), with the key from the `anthropic-api-key` input, whitespace removed so a secret pasted with a newline works. With `no-model: true`, `--no-model`. With no key: on a pull request from a fork (the event's head repository isn't this one) or Dependabot's, which get no secrets, `--no-model` and a notice; otherwise an error annotation naming `ANTHROPIC_API_KEY` and `no-model`, and the step fails (exit 2). The release note goes to the job summary.
3. Two uploads (`actions/upload-artifact@v7`): the folder as `<artifact-name>`, and a copy of `guide.html` named `<artifact-name>.html` with `archive: false` so it opens in a browser (an unzipped artifact is named after its file, so a matrix needs distinct names).
4. With `video: true`: `actions/cache/restore` restores the narration clips (`$RUNNER_TEMP/shipcased-speech`, keyed `shipcased-speech-<artifact-name>-<run>`, the last one of the same artifact name restored, so each job of a matrix keeps its own and the cache follows the sentences), `video.sh` installs ffmpeg when missing (apt, brew or choco) and runs `shipcased video --guide <out>` into `$RUNNER_TEMP/<artifact-name>-video` with the `elevenlabs-api-key` input (whitespace removed; a notice without one), the `pace` input, the `max-narration-chars` input, and the `anthropic-api-key` and `model` inputs for the spoken lines (`--no-model` without a key or with `no-model`); `actions/cache/save` then saves the clips with `if: always()`, so what was paid for is kept even when the video or a later step fails; and that folder is uploaded as `<artifact-name>-video`.
5. `comment.sh`, last, on pull requests when `comment` is true and the guide was written (even if the video failed: `!cancelled() && steps.run.outcome == 'success'`): one comment starting with `<!-- shipcased:<artifact-name> -->`, found again by that marker and edited on later pushes, so each job of a matrix keeps its own. Only a comment written by `github-actions[bot]` or by the token's own user (`gh api user`, which the default token can't call) is edited: anyone can post one starting with the marker. Every `@` in the note gets a zero-width space after it, so a name quoted from the pull request doesn't notify anyone. Its footer links both artifacts, the video artifact when one was uploaded (`VIDEO_URL`), and, when `steps.json` has no `model`, says the text was written without one: for want of a key (`anthropic-api-key` is empty) or, with a key, because the model couldn't be used this time. Failing to comment (a fork's read-only token) is a notice, not a failure.

## The video

`shipcased video --trace … [--guide <guide dir>] [--pace brisk|steady] --out <dir>` → `demo.mp4`, `demo.vtt`, `demo.json`, `poster.jpg`. In `crates/shipcased-video`. Why the default pace is what it is (length, seconds per step, words per line, with sources): [`docs/video.md`](video.md).

```
traces ─ shipcased-trace (read_trace, steps; failed tests skipped as in guide)
   ▼
plan       lib.rs       → parts: title card, a card per test (2+ tests), a scene per step, end card;
                          per step the before and after pictures, target box and click point in
                          picture pixels, the changed region, the text (guide.rs: steps.json's);
                          the sections (lines.rs)
lines      lib.rs, lines.rs → what is said, each over one or more scenes: brisk, a line per
                          section (the model's, spoken.rs in the binary, checked; else its title);
                          steady, every card and step
speech     speech.rs    → a clip per line (ElevenLabs, cached), silence trimmed, or none
timeline   timeline.rs  → scene starts and lengths; per step the camera, cursor, click, typing,
                          before→after swap, highlight (keyframes, cubic ease in and out)
render     draw.rs      → 1280×720 RGB frames, 30 fps, piped to ffmpeg with the narration WAV
           encode.rs    → demo.mp4, demo.vtt; poster.jpg is the title card
                lib.rs       → demo.json: the timeline's section and step times
```

**Pictures.** They are kept as recorded (JPEG or PNG bytes) and decoded when drawn, the last four kept decoded (a scene draws two; the next often reuses one): a long suite has a thousand pictures, 2.7 MB each decoded at 1280×720. A step's before and after pictures are the frames the guide picks from (`Step::frame_before`, `Step::frame_after` in shipcased-trace; "Which frame shows a step"): before, the last frame recorded before its input (or the frame a lagging screencast caught up in); after, the page as the step left it once settled. A blank frame (one flat colour) is skipped; with only one of the two, both are it; a navigation shows only its after picture, and when that one is blank, the guide's next frame for it. A fill or type whose after picture shows no change inside the field's box (the screencast painted late, so it still shows the old text) uses the before picture for both, with no typing drawn: the same honesty as the guide's "the page from just before". Points and boxes are scaled by image width ÷ the frame's recorded width, as in the guide.

**Layout.** The page shows in a 1000×562 slot at the top (its shape is the camera's), on a dark background; under it a caption bar with the section heading (the guide's, else the `test.step` titles), "Step n of m" and the sentence (Inter Medium 34 px on up to two lines, else 29 px, else cut with "…"). Cards are the first screenshot blurred and darkened with the text centred (Inter Bold). The font is embedded (`fonts/`, SIL Open Font License, `fonts/OFL.txt`).

**Pace.** `timeline::Timing` holds every duration below; `BRISK` (the default) and `STEADY` (the earlier video) are the two sets. Brisk: cursor and camera move in 0.45 s, typing 25 ms a character (0.2 to 0.6 s), the click's box goes 0.15 s after the page reacts, the result holds 0.35 s, a step's caption stays at least 0.3 s plus 1 s per 40 characters, cards last at least 1.6 s (title), 1.2 s (test) and 1.5 s (end), and the title card has no intro. Steady's numbers are the ones given below.

**A step scene.** Times from the scene's start, at the steady pace:
- 0 to 0.8 s: the camera eases from where the last step left it to the target (`timeline::focus`: centred on it, zoomed until it fills 40% of the view along an axis, at most 1.8×, then moved to stay inside the picture; the whole page for a navigation), and the cursor eases from the last click to this one (the element's middle without a point). The target's box is drawn from 0.4 s.
- At 0.8 s: a click gets an expanding ring; a fill or type shows the text appearing left to right inside the field (the after picture left of a moving caret, the field's own colour right of it, so the placeholder doesn't show through; the caret stops where the typed text ends, found in the after picture), 60 ms a character, 0.4 to 1.2 s; a key press gets a key badge under the field.
- Then the before picture blends into the after one over 0.25 s. When the pixels that changed (brightness differs by more than 32 on a 3-pixel grid) reach outside the view, the camera eases out over 0.7 s to hold the target and the change, so a dialog that opens or a list that filters is seen.
- The scene lasts until 0.8 s after the animation ends. A line said over scenes (one at the steady pace; a section's steps at the brisk pace) starts 0.25 s into its first scene, and when it plus 0.45 s is longer than its scenes, they share the difference evenly. So pacing follows the narration, not the recording: a test's waits disappear.

Scenes blend into each other over 0.3 s. Lengths are whole frames, so captions and audio line up with the picture. Without narration, a line gets 0.6 s plus 1 s per 15 characters (brisk: 0.4 s plus 1 s per 18).

**Sections.** A section is a `test.step`: consecutive steps with the same group, however many. Steps no `test.step` covers are split into even runs of up to three (seven are 3, 2 and 2). At the brisk pace each section is said as one line over its steps: the model's (below), else the section's heading (the guide's, else the `test.step` title), else, for an untitled run, each step's sentence on its own. `demo.vtt` has one cue per line, over the scenes it covers; the caption bar still shows each step's sentence and its section.

**`demo.json`.** When each section and step plays, for a page that follows the video (marks the step playing, seeks to one): written from the scenes the video is drawn from, not worked out again. Seconds from the start, to the millisecond. `{schema_version: 1, duration, tests, sections, steps}`; a test is `{heading, start, end}`, from its card (with two tests or more, else its first step) to its last step's end; a section is `{test, title, start, end, line}` (`test`: the test's index in the video, from 0; `title`: its heading, `null` for an untitled run; `line`: what is said, or silent captioned, over the whole section, `null` when its steps are said one by one, as in an untitled run or at the steady pace, unless it has only one); a step is `{number, test, section, start, end, caption}` (`number` as in `steps.json`, counted across tests; `section`: its index in `sections`; `caption`: the sentence the caption bar shows). A section runs from its first step scene's start to its last one's end, so the cards are outside every section.

**Spoken lines.** With `--guide`, the brisk pace and the model's key (`--model`, as for `guide`; `--no-model` turns it off), `spoken.rs` asks the model once for a line per section: it sees the title, each test's name, each section's heading, step sentences, "you should see" lines and a word budget (4 plus 2 per step, at most 15), and is told to say what the viewer gets, not which field is clicked. `lines::check` checks the answer like the guide's: keyed by the section's first step number; a line for a section the video doesn't have, or two for one, throws the whole answer away; a line that is empty, over 20 words, fails the guide's plain-prose check, or holds Markdown, `#`, `|` or `>` falls back to the title. Answers are cached next to the clips (`<sha1 of model, system prompt and the sections as recorded>.lines.json`: each section's test name, `test.step` title, plain step sentences and checks from the trace, not the guide's wording, which its model writes anew on each run), so a rerun of unchanged tests says the same words and the clips come from the cache. The title, the test names and (steady) the step sentences come from the guide, so their clips may be bought again. Cache files are written to a temporary name of their own, then renamed, so two runs sharing a cache never mix their bytes. No key: a note, and the titles are said.

**Text.** The title (`--title`, else the guide's, else the test's name for one test, else "Usage guide"), then, at the steady pace only, the intro's first sentences up to about 120 characters (a long intro holds the video up; the rest usually lists the steps). Each test card says the test's heading, each step its sentence: Markdown removed (`**`, code marks, escapes). With `--guide`, `steps.json` is used only when it has the same tests and steps (action and selector) in the same order; otherwise a warning and the plain text.

**Narration.** What is said is the line without icons that stand alone in a label (`+`, `×`, `→`, `✓`, `#`, …: "+ New invoice" is read "plus New invoice" otherwise); a symbol that is part of a word or number ("+33 6 …") stays. `POST https://api.elevenlabs.io/v1/text-to-speech/{voice}?output_format=pcm_24000` with `xi-api-key` and `{text, model_id}` (raw 16-bit mono PCM, available on every plan, so no decoding; `ELEVENLABS_BASE_URL` overrides the host). Clips are cached as `<sha1 of voice name, model, format and text>.pcm`, written to a temporary name of their own then renamed. `--max-narration-chars` (default 5,000) caps the characters said, cached clips included: the line that would pass it and the rest are silent, captioned and paced for reading, with a warning. The first failure (network, 401, quota) stops asking: the video is silent with captions and a warning. Each clip's silence before and after the words (ElevenLabs leaves about 0.25 s each side) is trimmed to 60 ms, so the pauses between lines are the timeline's. The default model is `eleven_v4` and the voice "Chris" (`docs/video.md`). The audio track is the clips placed at their scenes' narration start, silence elsewhere, written as a WAV for ffmpeg; a silent video still has a (silent) AAC track.

**Encoding.** `ffmpeg -f rawvideo -pix_fmt rgb24 -s 1280x720 -r 30 -i - -i narration.wav -c:v libx264 -preset veryfast -crf 20 -pix_fmt yuv420p -profile:v high -level 4.0 -c:a aac -b:a 128k -ar 48000 -movflags +faststart`. ffmpeg is checked (`-encoders` lists `libx264` and an AAC encoder) before anything is paid for. Its error output is read on a thread as it runs, so a full pipe never blocks it; an encoder dropped before it finished (an error while rendering) is stopped, waited for, and its unfinished `demo.mp4` removed. Once a scene's animation settles, its frame is sent again without being drawn; the page is drawn in bands of rows on up to eight threads. The demo's two tests (36 s of video at the brisk pace; the first video, steady, was 55 s) render in about 8 s, about half of it ffmpeg's.

## Screenshot size

Playwright's screencast for the trace is scaled to fit 800×800 (`Screencast._startScreencast` in playwright-core 1.66), unless the page's first screencast client asks for a size. A video client does: with `video: { mode: 'on', size: <viewport> }` the trace's frames are full size (verified: 1280×720 frames for a 1280×720 viewport). The annotation scales by image width ÷ the frame's recorded width, so both work. The demo app records that way now; the test fixtures are still the 800×450 ones.

## Tests

`crates/shipcased/tests/guide.rs` runs the binary on real traces in `tests/fixtures/demo-results/` (about 400 KB, recorded from the demo app in a neutral temp folder so no machine paths leak) and snapshots `steps.json` and `guide.md` with insta. Traces without screenshots or without `test.trace`, and traces with a failed check, a retry, a secret field, markup in a value or no fixed viewport, are made by copying a fixture with an entry dropped or edited (`tests/common`). Unit tests cover selector descriptions, URL joining and shaping, title resolution, drawing, and, on made-up trace events, what real traces of other apps showed (shipcased-site `docs/real-trace-findings.md`): runner calls found by `stepId`, hooks without titles, the DOM snapshot's target (references to earlier snapshots followed), scripts, folding, checks, test ids, CSS selectors and regexes named from the element, the arrow for a point without a box, and the intro's marks. `guide_command.rs`'s tests run the whole command on the fixtures and a throwaway git repository (fixed commit dates, so SHAs are stable) with a canned model: the prompt, the rewritten `guide.md`, `release-note.md` and `changes.json` (insta), answers that change the steps (thrown away), step sentences that name things not in the run (kept recorded), release-note items with unknown or out-of-range commits, unknown tests or links (dropped), the range from a tag, from a tag on the head, from the pull request event, from `--since`/`--base` and with none, and what of the patches is sent (lockfiles, generated files, snapshots and env files left out, a key-like line hidden, a big file cut). `tests/release_note.rs` covers the plain release note, the early failure without a key (and with another provider's model, or a key with a line break), and a key with an unreachable model (`ANTHROPIC_BASE_URL` on a closed local port). `tests/action.rs` runs `action/comment.sh` with a stand-in for `gh` (which comment it edits, what its footer says). The integration tests run the binary outside any git repository, and the harness clears `ANTHROPIC_API_KEY`, `GITHUB_EVENT_PATH` and the like, so a developer's key, CI's event or this repository's history never reaches a test.

`crates/shipcased-video` has unit tests for the timeline (scene lengths follow the narration and start on frames, a line covering a section's scenes and stretching them evenly, brisk typing faster and holding shorter, a step lasting as long as its caption needs, the cursor's path from click to click, the zoom always holding the target and staying inside the picture for targets everywhere and pictures of several shapes, the camera moving out to show a change, typing timing), the sections (test steps whole, untitled runs of up to three), the spoken-line checks (by section, an added section throws the answer away, a long or marked-up line falls back), trimming a clip's silence, the caption fitting, the speech cache (a canned voice), the WebVTT and WAV writers and reading a guide's `steps.json` (matching and not). `tests/render.rs` renders the demo's filter test from the fixture traces with a canned voice (a tone, 30 ms a character), checks the MP4 with ffprobe (H.264 yuv420p 1280×720, AAC, its length) and snapshots the captions at both paces (brisk shorter than steady) and the brisk `demo.json`; a canned writer's lines are said by section, and one that adds a section is not used; a voice that fails gives a silent video with a warning. `spoken.rs` snapshots the model's prompt and checks that an answer is cached. They are skipped with a message when ffmpeg isn't installed (CI installs it). No test calls ElevenLabs or a model.
