# shipcased

Turn your Playwright tests into a step-by-step usage guide with annotated screenshots, and a release note, for the people who didn't build the feature: product, support, sales and customers.

Your end-to-end tests already click through every new feature. shipcased reads the trace Playwright records of that run and writes down what the test did, one step per action, with a screenshot of each step and the element to click or type in highlighted. It also reads the code changes since your last release (or in the pull request), so the release note says what shipped, change by change, each linked to the part of the guide that shows it. A model writes the text for people who didn't build the feature, and shipcased checks it against the recording and the commits. Bring your own AI key: Claude by default, or OpenAI, Gemini or a local Ollama model. On a pull request, the GitHub Action attaches the guide to the run and posts the release note as a comment.

Built on [assertrust](https://github.com/BeyondFolder/assertrust)'s engine (Apache-2.0): its test-file parser names the tests, its git layer reads the commits and changes, and its model client asks the model.

## Quick start

You need Playwright tests that record traces. On Linux or macOS, install the prebuilt binary:

```sh
curl -fsSL https://shipcased.tech/install.sh | sh
```

The script downloads the build for your machine from `https://shipcased.tech/dl/latest/`, checks its SHA-256 against `SHA256SUMS` there, and puts it in `~/.local/bin` (set `SHIPCASED_INSTALL_DIR` for another folder). No sudo; it prints the line to add if that folder isn't on your PATH. On Windows, download `https://shipcased.tech/dl/latest/shipcased-x86_64-pc-windows-msvc.zip` and unzip it. The builds are for Linux with glibc 2.35 or newer (x86_64, arm64), macOS (Apple silicon, Intel) and Windows (x86_64).

Then, in your project's git repository:

```sh
export ANTHROPIC_API_KEY=...   # your key: a model writes the guide and the release note (other providers: --model)
npx playwright test            # with `use: { trace: 'on' }` in playwright.config.ts
shipcased guide --trace test-results --out guide
```

Then open `guide/guide.html` and `guide/release-note.md`. Without a key, `shipcased guide` stops and says so; add `--no-model` for the plain text built from the trace alone. No tests at hand? Try it on a real trace from the demo app:

```sh
curl -fsSLO https://shipcased.tech/sample/trace.zip
shipcased guide --trace trace.zip --out out --no-model
```

To build it from source instead, you need Rust 1.97.1 or newer:

```sh
cargo install --git https://github.com/BeyondFolder/shipcased shipcased
```

To try it on the demo app in this repo (a small invoices screen with two tests):

```sh
cd examples/demo-app
npm install
npx playwright install chromium
npx playwright test
cd ../..
cargo run -- guide --trace examples/demo-app/test-results --out out   # --no-model without a key
```

## What you get

`shipcased guide --trace <trace.zip or test-results/> --out <dir>` writes:

- `guide.html`: the whole guide as one page, with every screenshot embedded. Send it as a file.
- `guide.md`: the same guide in Markdown, with its images in `steps/`.
- `steps/01.jpg`, `02.jpg`, …: one screenshot per step, with the target highlighted (a box around it, or an arrow pointing at the spot when the trace recorded only where the click landed), and `NN-result.jpg` for how a test left the page.
- `release-note.md`: what shipped since the last release (or in the pull request), for users: one short line per change, with a link to the part of the guide that shows it (and, with `--commits`, the commits it comes from).
- `changes.json`: the same as data: the range, its commits and changed files, and each release-note item with the commits it is based on and the guide's tests that show it (schema in `docs/architecture.md`). Not written with `--no-model`.
- `steps.json`: the steps as data (schema in `docs/architecture.md`).

Each `test.step('Create the invoice', …)` becomes a section heading; hooks and fixtures (`beforeEach`, "Before Hooks") don't. A passing `expect` on an element becomes a "You should see" line under the step before it when it checks that the element is visible or hidden, its text, value or count, or that it is checked, enabled or disabled; other checks (`toHaveURL`, `toHaveTitle`, `toHaveAttribute`, `toHaveClass`, screenshots) are left out. Navigations, clicks, typing, key presses, choosing an option, ticking a checkbox, hovering and uploads become steps; everything else in the test is left out.

What a test does around a step is folded into it rather than shown as noise: a key pressed in a field just typed into ("Type “48.50” in the **Amount** field, then press **Tab**."), text typed on the keyboard right after a click, the same click twice ("…, then click it again"), an action retried after **Escape**, an address opened twice in a row. An element a test changed through a script (`locator.evaluate`) is said as such, since the trace doesn't record what the script did: "Use the **Name** field and the **Create** button. The recording doesn't show how: the test did this with a script."

Elements are named the way the page shows them. When the locator doesn't name the element (a test id, a CSS selector, a regex, a role without a name), the guide takes the name from the page as the trace recorded it: the button's text or label, the field's label or placeholder. A test id with nothing else becomes words ("the **photo upload dialog** button"); a CSS selector is never printed: the step says "the highlighted field" and the picture shows it. Random ids in names are left out ("Region 1765432109876" reads "Region").

Only passing tests make a guide: a failed test is left out with a warning (a call that failed inside a test that caught it and passed doesn't count, when the trace has the test runner's events), so a broken flow is never shown as working, and of a retried test only the last attempt counts. A test with no steps a user does (one that only calls an API) is left out too, with a warning. If every test failed, there is no guide and shipcased exits with code 2.

Addresses the test opened: `--base-url https://app.example.com` puts your app's address in their place in the text (`steps.json` keeps the recorded origin). Without it, a local address (`localhost`, `*.localhost`, `*.local`, loopback and private-network IPs) is left out: "Open the app." for `/`, "Open the **/invoices** page." otherwise. An address is always shown by its path's shape: see the next section.

### What the guide shows of your test data

A guide is made from what the test typed, and it is meant to be shared: every value typed, chosen or checked shows in `guide.md`, `guide.html`, `steps.json`, and the text sent to the model. Text typed into a field that looks secret is left out everywhere (the step reads "Fill in the **Password** field."): a field whose label, name, placeholder, title, text, test id or selector mentions a password, secret, token, API key, one-time code (OTP, MFA, 2FA), PIN, card number, CVV/CVC, security code or private key, or that the page recorded as `type=password`. Text typed on the keyboard (`keyboard.type`) after a click, fill or `focus` on such a field is left out the same way. The screenshots show what the page showed, so a password field shows dots.

Addresses can carry secrets too: an email-verification token, an invite or password-reset link, a session id in the query string. Every address printed (in `guide.md`, `guide.html`, `steps.json`, the video's captions and the text sent to the model) is shown by its shape: no query string or fragment, no user or password, no `;param=` path parameters, an id or token in the path as `…` (percent-encoded ones too), and everything after a segment such as `invite`, `verify`, `confirm`, `reset`, `token` or `magic` as `…`. `http://localhost:3000/verify-email/9f2c…?next=/` reads "Open the **/verify-email/…** page." The same goes for addresses inside typed text and checked text. The screenshots show what the browser showed; Playwright's screencast has no address bar.

Anything else stays in, so keep it out of the traces you make guides from:
- Use made-up data in those tests, not real customers or credentials.
- Log in where no guide is made from: a setup project (`auth.setup.ts`) writes its own trace under `test-results/` too, so turn traces off for it (`use: { trace: 'off' }` in that project) or point `--trace` at the folders of the tests you want. Reusing a saved login (`storageState`) keeps the login out of every other test's trace.
- A field that holds a secret but isn't named like one: name it like one (a label or test id with "secret" or "token" in it), or fill it in a test you don't make guides from.

## The model and the code changes

A model writes the text, so `shipcased guide` needs a key: `ANTHROPIC_API_KEY` for the default model, `claude-sonnet-5-5`, or another provider's key with `--model` (OpenAI, Gemini, or a local Ollama model with no key; see below). Without one it stops before doing anything and says so (exit 2). `--no-model` writes the plain text instead: the steps are sentences built from your locators (`getByRole('button', { name: 'Create invoice' })` becomes "Click the **Create invoice** button."), and the release note is the pull request's title, the first paragraph of its description (left out when it holds a link, an image, HTML, an @mention or a `#123` reference) and the names of the tests. With `--no-model` the code changes aren't read and nothing leaves your machine.

With the model, the guide gets a real title, an intro saying what the feature is for, clearer step sentences and section headings. The release note covers a range of commits:

- `--since <ref>` (`--base` is the same flag) up to `--head` (default `HEAD`): what HEAD adds since it split off from that ref.
- Without `--since`: in a pull request (GitHub Actions), its base and head; otherwise the newest tag reachable from HEAD, the way `git describe --tags --abbrev=0` finds it, as the last release. When HEAD itself carries that tag (a release build), the tag before it. With no tag and no pull request, shipcased says so and the release note comes from the tests and the pull request text alone. Check out with `fetch-depth: 0` so the history and tags are there.

The release note lists one item per change users can see, grouped from the commits: one short sentence in plain words, benefit first (at most 20 words; a second sentence is dropped), and a "See how" link to the guide's step where a test shows it: "- Create an invoice from the invoices page, and email it to the customer. [See how](guide.html#step-1)". `--commits` ends each item with the commits it comes from, " (commits 099644f, 66fa380)", for readers who want to check it (the GitHub Action passes it, since its comment is for reviewers); without it the note has no commit hashes, so it can go to customers as written. `changes.json` records each item's commits either way. A test whose feature didn't change stays in the guide but isn't announced.

**What is sent to the model** (one request per run, to the provider of `--model`):

- the pull request's title and description (cut at 6,000 characters), when there is one;
- the range's commit messages (the newest 150, 600 characters each, merge commits apart) and its changed files with their kind and lines added and removed (up to 300);
- patch text of the changed files, at most 60 KB in all and 12 KB per file, user-facing source first, then other files, then tests and CI config. Never sent: patches of files that look like secrets or env files (`.env*`, `*.pem`, `*.key`, `id_rsa*`, `.npmrc`, `.netrc`, names with secret, credential or password in them, …), and, as noise, lockfiles, generated or minified files, snapshots, vendored code and binary files. A patch line that looks like it holds a key or token (a `sk-`/`ghp_`/`AKIA…` token, every line of a private key from `BEGIN` to `END`, a password in an address like `postgres://user:pass@host`, a long line of base64 alone, a long value next to a word like password or token) is replaced by `[line hidden: it looks like a key or token]`. Only those shapes are found: a secret in another shape is sent as written. A warning says what was cut or left out, and `changes.json` says it per file;
- the steps as text, which hold what the test typed, except in fields that look secret (see above).

A guide of more than 200 steps (`--max-model-steps`) isn't sent: the answer, one sentence per step, wouldn't fit the model's answer, so it would be paid for and thrown away. The guide is then the plain one, with a warning. When an answer is thrown away for any other reason, the run still prints what it cost.

Screenshots are not sent.

shipcased checks the answer instead of trusting it:

- The recorded steps stay the ground truth. The model returns one sentence per step number; an answer that adds, drops, merges or reorders steps or sections is thrown away, and the plain text is kept.
- A step sentence that names something on screen that the recorded step and its checks don't, leaves out a name the recorded step has, or drops the value typed keeps its recorded sentence, with a warning.
- Each release-note item must cite the commits it is based on; each cited hash must be a commit of the range, and each test it links must be in the guide. With no commits read, an item may cite none. An item that fails is dropped with a warning.
- The text is plain prose. A title, intro or heading with a link, a web address, an image, HTML, an @mention or a GitHub reference (`#123`, `GH-123`, `owner/repo#123`) throws the whole answer away; a release-note item with one is dropped; a step sentence with one that the recording doesn't hold keeps its recorded sentence. So text in a pull request, commit or patch can't make the guide or the comment carry a link.
- If the model can't be reached or answers badly, the run still succeeds with the plain text, and says why on stderr and in `steps.json`'s `warnings`.

`--model` (or `SHIPCASED_MODEL`) picks the model, as `provider/model`: `anthropic/…` (a Claude id alone works too), `openai/…`, `gemini/…` or `ollama/…`, each with its usual key variable (`OPENAI_API_KEY`, `GEMINI_API_KEY`; Ollama needs none). The model client is assertrust's.

`--pr-title`, and `--pr-body` or `--pr-body-file`, give the pull request; in GitHub Actions they are read from the event (`$GITHUB_EVENT_PATH`) when not given. `--guide-link <url>` sets where the release note points for the guide (default `guide.html`, next to it).

## The demo video

`shipcased video --trace test-results --guide guide --out video` makes a short narrated video of the same tests, for people who would rather watch than read:

- `demo.mp4`: 1280×720, H.264 and AAC, plays in browsers and on phones.
- `demo.vtt`: the captions, one per spoken line (`<track kind="captions">`).
- `demo.json`: when each section and step plays (seconds), for a page that marks the step playing or seeks to one.
- `poster.jpg`: the title card, for `<video poster>`.

A raw recording of a test is fast and jerky, with no pacing and a cursor you can't see. The video is made from the trace's own screenshots instead, re-paced for a viewer: a title card, a card per test, then for each step the page before it, a cursor moving to where the test clicked, the camera zooming in on the element, a ring where the click lands (or the typed text appearing in the field, or the key pressed), then the page after, zooming back out when the change is elsewhere on the page. A caption bar shows the step's sentence and its section; an end card closes. The waits between actions are cut.

It is short by default (`--pace brisk`): one spoken line per section (each `test.step`), said over that section's steps, which play quickly, about a second and a half each. The line says what the viewer gets ("Enter who it's for, the amount, and when it's due."); the picture and the caption bar show which field is used. The demo app's two tests make a 36-second video. `--pace steady` says every step, more slowly, with the intro on the title card, for training-style viewers (the first demo video, made that way, ran 55 seconds). Why these numbers: [`docs/video.md`](docs/video.md).

`--guide <dir>` reuses what a `shipcased guide` run of the same traces wrote in `steps.json`: the title, the headings and the step sentences (and, steady, the first sentence or two of the intro), so the guide and the video say the same thing. With it and a model key (`ANTHROPIC_API_KEY`, or `--model` as for `guide`), the model writes the spoken lines: one request, sent the title, the headings, the step sentences and their "you should see" lines. They are checked like the guide's text: one per section, a line for a section the video doesn't have throws the answer away, a long or marked-up line falls back to the section's title. Without a key, or with `--no-model`, each section says its title, and steps no `test.step` covers say their sentences. Without `--guide`, the video uses the plain sentences from the trace. A guide made from other traces is ignored, with a warning.

**Narration costs money.** With `ELEVENLABS_API_KEY` set, ElevenLabs' text-to-speech API (a paid API, billed per character) reads the lines: the demo app's brisk video is about 330 characters (steady, about 600). Only that text is sent, made from the guide's sentences, which leave out what was typed into secret fields. Clips are cached by a hash of their text and voice (in `~/.cache/shipcased/speech`, or `--speech-cache <dir>`), and the model's spoken lines by the sections as recorded, so a rerun of unchanged tests says the same lines and their clips come from the cache. Not everything does: the title, the test names and, at the steady pace, the step sentences come from the guide, which its model rewords on each run, so their clips may be bought again. `--max-narration-chars` (default 5,000) caps what one video says, cached clips included: past it, the rest of the video is silent, with captions, and a warning says so. `--voice <id>` (`SHIPCASED_VOICE`) picks an ElevenLabs voice, by default "Chris" (`iP95p4xoKVk53GoZ742B`), and `--voice-model` (`SHIPCASED_VOICE_MODEL`) the model, by default `eleven_v4`, ElevenLabs' most natural. Without a key, or with `--no-narration`, the video is silent with captions, paced for reading; when ElevenLabs fails, the same, with a warning. It never fails the run.

It needs [ffmpeg](https://ffmpeg.org/download.html) with its usual H.264 encoder (libx264) and an AAC encoder on the PATH, or `--ffmpeg <path>`; both are checked before anything is paid for. A minute of video takes about ten seconds to render.

The pictures are the screenshots as recorded: a password field shows dots, as the page did, and text typed anywhere else shows as typed, so the advice above holds for the video too (made-up data in these tests).

## GitHub Action

```yaml
on:
  pull_request:

permissions:
  contents: read
  pull-requests: write # for the release note comment

jobs:
  guide:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
        with:
          fetch-depth: 0
      # … install and run your Playwright tests, with trace: 'on' …
      - uses: BeyondFolder/shipcased@main
        if: success() || failure()
        with:
          trace: test-results
          anthropic-api-key: ${{ secrets.ANTHROPIC_API_KEY }}
```

The key is required: without it the step fails and says so, unless you set `no-model: true` for plain text. A pull request from a fork (or Dependabot's) gets no secrets, so there the action writes the plain text and adds a notice instead of failing. `fetch-depth: 0` gives it the history and tags it reads the code changes from.

The action writes the guide and uploads the folder as the `shipcased-guide` artifact, plus `guide.html` on its own as a second artifact, `shipcased-guide.html`, that opens in a browser. It adds the release note to the job summary and posts it as one comment on the pull request, with each item's commits (it runs `guide --commits`, as the comment is for reviewers), edited on later pushes instead of posted again (only a comment written by `github-actions[bot]`, or by the user of a personal `github-token`, is edited; with a GitHub App's token a new one is posted each run). The comment links to both artifacts (and to the video, when it made one) and says when the text was written without a model, and whether that was for want of a key or because the model couldn't be used; an @name in it doesn't notify anyone. When the action runs more than once in a workflow run (a matrix of browsers or shards), give each job its own `artifact-name`: it names both artifacts and keeps each job's comment apart. A full example that runs the demo app's tests: [`examples/workflow.yml`](examples/workflow.yml).

Inputs: `trace` (default `test-results`), `out` (default `shipcased-guide`), `anthropic-api-key`, `no-model` (default `false`), `model`, `base-url`, `comment` (default `true`), `artifact-name`, `path` (a shipcased binary to run instead of building one) and `github-token`; for the video, `video`, `elevenlabs-api-key`, `voice`, `pace` and `max-narration-chars`. Output: `guide-url`, the address of `guide.html`.

With `video: true`, the action also makes the demo video, with the guide's text, and uploads it as the `<artifact-name>-video` artifact (output `video-url`); it installs ffmpeg when the runner lacks it. `elevenlabs-api-key: ${{ secrets.ELEVENLABS_API_KEY }}` narrates it, `voice` picks the voice and `pace` (`brisk` or `steady`) the pace; the `anthropic-api-key` also writes its spoken lines. Without an ElevenLabs key the video is silent, with captions. The narration clips and lines are cached between runs (`actions/cache`, one cache per `artifact-name`, saved right after the video even when a later step fails): a section whose test didn't change is served from the cache, while the title and test names, which the guide's model rewords each run, may be bought again (see "The demo video"). A pull request's first run starts from the cache of its base branch only if a workflow on that branch made one.

Used at a version tag (`BeyondFolder/shipcased@v0.1.0`), the action downloads the prebuilt binary for the runner (Linux or macOS) from shipcased.tech and checks it against `SHA256SUMS`. On a branch like `@main`, on Windows runners, or when the download fails, it builds shipcased from its own source with the runner's cargo and caches the build: the first run on each new version builds it, which takes a while, and later runs restore it from the cache.

## What your tests need

- Traces on: `use: { trace: 'on' }`. Screenshots are part of the trace unless you set `screenshots: false`; without them the guide is text only.
- Sharper screenshots: by default the trace's screenshots are scaled down to fit 800×800 (800×450 for a 1280×720 window). Recording a video at the window's size makes them full size, because Playwright shares one screen recording per page: `use: { video: { mode: 'on', size: { width: 1280, height: 720 } } }`. It also writes a `video.webm` per test. The demo app does this.
- One screenshot per step: the screen recording only takes a picture when the page repaints, and a picture often lands one repaint late. A fast test can fill several fields, or end, before the next picture, so those steps have no picture of their own: they show the page from just before them, with the field still highlighted, never a later picture that already shows the next steps. The exception is a page still changing when the test acts, as Playwright doesn't wait for animations: a dialog the test types into while it fades in is shown once it settles, before the next click, so its later fields may show filled already. `use: { launchOptions: { slowMo: 100 } }` (a 100 ms pause after each action) gives every step its own picture in the demo app, at the cost of slower runs.
- Human step titles help most: each `test.step('…')` becomes a heading.
- Locators that read well (`getByRole`, `getByLabel`) become clear sentences. For a test id or a CSS selector, the guide reads the element's name from the page the trace recorded (DOM snapshots are on with `trace: 'on'`).

## Limits

- The video: a step whose screenshot came late (see "One screenshot per step") shows the page from before it, and nothing is typed into a field whose result wasn't recorded, or whose picture after the step still shows the field as it was (the screencast lagged). The narration leaves out icons that stand alone in a label ("+ New invoice" is said "New invoice"); the captions keep them.
- What a script did to the page (`locator.evaluate`) isn't in the trace: the guide names the elements it used and says the recording doesn't show how. A picture whose element moved between the click and the repaint (a page still animating in) shows the box a little off. The camera zooms in at most 1.8×, so 800×450 screenshots look soft: record them at the window's size. A caption longer than two lines is cut on screen (`demo.vtt` keeps what is said whole). One voice at a time, English only tried. The model's spoken lines are checked for shape, not for every word: a line can still say something a little off.
- Claude is the default and the model shipcased is tested with most. OpenAI, Gemini and Ollama models go through the same client (assertrust's). The action takes an Anthropic key today; other providers in the action are coming soon.
- The release note is as good as the commit messages and the patches that fit the budget: in a big release, the patches of many files are left out (the warning lists them).
- Only Playwright traces, verified on Playwright 1.66 with Chromium, and tried on traces of three open-source apps recorded with 1.61, 1.64 and 1.65. The repository's fixtures are 1.66 only; older formats are covered by tests on made-up events.
- The checks on the model's text are structural: they catch added, dropped or reordered steps, names that aren't in the recording and release-note items that cite no real commit, not every wrong word. An item can cite a real commit and still describe it wrongly.
- The GitHub Action has been run on GitHub's runners only in this repository's CI, on its test fixtures.
- The install script was tried on Linux x86_64 with a local build; the macOS, arm64 and Windows builds haven't been tried on those systems.

## Building

```sh
cargo build --release
cargo test
```

### Releases

`.github/workflows/release.yml` builds the downloadable binaries (Linux x86_64 and arm64, macOS Apple silicon and Intel, Windows x86_64) with the `dist` profile, packs each with LICENSE and this README, runs it on a fixture trace, and writes `SHA256SUMS`. It runs by hand (workflow_dispatch) or on a `v*` tag, which also attaches the files to a GitHub release; the tag must match the version in `Cargo.toml`.

The site at shipcased.tech also serves these files (under `/dl/`), with an install script that checks their SHA-256.

How it works, and the trace format facts it relies on: [`docs/architecture.md`](docs/architecture.md).

## License

[Apache-2.0](LICENSE). Built on [assertrust](https://github.com/BeyondFolder/assertrust) (Apache-2.0).
