# shipcased

Turn your Playwright tests into a step-by-step usage guide with annotated screenshots, and a release note, for the people who didn't build the feature: product, support, sales and customers.

Your end-to-end tests already click through every new feature. shipcased reads the trace Playwright records of that run and writes down what the test did, one step per action, with a screenshot of each step and the element to click or type in highlighted. On a pull request, the GitHub Action attaches the guide to the run and posts the release note as a comment.

Built on [assertrust](https://github.com/BeyondFolder/assertrust)'s engine (Apache-2.0): its test-file parser names the tests, and its git layer reads the pull request's commits.

## Quick start

You need Playwright tests that record traces. On Linux or macOS, install the prebuilt binary:

```sh
curl -fsSL https://shipcased.tech/install.sh | sh
```

The script downloads the build for your machine from `https://shipcased.tech/dl/latest/`, checks its SHA-256 against `SHA256SUMS` there, and puts it in `~/.local/bin` (set `SHIPCASED_INSTALL_DIR` for another folder). No sudo; it prints the line to add if that folder isn't on your PATH. On Windows, download `https://shipcased.tech/dl/latest/shipcased-x86_64-pc-windows-msvc.zip` and unzip it. The builds are for Linux with glibc 2.35 or newer (x86_64, arm64), macOS (Apple silicon, Intel) and Windows (x86_64).

Then:

```sh
npx playwright test          # with `use: { trace: 'on' }` in playwright.config.ts
shipcased guide --trace test-results --out guide
```

Then open `guide/guide.html`. No tests at hand? Try it on a real trace from the demo app:

```sh
curl -fsSLO https://shipcased.tech/sample/trace.zip
shipcased guide --trace trace.zip --out out
```

To build it from source instead, you need Rust 1.97.1 or newer. The repository is private until launch, so this line and the Action's `uses: BeyondFolder/shipcased@main` work only for people with access until then:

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
cargo run -- guide --trace examples/demo-app/test-results --out out
```

## What you get

`shipcased guide --trace <trace.zip or test-results/> --out <dir>` writes:

- `guide.html`: the whole guide as one page, with every screenshot embedded. Send it as a file.
- `guide.md`: the same guide in Markdown, with its images in `steps/`.
- `steps/01.jpg`, `02.jpg`, …: one screenshot per step, with the target highlighted, and `NN-result.jpg` for how a test left the page.
- `release-note.md`: a short note for users about what changed, pointing to the guide.
- `steps.json`: the steps as data (schema in `docs/architecture.md`).

Each `test.step('Create the invoice', …)` becomes a section heading. A passing `expect` on an element becomes a "You should see" line under the step before it when it checks that the element is visible or hidden, its text, value or count, or that it is checked, enabled or disabled; other checks (`toHaveURL`, `toHaveTitle`, `toHaveAttribute`, `toHaveClass`, screenshots) are left out. Navigations, clicks, typing, key presses, choosing an option, ticking a checkbox, hovering and uploads become steps; everything else in the test is left out.

Only passing tests make a guide: a test with a failed step or check is left out with a warning, so a broken flow is never shown as working, and of a retried test only the last attempt counts. If every test failed, there is no guide and shipcased exits with code 2.

Addresses the test opened: `--base-url https://app.example.com` puts your app's address in their place in the text (`steps.json` keeps the recorded one). Without it, a local address is left out: "Open the app." for `/`, "Open the **/invoices** page." otherwise.

### What the guide shows of your test data

A guide is made from what the test typed, and it is meant to be shared: every value typed, chosen or checked shows in `guide.md`, `guide.html`, `steps.json`, and the text sent to the model. Text typed into a field that looks secret is left out everywhere (the step reads "Fill in the **Password** field."): a field whose label, name, placeholder, test id or selector mentions a password, secret, token, API key, one-time code (OTP, MFA, 2FA), PIN, card number, CVV/CVC, security code or private key, `input[type=password]` included. The screenshots show what the page showed, so a password field shows dots.

Anything else stays in, so keep it out of the traces you make guides from:
- Use made-up data in those tests, not real customers or credentials.
- Log in where no guide is made from: a setup project (`auth.setup.ts`) writes its own trace under `test-results/` too, so turn traces off for it (`use: { trace: 'off' }` in that project) or point `--trace` at the folders of the tests you want. Reusing a saved login (`storageState`) keeps the login out of every other test's trace.
- A field that holds a secret but isn't named like one: name it like one (a label or test id with "secret" or "token" in it), or fill it in a test you don't make guides from.

## With or without a model

**Without a key**, everything works offline. The steps are sentences built from your locators: `getByRole('button', { name: 'Create invoice' })` becomes "Click the **Create invoice** button." The release note is the pull request's title, the first paragraph of its description, and the names of the tests.

**With `ANTHROPIC_API_KEY` set**, a Claude model rewrites the text for non-technical readers: a real title, an intro saying what the feature is for, clearer step sentences and section headings, and a release note in plain words. It is sent the pull request's title and description, its commit messages, the names of the changed files, and the steps as text, which hold what the test typed (except in fields that look secret, see above). Screenshots and diffs are not sent.

The recorded steps stay the ground truth, and shipcased checks that instead of trusting the model:

- The model returns one sentence per step number. An answer that adds, drops, merges or reorders steps or sections is thrown away, and the plain text is kept.
- A step sentence that names something on screen that the recorded step and its checks don't, leaves out a name the recorded step has, or drops the value typed keeps its recorded sentence, with a warning.
- The text is plain prose. A title, intro, heading or release note with a link, a web address, an image, HTML or an @mention is thrown away with the rest of the answer; a step sentence with one that the recording doesn't hold keeps its recorded sentence. So text in a pull request or commit can't make the guide or the comment carry a link.
- If the model can't be reached or answers badly, the run still succeeds with the plain text, and says why on stderr and in `steps.json`'s `warnings`.

`--model` (or `SHIPCASED_MODEL`) picks the model; the default is `claude-sonnet-5-5`. `--no-model` turns it off even when a key is set.

Where the pull request comes from:

- `--pr-title`, and `--pr-body` or `--pr-body-file`. In GitHub Actions they are read from the event (`$GITHUB_EVENT_PATH`) when not given.
- `--base <rev>` (and `--head`, default `HEAD`) for the commits: what head adds since it split off from base. In GitHub Actions, the pull request's base and head, which need the full history: check out with `fetch-depth: 0`.

The model is asked only when there is a key: without one, the commits aren't read.

`--guide-link <url>` sets where the release note points for the guide (default `guide.html`, next to it).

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
          anthropic-api-key: ${{ secrets.ANTHROPIC_API_KEY }} # optional
```

The action writes the guide and uploads the folder as the `shipcased-guide` artifact, plus `guide.html` on its own as a second artifact, `shipcased-guide.html`, that opens in a browser. It adds the release note to the job summary and posts it as one comment on the pull request, edited on later pushes instead of posted again. The comment links to both artifacts and says when the text was written without a model; an @name in it doesn't notify anyone. When the action runs more than once in a workflow run (a matrix of browsers or shards), give each job its own `artifact-name`: it names both artifacts and keeps each job's comment apart. A full example that runs the demo app's tests: [`examples/workflow.yml`](examples/workflow.yml).

Inputs: `trace` (default `test-results`), `out` (default `shipcased-guide`), `anthropic-api-key`, `model`, `base-url`, `comment` (default `true`), `artifact-name`, `path` (a shipcased binary to run instead of building one) and `github-token`. Output: `guide-url`, the address of `guide.html`.

Used at a version tag (`BeyondFolder/shipcased@v0.1.0`), the action downloads the prebuilt binary for the runner (Linux or macOS) from shipcased.tech and checks it against `SHA256SUMS`. On a branch like `@main`, on Windows runners, or when the download fails, it builds shipcased from its own source with the runner's cargo and caches the build: the first run on each new version builds it, which takes a while, and later runs restore it from the cache.

## What your tests need

- Traces on: `use: { trace: 'on' }`. Screenshots are part of the trace unless you set `screenshots: false`; without them the guide is text only.
- Sharper screenshots: by default the trace's screenshots are scaled down to fit 800×800 (800×450 for a 1280×720 window). Recording a video at the window's size makes them full size, because Playwright shares one screen recording per page: `use: { video: { mode: 'on', size: { width: 1280, height: 720 } } }`. It also writes a `video.webm` per test. The demo app does this.
- One screenshot per step: the screen recording only takes a picture when the page repaints, and a picture often lands one repaint late. A fast test can fill several fields, or end, before the next picture, so those steps have no picture of their own: they show the page from just before them, with the field still highlighted, never a later picture that already shows the next steps. `use: { launchOptions: { slowMo: 100 } }` (a 100 ms pause after each action) gives every step its own picture in the demo app, at the cost of slower runs.
- Human step titles help most: each `test.step('…')` becomes a heading.
- Locators that read well (`getByRole`, `getByLabel`) become clear sentences. A CSS selector is shown as it is.

## Limits

- Not built yet: the narrated demo video.
- The model is Claude only (Anthropic's API).
- Only Playwright traces, verified on Playwright 1.66 with Chromium. Older trace formats are read on a best-effort basis, without fixtures to prove them.
- The checks on the model's text are structural: they catch added, dropped or reordered steps and names that aren't in the recording, not every wrong word. The intro and release note are only as accurate as the pull request's description.
- The GitHub Action has not been run on GitHub's runners yet (CI runs it on the test fixtures once the workflow runs there).
- The release workflow hasn't run on GitHub yet. The install script was tried on Linux x86_64 with a local build; the macOS, arm64 and Windows builds haven't been tried on those systems.

## Building

```sh
cargo build --release
cargo test
```

### Releases

`.github/workflows/release.yml` builds the downloadable binaries (Linux x86_64 and arm64, macOS Apple silicon and Intel, Windows x86_64) with the `dist` profile, packs each with LICENSE and this README, runs it on a fixture trace, and writes `SHA256SUMS`. It runs by hand (workflow_dispatch) or on a `v*` tag, which also attaches the files to a GitHub release; the tag must match the version in `Cargo.toml`.

While the repository is private, its release files can't be downloaded by visitors, so the site serves them: `site/scripts/fetch-binaries.sh [run-id]` copies the `shipcased-release` artifact of a run (by default the latest successful one) into `site/public/dl/<version>/` and `site/public/dl/latest/`, after checking the checksums and Cloudflare's 25 MiB limit per file. They aren't committed. The site shows the install script only when `site/public/dl/latest/SHA256SUMS` exists at build time.

How it works, and the trace format facts it relies on: [`docs/architecture.md`](docs/architecture.md).

## License

[Apache-2.0](LICENSE). Built on [assertrust](https://github.com/BeyondFolder/assertrust) (Apache-2.0).
